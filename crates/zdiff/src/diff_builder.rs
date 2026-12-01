use std::{
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

use rayon::prelude::*;

use crate::{
    char_diff::ranges_in_span,
    diff_ir::{DiffIR, DiffOp, DiffResult, diff_ir_hide_ignored},
    ignore::{IgnoreMask, IgnoreOptions},
    lexer::{RawTokenTrait, TokenKind},
    myers::DiffPhases,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Color32(pub [u8; 4]);

impl Color32 {
    pub const TRANSPARENT: Self = Self([0, 0, 0, 0]);
    pub const WHITE: Self = Self([255, 255, 255, 255]);
    pub const BLACK: Self = Self([0, 0, 0, 255]);
    pub const GRAY: Self = Self([128, 128, 128, 255]);
}

impl From<[u8; 4]> for Color32 {
    fn from(arr: [u8; 4]) -> Self {
        Self(arr)
    }
}

#[derive(Debug, Clone)]
pub struct DiffRow {
    pub left: LineContent,
    pub right: LineContent,
}

pub type IsGhost = bool;
pub type IsDimmed = bool;

// Colors are resolved when painting, so a style change needs no rebuild.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RowBg {
    None,
    Delete,
    Insert,
    Custom(Color32),
}

#[derive(Debug, Clone)]
pub enum LineContent {
    Code {
        tokens: Vec<(DiffResult, IsDimmed, IsGhost)>,
        line_num: i32,
        bg: RowBg,
        /// Changed characters of the side's Delete/Insert tokens, as byte ranges into its file.
        changed_chars: Vec<Range<usize>>,
    },
    Void,
    Collapsed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DiffBuilderOptions {
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub ignore: IgnoreOptions,
    /// Master switch of the `mark_*` diff marks.
    pub highlight_rows: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub mark_scopes: bool,
    #[cfg_attr(feature = "serde", serde(default = "default_true"))]
    pub mark_lines: bool,
    #[cfg_attr(feature = "serde", serde(default = "default_true"))]
    pub mark_tokens: bool,
    #[cfg_attr(feature = "serde", serde(default))]
    pub mark_chars: bool,
    pub ghost_rows: bool,
    pub diff_only_with_extra_rows: Option<usize>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub phases: DiffPhases,
}
impl Default for DiffBuilderOptions {
    fn default() -> Self {
        Self {
            ignore: IgnoreOptions::default(),
            highlight_rows: true,
            mark_scopes: false,
            mark_lines: true,
            mark_tokens: true,
            mark_chars: false,
            ghost_rows: true,
            diff_only_with_extra_rows: None,
            phases: DiffPhases::default(),
        }
    }
}

#[cfg(feature = "serde")]
fn default_true() -> bool {
    true
}

impl DiffBuilderOptions {
    pub fn need_invalidation(old: &Self, new: &Self) -> bool {
        old.ghost_rows != new.ghost_rows
            || old.ignore != new.ignore
            || old.diff_only_with_extra_rows != new.diff_only_with_extra_rows
            || old.phases != new.phases
    }
}

struct SideState {
    buf: Vec<(DiffResult, IsDimmed, IsGhost)>,
    changed_chars: Vec<Range<usize>>,
    line_num: i32,
    active_diff: bool,
}

impl SideState {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
            changed_chars: Vec::new(),
            line_num: 1,
            active_diff: false,
        }
    }

    fn push(&mut self, val: DiffResult, is_dimmed: IsDimmed, is_ghost: IsGhost) {
        self.buf.push((val, is_dimmed, is_ghost));
    }

    fn has_real_tokens(&self) -> bool {
        self.buf.iter().any(|(_, _, is_ghost)| !is_ghost)
    }

    fn last_real_token(&self, is_left: bool) -> Option<u32> {
        let (res, ..) = self.buf.iter().rev().find(|(_, _, is_ghost)| !is_ghost)?;
        if is_left {
            res.token_source_idx
        } else {
            res.token_target_idx
        }
    }

    fn flush(&mut self, line_num: i32, bg: RowBg) -> LineContent {
        if self.buf.is_empty() {
            LineContent::Void
        } else {
            let tokens = self.buf.drain(..).collect();
            LineContent::Code {
                tokens,
                line_num,
                bg,
                changed_chars: std::mem::take(&mut self.changed_chars),
            }
        }
    }
}

pub struct DiffBuilder<'a, 'b, T: RawTokenTrait> {
    tokens_source: Option<&'a [T]>,
    tokens_target: Option<&'a [T]>,
    options: &'b DiffBuilderOptions,
    rows: Vec<DiffRow>,
    /// Per token of (source, target), true when an ignore pattern matched it. Empty: none.
    dimmed: (&'a [bool], &'a [bool]),
    char_ranges: (&'a [Range<usize>], &'a [Range<usize>]),
    left: SideState,
    right: SideState,
}

impl<'a, 'b, T: RawTokenTrait> DiffBuilder<'a, 'b, T> {
    pub fn with_capacity(
        tokens_source: Option<&'a [T]>,
        tokens_target: Option<&'a [T]>,
        options: &'b DiffBuilderOptions,
        capacity: usize,
    ) -> Self {
        Self {
            tokens_source,
            tokens_target,
            options,
            rows: Vec::with_capacity(capacity),
            dimmed: (&[], &[]),
            char_ranges: (&[], &[]),
            left: SideState::with_capacity(64),
            right: SideState::with_capacity(64),
        }
    }

    pub fn new(
        tokens_source: Option<&'a [T]>,
        tokens_target: Option<&'a [T]>,
        options: &'b DiffBuilderOptions,
    ) -> Self {
        let num_tokens =
            tokens_source.map_or(0, |s| s.len()) + tokens_target.map_or(0, |t| t.len());
        let capacity = num_tokens / 10;
        Self::with_capacity(tokens_source, tokens_target, options, capacity)
    }

    fn is_dimmed(dimmed: &[bool], token_idx: Option<u32>) -> IsDimmed {
        token_idx.is_some_and(|i| dimmed.get(i as usize).copied().unwrap_or(false))
    }

    pub fn handle_match(&mut self, diff_result: DiffResult) {
        assert!(matches!(diff_result.operation, DiffOp::Equal(_)));

        let token_idx = diff_result
            .token_source_idx
            .expect("Equal op must have source index");
        let token = &self.tokens_source.expect("Source was None")[token_idx as usize];

        let is_newline = token.as_ref().kind == TokenKind::Newline;
        // A pattern match depends on the line around the token, so each side has its own flag.
        let left_dimmed = Self::is_dimmed(self.dimmed.0, diff_result.token_source_idx);
        let right_dimmed = Self::is_dimmed(self.dimmed.1, diff_result.token_target_idx);

        self.left.push(diff_result.clone(), left_dimmed, false);
        self.right.push(diff_result, right_dimmed, false);

        if is_newline {
            self.emit_row(true, true, true, true);
        }
    }

    pub fn handle_diff(&mut self, diff_result: DiffResult, is_deletion: bool) {
        assert!(matches!(
            diff_result.operation,
            DiffOp::Delete | DiffOp::Insert
        ));

        let token = if is_deletion {
            let idx = diff_result
                .token_source_idx
                .expect("Delete must have source index");
            &self.tokens_source.expect("Source is None")[idx as usize]
        } else {
            let idx = diff_result
                .token_target_idx
                .expect("Insert must have target index");
            &self.tokens_target.expect("Target is none")[idx as usize]
        };

        let is_newline = token.as_ref().kind == TokenKind::Newline;

        let is_dimmed = if is_deletion {
            Self::is_dimmed(self.dimmed.0, diff_result.token_source_idx)
        } else {
            Self::is_dimmed(self.dimmed.1, diff_result.token_target_idx)
        };

        let (side, char_ranges) = if is_deletion {
            (&mut self.left, self.char_ranges.0)
        } else {
            (&mut self.right, self.char_ranges.1)
        };
        if !diff_result.hide_in_diff {
            side.active_diff = true;
        }

        let is_hidden = diff_result.hide_in_diff;
        side.push(diff_result.clone(), is_dimmed, false);
        let changed = ranges_in_span(char_ranges, &token.as_ref().span);
        side.changed_chars.extend_from_slice(changed);

        if self.options.ghost_rows {
            self.apply_ghosts(is_deletion, diff_result);
        }

        if is_newline {
            // The ghost of this newline must not end the other side's real line early: the other
            // side is flushed only when it holds nothing but ghosts, which then form a ghost-only row.
            let (other, other_tokens) = if is_deletion {
                (&self.right, self.tokens_target)
            } else {
                (&self.left, self.tokens_source)
            };
            let flush_other = self.options.ghost_rows && !other.has_real_tokens();
            // An ignored line break also ends the other file's last line if that has no break.
            let ends_other = is_hidden
                && other
                    .last_real_token(!is_deletion)
                    .is_some_and(|i| i as usize + 1 == other_tokens.map_or(0, |t| t.len()));
            self.emit_row(
                is_deletion || flush_other || ends_other,
                !is_deletion || flush_other || ends_other,
                is_deletion || ends_other,
                !is_deletion || ends_other,
            );
        }
    }

    fn emit_row(&mut self, flush_left: bool, flush_right: bool, inc_left: bool, inc_right: bool) {
        let left_num = if inc_left {
            let n = self.left.line_num;
            self.left.line_num += 1;
            n
        } else {
            -1
        };

        let right_num = if inc_right {
            let n = self.right.line_num;
            self.right.line_num += 1;
            n
        } else {
            -1
        };

        let left = if flush_left {
            let bg = if self.left.active_diff {
                RowBg::Delete
            } else {
                RowBg::None
            };
            let content = self.left.flush(left_num, bg);
            self.left.active_diff = false;
            content
        } else {
            LineContent::Void
        };

        let right = if flush_right {
            let bg = if self.right.active_diff {
                RowBg::Insert
            } else {
                RowBg::None
            };
            let content = self.right.flush(right_num, bg);
            self.right.active_diff = false;
            content
        } else {
            LineContent::Void
        };

        self.rows.push(DiffRow { left, right });
    }

    pub fn finish(self) -> Vec<DiffRow> {
        self.finish_counted().0
    }

    /// The rows, and how many lines of (source, target) they numbered.
    fn finish_counted(mut self) -> (Vec<DiffRow>, i32, i32) {
        if !self.left.buf.is_empty() || !self.right.buf.is_empty() {
            let inc_l = self
                .left
                .buf
                .iter()
                .any(|(r, _, _)| r.operation != DiffOp::Insert);
            let inc_r = self
                .right
                .buf
                .iter()
                .any(|(r, _, _)| r.operation != DiffOp::Delete);
            self.emit_row(true, true, inc_l, inc_r);
        }
        (self.rows, self.left.line_num - 1, self.right.line_num - 1)
    }

    fn apply_ghosts(&mut self, last_was_deletion: bool, result: DiffResult) {
        if last_was_deletion {
            self.right.push(result, false, true);
        } else {
            self.left.push(result, false, true);
        }
    }
}

/// `text_*` is the text a side's token spans index into; ignore patterns are matched on it.
pub struct RowSides<'a, T> {
    pub tokens_source: Option<&'a [T]>,
    pub tokens_target: Option<&'a [T]>,
    pub text_source: &'a str,
    pub text_target: &'a str,
}

pub fn build_diff_rows<T: RawTokenTrait>(
    diff_ir: DiffIR,
    sides: RowSides<T>,
    options: &DiffBuilderOptions,
    estimated_num_rows: usize,
) -> Vec<DiffRow> {
    build_diff_rows_cancellable(
        diff_ir,
        sides,
        options,
        estimated_num_rows,
        &AtomicBool::new(false),
    )
    .expect("never cancelled")
}

pub fn build_diff_rows_cancellable<T: RawTokenTrait>(
    mut diff_ir: DiffIR,
    sides: RowSides<T>,
    options: &DiffBuilderOptions,
    estimated_num_rows: usize,
    cancel_flag: &AtomicBool,
) -> Option<Vec<DiffRow>> {
    let RowSides {
        tokens_source,
        tokens_target,
        text_source,
        text_target,
    } = sides;
    let ignore = options.ignore.mask(
        tokens_source.unwrap_or_default(),
        text_source,
        tokens_target.unwrap_or_default(),
        text_target,
    );
    diff_ir = diff_ir_hide_ignored(diff_ir, &ignore);
    // No phase ran, so the lines merely sit side by side: nothing is a change.
    let unaligned;
    let options = if options.phases.all_off() {
        for entry in &mut diff_ir.entries {
            entry.hide_in_diff = true;
        }
        unaligned = DiffBuilderOptions {
            ghost_rows: false,
            ..options.clone()
        };
        &unaligned
    } else {
        options
    };

    // Rows are built in independent chunks in parallel. The stage is dominated by allocating and
    // first touching each row's token Vec, which scales to about 8 threads on the Windows heap
    // and not much further; below MIN_CHUNK_ENTRIES per chunk the split costs more than it saves.
    const MAX_CHUNKS: usize = 8;
    const MIN_CHUNK_ENTRIES: usize = 16 * 1024;
    let num_chunks = (diff_ir.entries.len() / MIN_CHUNK_ENTRIES).clamp(1, MAX_CHUNKS);
    build_diff_rows_chunked(
        &diff_ir,
        &sides,
        &ignore,
        options,
        estimated_num_rows,
        num_chunks,
        cancel_flag,
    )
}

/// The rows don't depend on the chunk count.
fn build_diff_rows_chunked<T: RawTokenTrait>(
    diff_ir: &DiffIR,
    sides: &RowSides<T>,
    ignore: &IgnoreMask,
    options: &DiffBuilderOptions,
    estimated_num_rows: usize,
    num_chunks: usize,
    cancel_flag: &AtomicBool,
) -> Option<Vec<DiffRow>> {
    let (entries, char_ranges) = (&diff_ir.entries, &diff_ir.char_ranges);
    let (tokens_source, tokens_target) = (sides.tokens_source, sides.tokens_target);
    let ranges = chunk_ranges(entries, tokens_source, num_chunks);
    let build_chunk = |range: &Range<usize>| {
        let capacity = estimated_num_rows * range.len() / entries.len().max(1) + 1;
        let mut builder =
            DiffBuilder::with_capacity(tokens_source, tokens_target, options, capacity);
        builder.dimmed = (&ignore.matched_source, &ignore.matched_target);
        builder.char_ranges = (&char_ranges.source, &char_ranges.target);
        for (idx, diff_result) in entries[range.clone()].iter().enumerate() {
            if idx % 4096 == 0 && cancel_flag.load(Ordering::Relaxed) {
                return None;
            }
            match &diff_result.operation {
                DiffOp::Equal(_) => builder.handle_match(diff_result.clone()),
                DiffOp::Delete => builder.handle_diff(diff_result.clone(), true),
                DiffOp::Insert => builder.handle_diff(diff_result.clone(), false),
            }
        }
        if range.end != entries.len() {
            let (left, right) = (&builder.left, &builder.right);
            assert!(
                left.buf.is_empty() && right.buf.is_empty(),
                "chunk {range:?} must end at a seam"
            );
            assert!(!left.active_diff && !right.active_diff);
        }
        Some(builder.finish_counted())
    };
    if ranges.len() == 1 {
        return build_chunk(&ranges[0]).map(|(rows, ..)| rows);
    }

    let chunks: Vec<_> = ranges.par_iter().map(build_chunk).collect::<Option<_>>()?;
    let mut rows = Vec::with_capacity(chunks.iter().map(|(rows, ..)| rows.len()).sum());
    let (mut left_offset, mut right_offset) = (0, 0);
    for (chunk_rows, left_lines, right_lines) in chunks {
        rows.extend(chunk_rows.into_iter().map(|mut row| {
            offset_line_num(&mut row.left, left_offset);
            offset_line_num(&mut row.right, right_offset);
            row
        }));
        left_offset += left_lines;
        right_offset += right_lines;
    }
    Some(rows)
}

/// A chunk's line numbers start at 1. Rows without a line (-1) keep it.
fn offset_line_num(content: &mut LineContent, offset: i32) {
    if let LineContent::Code { line_num, .. } = content
        && *line_num > 0
    {
        *line_num += offset;
    }
}

/// Splits `entries` into at most `num_chunks` ranges of about equal length. Every range but the
/// last ends with an Equal Newline (a seam): the builder flushes both sides there, so the next
/// range starts from a fresh builder and only the line numbers carry over.
fn chunk_ranges<T: RawTokenTrait>(
    entries: &[DiffResult],
    tokens_source: Option<&[T]>,
    num_chunks: usize,
) -> Vec<Range<usize>> {
    let Some(tokens_source) = tokens_source else {
        return vec![Range {
            start: 0,
            end: entries.len(),
        }];
    };
    let is_seam = |entry: &DiffResult| {
        matches!(entry.operation, DiffOp::Equal(_)) && {
            let idx = entry
                .token_source_idx
                .expect("Equal op must have source index");
            tokens_source[idx as usize].as_ref().kind == TokenKind::Newline
        }
    };

    let mut ranges = Vec::with_capacity(num_chunks);
    let mut start = 0;
    for i in 1..num_chunks {
        let target = (entries.len() * i / num_chunks).max(start);
        let Some(seam) = entries[target..].iter().position(is_seam) else {
            break;
        };
        let end = target + seam + 1;
        if end < entries.len() {
            ranges.push(start..end);
            start = end;
        }
    }
    ranges.push(start..entries.len());
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_harness::DiffTestHarness;

    #[test]
    fn test_build_diff_rows_header_edit() {
        let s1 = "\t#define hello_there\n\t// Comment\n";
        let s2 = "\t#define world_here\n\t// Comment\n";
        let path = vec![
            (0, 0),
            (1, 1),
            (2, 1),
            (2, 2),
            (3, 3),
            (4, 4),
            (5, 5),
            (6, 6),
        ];

        let harness = DiffTestHarness::new(
            s1,
            s2,
            path,
            DiffBuilderOptions {
                ghost_rows: false,
                ..Default::default()
            },
            4,
        );

        harness.assert_row(0, 1, 1, "\t#define hello_there\n", "\t#define world_here\n");
        harness.assert_row(1, 2, 2, "\t// Comment\n", "\t// Comment\n");
    }

    mod chunks {
        use std::sync::{Arc, atomic::AtomicBool};

        use super::*;
        use crate::{
            ignore::IgnorePatterns,
            lexer::{Lexer, RawToken},
            myers::{DiffInput, DiffPhases, MyersDiffAlgorithm, myers_diff_path},
        };

        // Hunks that add and remove lines, a deleted last line without a newline, and equal
        // lines between them as seams.
        const S1: &str = "fn f() {\n    let a = 1; // old\n    b();\n    c();\n}\nx\ny\nend";
        const S2: &str = "fn f() {\n    let a = 2; // new\n\n    added();\n    b();\n}\nx\nz\ny\n";

        fn lex(s: &str) -> Vec<RawToken> {
            Lexer::new(s).collect()
        }

        fn diff_ir(t1: &[RawToken], t2: &[RawToken], options: &DiffBuilderOptions) -> DiffIR {
            let cmp = |a: &RawToken, b: &RawToken| {
                a.kind == b.kind && S1[a.span.clone()] == S2[b.span.clone()]
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let mask = options.ignore.mask(t1, S1, t2, S2);
            let path = myers_diff_path(
                MyersDiffAlgorithm::Linear,
                DiffInput {
                    source: t1,
                    target: t2,
                    source_text: S1,
                    target_text: S2,
                    ignore: &mask,
                },
                cmp,
                DiffPhases::default(),
                &[],
                cancel.clone(),
            )
            .expect("not cancelled");
            DiffIR::new(&path, true, cancel).expect("not cancelled")
        }

        #[test]
        fn ranges_cover_the_ir_and_all_but_the_last_end_at_an_equal_newline() {
            let (t1, t2) = (lex(S1), lex(S2));
            let ir = diff_ir(&t1, &t2, &DiffBuilderOptions::default());
            let mut max_ranges = 0;
            for num_chunks in 1..=ir.entries.len() + 1 {
                let ranges = chunk_ranges(&ir.entries, Some(&t1), num_chunks);
                assert!(ranges.len() <= num_chunks, "{num_chunks}: {ranges:?}");
                assert_eq!(ranges.first().unwrap().start, 0, "{num_chunks}");
                assert_eq!(ranges.last().unwrap().end, ir.entries.len(), "{num_chunks}");
                for pair in ranges.windows(2) {
                    assert_eq!(pair[0].end, pair[1].start, "{num_chunks}: {ranges:?}");
                    assert!(!pair[0].is_empty(), "{num_chunks}: {ranges:?}");
                    let last = &ir.entries[pair[0].end - 1];
                    assert!(matches!(last.operation, DiffOp::Equal(_)), "{num_chunks}");
                    let token = &t1[last.token_source_idx.unwrap() as usize];
                    assert_eq!(token.kind, TokenKind::Newline, "{num_chunks}");
                }
                max_ranges = max_ranges.max(ranges.len());
            }
            // With enough chunks every equal newline before the last entry ends a range.
            let seams = ir.entries[..ir.entries.len() - 1]
                .iter()
                .filter(|e| {
                    matches!(e.operation, DiffOp::Equal(_))
                        && t1[e.token_source_idx.unwrap() as usize].kind == TokenKind::Newline
                })
                .count();
            assert!(seams >= 4, "the fixture has equal lines between its hunks");
            assert_eq!(max_ranges, seams + 1);
            // Without source tokens there is no seam to find.
            assert_eq!(
                chunk_ranges::<RawToken>(&ir.entries, None, 4),
                [Range {
                    start: 0,
                    end: ir.entries.len()
                }]
            );
        }

        #[test]
        fn rows_are_identical_for_every_chunk_count() {
            let (t1, t2) = (lex(S1), lex(S2));
            let ignore_all = IgnoreOptions {
                whitespace: true,
                comments: true,
                patterns: IgnorePatterns::new(r"\d"),
                ..Default::default()
            };
            for (ignore, ghost_rows) in [
                (IgnoreOptions::default(), false),
                (IgnoreOptions::default(), true),
                (ignore_all.clone(), false),
                (ignore_all, true),
            ] {
                let options = DiffBuilderOptions {
                    ignore,
                    ghost_rows,
                    ..Default::default()
                };
                let ir = diff_ir(&t1, &t2, &options);
                // Small enough for build_diff_rows to build it as one chunk.
                let rows = build_diff_rows(
                    ir.clone(),
                    RowSides {
                        tokens_source: Some(&t1[..]),
                        tokens_target: Some(&t2[..]),
                        text_source: S1,
                        text_target: S2,
                    },
                    &options,
                    1,
                );
                let reference = format!("{rows:#?}");
                let ignore = options.ignore.mask(&t1, S1, &t2, S2);
                let ir = diff_ir_hide_ignored(ir, &ignore);
                let build = |num_chunks| {
                    let rows = build_diff_rows_chunked(
                        &ir,
                        &RowSides {
                            tokens_source: Some(&t1[..]),
                            tokens_target: Some(&t2[..]),
                            text_source: S1,
                            text_target: S2,
                        },
                        &ignore,
                        &options,
                        1,
                        num_chunks,
                        &AtomicBool::new(false),
                    )
                    .expect("not cancelled");
                    format!("{rows:#?}")
                };
                assert_eq!(build(1), reference, "{options:?}");
                for num_chunks in 2..=ir.entries.len() + 1 {
                    assert_eq!(
                        build(num_chunks),
                        reference,
                        "{options:?}, {num_chunks} chunks"
                    );
                }
            }
        }

        #[test]
        fn a_cancelled_build_returns_none_and_an_uncancelled_one_the_rows() {
            let (t1, t2) = (lex(S1), lex(S2));
            let options = DiffBuilderOptions::default();
            let ir = diff_ir(&t1, &t2, &options);
            let build = |cancelled: bool| {
                build_diff_rows_cancellable(
                    ir.clone(),
                    RowSides {
                        tokens_source: Some(&t1[..]),
                        tokens_target: Some(&t2[..]),
                        text_source: S1,
                        text_target: S2,
                    },
                    &options,
                    1,
                    &AtomicBool::new(cancelled),
                )
            };
            let rows = build_diff_rows(
                ir.clone(),
                RowSides {
                    tokens_source: Some(&t1[..]),
                    tokens_target: Some(&t2[..]),
                    text_source: S1,
                    text_target: S2,
                },
                &options,
                1,
            );

            assert!(build(true).is_none());
            assert_eq!(format!("{:#?}", build(false)), format!("{:#?}", Some(rows)));
            let ignore = options.ignore.mask(&t1, S1, &t2, S2);
            for num_chunks in [1, 4] {
                let chunked = build_diff_rows_chunked(
                    &ir,
                    &RowSides {
                        tokens_source: Some(&t1[..]),
                        tokens_target: Some(&t2[..]),
                        text_source: S1,
                        text_target: S2,
                    },
                    &ignore,
                    &options,
                    1,
                    num_chunks,
                    &AtomicBool::new(true),
                );
                assert!(chunked.is_none(), "{num_chunks} chunks");
            }
        }
    }

    mod line_then_token {
        use std::sync::{Arc, atomic::AtomicBool};

        use super::*;
        use crate::{
            ignore::IgnorePatterns,
            lexer::{Lexer, RawToken},
            myers::{DiffInput, DiffPhases, MyersDiffAlgorithm, myers_diff_path},
            test_harness::DiffTestHarness,
        };

        const ALGORITHMS: [MyersDiffAlgorithm; 3] = [
            MyersDiffAlgorithm::Trace,
            MyersDiffAlgorithm::Linear,
            MyersDiffAlgorithm::LinearMT,
        ];

        /// Rows built from the line-then-token diff; the harness lexes with the same lexer.
        fn harness<'a>(
            algorithm: MyersDiffAlgorithm,
            s1: &'a str,
            s2: &'a str,
            ghost_rows: bool,
        ) -> DiffTestHarness<'a> {
            let options = DiffBuilderOptions {
                ghost_rows,
                ..Default::default()
            };
            harness_with(algorithm, s1, s2, options)
        }

        /// Like `harness`, with the diff ignoring what `options.ignore` ignores.
        fn harness_with<'a>(
            algorithm: MyersDiffAlgorithm,
            s1: &'a str,
            s2: &'a str,
            options: DiffBuilderOptions,
        ) -> DiffTestHarness<'a> {
            let t1: Vec<RawToken> = Lexer::new(s1).collect();
            let t2: Vec<RawToken> = Lexer::new(s2).collect();
            let cmp = |a: &RawToken, b: &RawToken| {
                a.kind == b.kind && s1[a.span.clone()] == s2[b.span.clone()]
            };
            let path = myers_diff_path(
                algorithm,
                DiffInput {
                    source: &t1,
                    target: &t2,
                    source_text: s1,
                    target_text: s2,
                    ignore: &options.ignore.mask(&t1, s1, &t2, s2),
                },
                cmp,
                DiffPhases::default(),
                &[],
                Arc::new(AtomicBool::new(false)),
            )
            .expect("not cancelled");
            DiffTestHarness::new(s1, s2, path, options, 8)
        }

        #[test]
        fn changed_lines_carry_their_change_kind_with_or_without_row_highlighting() {
            let s1 = "same\nold\nsame\n";
            let s2 = "same\nnew\nsame\n";
            let bg = |content: &LineContent| match content {
                LineContent::Code { bg, .. } => *bg,
                _ => panic!("not code"),
            };
            for algorithm in ALGORITHMS {
                for highlight_rows in [true, false] {
                    let options = DiffBuilderOptions {
                        highlight_rows,
                        ghost_rows: false,
                        ..Default::default()
                    };
                    let h = harness_with(algorithm, s1, s2, options);
                    let rows: Vec<_> = h
                        .rows()
                        .iter()
                        .map(|r| (bg(&r.left), bg(&r.right)))
                        .collect();
                    let changed = (RowBg::Delete, RowBg::Insert);
                    let none = (RowBg::None, RowBg::None);
                    assert_eq!(
                        rows,
                        [none, changed, none],
                        "{algorithm:?} highlight_rows: {highlight_rows}"
                    );
                }
            }
        }

        #[test]
        fn only_highlight_rows_changing_needs_no_row_rebuild() {
            let base = DiffBuilderOptions::default();
            let highlight = DiffBuilderOptions {
                highlight_rows: !base.highlight_rows,
                ..base.clone()
            };
            assert!(!DiffBuilderOptions::need_invalidation(&base, &highlight));
            let marks = DiffBuilderOptions {
                mark_scopes: !base.mark_scopes,
                mark_lines: !base.mark_lines,
                mark_tokens: !base.mark_tokens,
                mark_chars: !base.mark_chars,
                ..base.clone()
            };
            assert!(!DiffBuilderOptions::need_invalidation(&base, &marks));

            let ghost = DiffBuilderOptions {
                ghost_rows: !base.ghost_rows,
                ..base.clone()
            };
            assert!(DiffBuilderOptions::need_invalidation(&base, &ghost));

            let diff_only = DiffBuilderOptions {
                diff_only_with_extra_rows: Some(2),
                ..base.clone()
            };
            assert!(DiffBuilderOptions::need_invalidation(&base, &diff_only));
        }

        #[test]
        fn line_inserted_mid_hunk_gets_its_own_row() {
            let s1 = "let a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\n";
            let s2 = "let a = 10;\nlet b = 20;\nnew();\nlet c = 30;\nlet d = 40;\n";
            for algorithm in ALGORITHMS {
                let h = harness(algorithm, s1, s2, false);
                h.assert_row(0, 1, 1, "let a = 1;\n", "let a = 10;\n");
                h.assert_row(1, 2, 2, "let b = 2;\n", "let b = 20;\n");
                h.assert_row(2, -1, 3, "VOID", "new();\n");
                h.assert_row(3, 3, 4, "let c = 3;\n", "let c = 30;\n");
                h.assert_row(4, 4, 5, "let d = 4;\n", "let d = 40;\n");

                // Ghost tokens inline: each row carries the other side's changed tokens.
                let h = harness(algorithm, s1, s2, true);
                h.assert_row(0, 1, 1, "let a = 110;\n", "let a = 110;\n");
                h.assert_row(1, 2, 2, "let b = 220;\n", "let b = 220;\n");
                h.assert_row(2, -1, 3, "new();\n", "new();\n");
                h.assert_row(3, 3, 4, "let c = 330;\n", "let c = 330;\n");
                h.assert_row(4, 4, 5, "let d = 440;\n", "let d = 440;\n");
            }
        }

        #[test]
        fn equal_lines_between_a_pure_insert_and_a_delete_at_eof() {
            let s1 = "one\ntwo\nthree\nfour\nfive";
            let s2 = "one\ntwo\nthree\nadded\nfour\n";
            for algorithm in ALGORITHMS {
                for ghost_rows in [false, true] {
                    let h = harness(algorithm, s1, s2, ghost_rows);
                    let (ghost_added, ghost_five) = match ghost_rows {
                        false => ("VOID", "VOID"),
                        true => ("added\n", "five"),
                    };
                    h.assert_row(0, 1, 1, "one\n", "one\n");
                    h.assert_row(1, 2, 2, "two\n", "two\n");
                    h.assert_row(2, 3, 3, "three\n", "three\n");
                    h.assert_row(3, -1, 4, ghost_added, "added\n");
                    h.assert_row(4, 4, 5, "four\n", "four\n");
                    h.assert_row(5, 5, -1, "five", ghost_five);
                }
            }
        }

        #[test]
        fn ignored_comment_changes_are_hidden_and_form_no_diff_span() {
            let s1 = "fn f() {\n    let a = 1; // old\n    /* note */ b();\n    c();\n}\n";
            let s2 = "fn f() {\n    let a = 1; // new text\n    /* a longer note */ b();\n    c(); // added\n}\n";
            // A row is a diff span when it shows a change that isn't hidden (precompute_diff_spans
            // in zdiff-gui).
            let has_visible_change = |content: &LineContent| match content {
                LineContent::Code { tokens, .. } => tokens.iter().any(|(res, _, _)| {
                    !res.hide_in_diff && !matches!(res.operation, DiffOp::Equal(_))
                }),
                _ => false,
            };
            for algorithm in ALGORITHMS {
                for ghost_rows in [false, true] {
                    let options = DiffBuilderOptions {
                        ignore: IgnoreOptions {
                            comments: true,
                            ..Default::default()
                        },
                        ghost_rows,
                        ..Default::default()
                    };
                    let h = harness_with(algorithm, s1, s2, options);
                    h.assert_row(0, 1, 1, "fn f() {\n", "fn f() {\n");
                    // Hidden edits still carry ghosts, as hidden whitespace does.
                    let (l1, r1, l2, r2, l3, r3) = match ghost_rows {
                        false => (
                            "    let a = 1; // old\n",
                            "    let a = 1; // new text\n",
                            "    /* note */ b();\n",
                            "    /* a longer note */ b();\n",
                            "    c();\n",
                            "    c(); // added\n",
                        ),
                        true => (
                            "    let a = 1; // old// new text\n",
                            "    let a = 1; // old// new text\n",
                            "    /* a longer note */ b();\n",
                            "    /* a longer note */ b();\n",
                            "    c(); // added\n",
                            "    c(); // added\n",
                        ),
                    };
                    h.assert_row(1, 2, 2, l1, r1);
                    h.assert_row(2, 3, 3, l2, r2);
                    h.assert_row(3, 4, 4, l3, r3);
                    h.assert_row(4, 5, 5, "}\n", "}\n");
                    assert_eq!(h.rows().len(), 5, "{algorithm:?}, ghosts {ghost_rows}");
                    for (idx, row) in h.rows().iter().enumerate() {
                        assert!(
                            !has_visible_change(&row.left) && !has_visible_change(&row.right),
                            "{algorithm:?}, ghosts {ghost_rows}: row {idx} is a diff span"
                        );
                    }

                    // With the option off the same rows are diff spans.
                    let h = harness(algorithm, s1, s2, ghost_rows);
                    let spans = h
                        .rows()
                        .iter()
                        .filter(|row| {
                            has_visible_change(&row.left) || has_visible_change(&row.right)
                        })
                        .count();
                    assert_eq!(spans, 3, "{algorithm:?}, ghosts {ghost_rows}");
                }
            }
        }

        #[test]
        fn line_ending_and_file_marker_changes_form_no_diff_span() {
            let has_visible_change = |content: &LineContent| match content {
                LineContent::Code { tokens, .. } => tokens.iter().any(|(res, _, _)| {
                    !res.hide_in_diff && !matches!(res.operation, DiffOp::Equal(_))
                }),
                _ => false,
            };
            let line_endings = IgnoreOptions {
                line_endings: true,
                ..Default::default()
            };
            let file_markers = IgnoreOptions {
                file_markers: true,
                ..Default::default()
            };
            let both = IgnoreOptions {
                line_endings: true,
                file_markers: true,
                ..Default::default()
            };
            let cases = [
                (
                    &line_endings,
                    "a\r\nb\r\n",
                    "a\nb\n",
                    ["a\r\n", "b\r\n"],
                    ["a\r\n", "b\r\n"],
                ),
                (
                    &line_endings,
                    "a\nb\r",
                    "a\r\nb\n",
                    ["a\n", "b\r"],
                    ["a\n", "b\r"],
                ),
                (
                    &file_markers,
                    "\u{feff}a\nb",
                    "a\nb\n",
                    ["\u{feff}a\n", "b"],
                    ["a\n", "b\n"],
                ),
                (
                    &file_markers,
                    "a\nb\n",
                    "a\nb",
                    ["a\n", "b\n"],
                    ["a\n", "b"],
                ),
                (
                    &both,
                    "\u{feff}a\r\nb\r\n",
                    "a\nb",
                    ["\u{feff}a\r\n", "b\r\n"],
                    ["a\r\n", "b"],
                ),
            ];
            for algorithm in ALGORITHMS {
                for ghost_rows in [false, true] {
                    for (ignore, s1, s2, left, right) in &cases {
                        let options = DiffBuilderOptions {
                            ignore: (*ignore).clone(),
                            ghost_rows,
                            ..Default::default()
                        };
                        let h = harness_with(algorithm, s1, s2, options);
                        if !ghost_rows {
                            h.assert_row(0, 1, 1, left[0], right[0]);
                            h.assert_row(1, 2, 2, left[1], right[1]);
                        }
                        assert_eq!(h.rows().len(), 2, "{algorithm:?}, {ghost_rows}, {s1:?}");
                        for (idx, row) in h.rows().iter().enumerate() {
                            assert!(
                                !has_visible_change(&row.left) && !has_visible_change(&row.right),
                                "{algorithm:?}, {s1:?}: row {idx} is a diff span"
                            );
                        }
                    }
                }
                for (_, s1, s2, ..) in &cases {
                    let h = harness(algorithm, s1, s2, false);
                    assert!(
                        h.rows()
                            .iter()
                            .any(|row| has_visible_change(&row.left)
                                || has_visible_change(&row.right)),
                        "{algorithm:?}, {s1:?}: no diff span with the options off"
                    );
                }
            }
        }

        #[test]
        fn lines_differing_only_in_matched_text_form_no_diff_span_and_are_dimmed() {
            let s1 = "[12:00:01] start\nkeep(1);\n[12:00:02] done\n";
            let s2 = "[12:00:05] start\nkeep(1);\n[12:00:09] done\n";
            let (t1, t2): (Vec<RawToken>, Vec<RawToken>) =
                (Lexer::new(s1).collect(), Lexer::new(s2).collect());
            let has_visible_change = |content: &LineContent| match content {
                LineContent::Code { tokens, .. } => tokens.iter().any(|(res, _, _)| {
                    !res.hide_in_diff && !matches!(res.operation, DiffOp::Equal(_))
                }),
                _ => false,
            };
            // The timestamp is bytes 1..9 of its line; nothing else matches, not even `1`.
            let in_timestamp = |text: &str, token: &RawToken| {
                let line_start = text[..token.span.start].rfind('\n').map_or(0, |i| i + 1);
                text[line_start..].starts_with('[')
                    && token.span.start > line_start
                    && token.span.end <= line_start + 9
            };
            for algorithm in ALGORITHMS {
                for ghost_rows in [false, true] {
                    let options = DiffBuilderOptions {
                        ignore: IgnoreOptions {
                            patterns: IgnorePatterns::new(r"\d\d:\d\d:\d\d"),
                            ..Default::default()
                        },
                        ghost_rows,
                        ..Default::default()
                    };
                    let h = harness_with(algorithm, s1, s2, options);
                    if !ghost_rows {
                        h.assert_row(0, 1, 1, "[12:00:01] start\n", "[12:00:05] start\n");
                        h.assert_row(1, 2, 2, "keep(1);\n", "keep(1);\n");
                        h.assert_row(2, 3, 3, "[12:00:02] done\n", "[12:00:09] done\n");
                    }
                    assert_eq!(h.rows().len(), 3, "{algorithm:?}, ghosts {ghost_rows}");
                    for (idx, row) in h.rows().iter().enumerate() {
                        assert!(
                            !has_visible_change(&row.left) && !has_visible_change(&row.right),
                            "{algorithm:?}, ghosts {ghost_rows}: row {idx} is a diff span"
                        );
                        for (content, text, tokens, is_left) in
                            [(&row.left, s1, &t1, true), (&row.right, s2, &t2, false)]
                        {
                            let LineContent::Code {
                                tokens: row_tokens, ..
                            } = content
                            else {
                                panic!("row {idx} is not code");
                            };
                            for (res, is_dimmed, _) in row_tokens.iter().filter(|(_, _, g)| !g) {
                                let token_idx = if is_left {
                                    res.token_source_idx
                                } else {
                                    res.token_target_idx
                                };
                                let token = &tokens[token_idx.unwrap() as usize];
                                assert_eq!(
                                    *is_dimmed,
                                    in_timestamp(text, token),
                                    "{algorithm:?}, ghosts {ghost_rows}: row {idx} {:?}",
                                    &text[token.span.clone()]
                                );
                            }
                        }
                    }

                    // Without patterns the timestamp rows are diff spans.
                    let h = harness(algorithm, s1, s2, ghost_rows);
                    let spans = h
                        .rows()
                        .iter()
                        .filter(|row| {
                            has_visible_change(&row.left) || has_visible_change(&row.right)
                        })
                        .count();
                    assert_eq!(spans, 2, "{algorithm:?}, ghosts {ghost_rows}");
                }
            }
        }

        #[test]
        fn a_changed_line_stays_beside_its_counterpart_next_to_fully_ignored_lines() {
            let pairs = [
                ("    // a\nfn f() {}\n", "    // b\n\n"),
                ("fn f() {}\n    // a\n", "\n    // b\n"),
                (
                    "x();\n    // a\n    // b\n    // c\nfn f() {}\ny();\n",
                    "x();\n    // d\n    // e\n    // f\n\ny();\n",
                ),
            ];
            let line_num = |content: &LineContent| match content {
                LineContent::Code { line_num, .. } => *line_num,
                _ => -1,
            };
            for (s1, s2) in pairs {
                for algorithm in ALGORITHMS {
                    for ghost_rows in [false, true] {
                        let options = DiffBuilderOptions {
                            ignore: IgnoreOptions {
                                whitespace: true,
                                patterns: IgnorePatterns::new("//.*"),
                                ..Default::default()
                            },
                            ghost_rows,
                            ..Default::default()
                        };
                        let h = harness_with(algorithm, s1, s2, options);
                        let rows: Vec<(i32, i32)> = h
                            .rows()
                            .iter()
                            .map(|row| (line_num(&row.left), line_num(&row.right)))
                            .collect();
                        let expected: Vec<(i32, i32)> =
                            (1..=s1.lines().count() as i32).map(|n| (n, n)).collect();
                        assert_eq!(
                            rows, expected,
                            "{s1:?} vs {s2:?}, {algorithm:?}, ghosts {ghost_rows}"
                        );
                    }
                }
            }
        }

        #[test]
        fn a_changed_line_pairs_with_its_counterpart_not_a_surplus_fully_ignored_line() {
            let target = "x();\n// c\nbar\ny();\n";
            let cases = [
                (
                    "x();\n// a\nfoo\n// b\ny();\n",
                    target,
                    vec![vec![(1, 1), (2, 2), (3, 3), (4, -1), (5, 4)]],
                ),
                (
                    "x();\n// a\n// b\nfoo\ny();\n",
                    target,
                    vec![
                        vec![(1, 1), (2, 2), (3, -1), (4, 3), (5, 4)],
                        vec![(1, 1), (2, -1), (3, 2), (4, 3), (5, 4)],
                    ],
                ),
                (
                    "x();\nfoo1();\n// b\nfoo2();\ny();\n",
                    "x();\nbar1();\nbar2();\ny();\n",
                    vec![vec![(1, 1), (2, 2), (3, -1), (4, 3), (5, 4)]],
                ),
                (
                    "x();\nfoo\nfn f() {}\ny();\n",
                    "x();\nbar\n\ny();\n",
                    vec![vec![(1, 1), (2, 2), (3, 3), (4, 4)]],
                ),
                (
                    "x();\nfoo();\nbar();\ny();\n",
                    "x();\nfoo2();\n// bar();\ny();\n",
                    vec![vec![(1, 1), (2, 2), (3, 3), (4, 4)]],
                ),
            ];
            let line_num = |content: &LineContent| match content {
                LineContent::Code { line_num, .. } => *line_num,
                _ => -1,
            };
            let mirrored = cases.iter().map(|(s1, s2, accepted)| {
                let swapped = accepted
                    .iter()
                    .map(|rows| rows.iter().map(|&(l, r)| (r, l)).collect())
                    .collect();
                (*s2, *s1, swapped)
            });
            let both_ways = cases.iter().cloned().chain(mirrored);
            let mut failures = Vec::new();
            for (s1, s2, accepted) in both_ways {
                for algorithm in ALGORITHMS {
                    for ghost_rows in [false, true] {
                        let options = DiffBuilderOptions {
                            ignore: IgnoreOptions {
                                whitespace: true,
                                patterns: IgnorePatterns::new("//.*"),
                                ..Default::default()
                            },
                            ghost_rows,
                            ..Default::default()
                        };
                        let h = harness_with(algorithm, s1, s2, options);
                        let rows: Vec<(i32, i32)> = h
                            .rows()
                            .iter()
                            .map(|row| (line_num(&row.left), line_num(&row.right)))
                            .collect();
                        if !accepted.contains(&rows) {
                            failures.push(format!(
                                "{s1:?} vs {s2:?}, {algorithm:?}, ghosts {ghost_rows}: {rows:?}"
                            ));
                        }
                    }
                }
            }
            assert!(failures.is_empty(), "{failures:#?}");
        }

        #[test]
        fn whole_lines_hide_surplus_matched_lines_with_their_breaks_while_whitespace_counts() {
            let cases = [
                (
                    "a\n#x\n#y\nb\n",
                    "a\n#p\nb\n",
                    vec![
                        vec![(1, 1), (2, 2), (3, -1), (4, 3)],
                        vec![(1, 1), (2, -1), (3, 2), (4, 3)],
                    ],
                    0,
                ),
                (
                    "x();\n    # a\nfoo\n    # b\ny();\n",
                    "x();\n    # c\nbar\ny();\n",
                    vec![vec![(1, 1), (2, 2), (3, 3), (4, -1), (5, 4)]],
                    1,
                ),
            ];
            let line_num = |content: &LineContent| match content {
                LineContent::Code { line_num, .. } => *line_num,
                _ => -1,
            };
            let has_visible_change = |content: &LineContent| match content {
                LineContent::Code { tokens, .. } => tokens.iter().any(|(res, _, _)| {
                    !res.hide_in_diff && !matches!(res.operation, DiffOp::Equal(_))
                }),
                _ => false,
            };
            let mirrored = cases.iter().map(|(s1, s2, accepted, changed)| {
                let swapped = accepted
                    .iter()
                    .map(|rows| rows.iter().map(|&(l, r)| (r, l)).collect())
                    .collect();
                (*s2, *s1, swapped, *changed)
            });
            let both_ways = cases.iter().cloned().chain(mirrored);
            let mut failures = Vec::new();
            for (s1, s2, accepted, changed) in both_ways {
                for algorithm in ALGORITHMS {
                    for ghost_rows in [false, true] {
                        for regex_whole_lines in [true, false] {
                            let options = DiffBuilderOptions {
                                ignore: IgnoreOptions {
                                    patterns: IgnorePatterns::new("#.*"),
                                    regex_whole_lines,
                                    ..Default::default()
                                },
                                ghost_rows,
                                ..Default::default()
                            };
                            let h = harness_with(algorithm, s1, s2, options);
                            let rows: Vec<(i32, i32)> = h
                                .rows()
                                .iter()
                                .map(|row| (line_num(&row.left), line_num(&row.right)))
                                .collect();
                            let changed_rows = h
                                .rows()
                                .iter()
                                .filter(|row| {
                                    has_visible_change(&row.left) || has_visible_change(&row.right)
                                })
                                .count();
                            let ok = if regex_whole_lines {
                                accepted.contains(&rows) && changed_rows == changed
                            } else {
                                changed_rows > changed
                            };
                            if !ok {
                                failures.push(format!(
                                    "{s1:?} vs {s2:?}, {algorithm:?}, ghosts {ghost_rows}, \
                                     whole lines {regex_whole_lines}: {rows:?}, {changed_rows} changed"
                                ));
                            }
                        }
                    }
                }
            }
            assert!(failures.is_empty(), "{failures:#?}");
        }
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::cached_file::CachedFile;
    use crate::diff_ir::DiffIR;
    use crate::lexer::RawToken;
    use crate::myers::{
        myers_backtrack, myers_diff_linear, myers_diff_linear_mt, myers_diff_trace,
    };
    use std::fs::File;
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use tempfile::tempdir;

    fn run_reconstruction_test(s1: &str, s2: &str) {
        let dir = tempdir().unwrap();
        let p1 = dir.path().join("file1.rs");
        let p2 = dir.path().join("file2.rs");

        File::create(&p1).unwrap().write_all(s1.as_bytes()).unwrap();
        File::create(&p2).unwrap().write_all(s2.as_bytes()).unwrap();

        let f1 = CachedFile::<RawToken>::new(p1.clone().into(), p1).unwrap();
        let f2 = CachedFile::<RawToken>::new(p2.clone().into(), p2).unwrap();

        let cmp = |t1: &RawToken, t2: &RawToken| {
            f1.contents[t1.span.clone()] == f2.contents[t2.span.clone()]
        };

        const MYERS_LINEAR: bool = true;
        let path = if MYERS_LINEAR {
            const MYERS_LINEAR_MT: bool = false;
            if MYERS_LINEAR_MT {
                myers_diff_linear_mt(
                    &f1.tokens,
                    &f2.tokens,
                    cmp,
                    Arc::new(AtomicBool::new(false)),
                )
                .expect("Myers linear MT failed")
            } else {
                myers_diff_linear(
                    &f1.tokens,
                    &f2.tokens,
                    cmp,
                    Arc::new(AtomicBool::new(false)),
                )
                .expect("Myers linear failed")
            }
        } else {
            let trace = myers_diff_trace(&f1.tokens, &f2.tokens, cmp);
            myers_backtrack(
                trace,
                f1.tokens.len() as i32,
                f2.tokens.len() as i32,
                Arc::new(AtomicBool::new(false)),
            )
            .expect("Myers backtrack failed")
        };

        let rows = build_diff_rows(
            DiffIR::new(&path, false, Arc::new(AtomicBool::new(false))).unwrap(),
            RowSides {
                tokens_source: Some(&f1.tokens),
                tokens_target: Some(&f2.tokens),
                text_source: &f1.contents,
                text_target: &f2.contents,
            },
            &DiffBuilderOptions {
                ignore: IgnoreOptions::default(),
                ghost_rows: false,
                ..Default::default()
            },
            f1.metadata.num_lines().max(f2.metadata.num_lines()),
        );

        let mut left_res = String::new();
        let mut right_res = String::new();

        for row in rows {
            if let LineContent::Code { tokens, .. } = row.left {
                for (res, _, _) in tokens {
                    if res.operation != DiffOp::Insert {
                        let idx = res.token_source_idx.expect("Source index missing");
                        left_res
                            .push_str(&f1.contents[f1.tokens[idx as usize].as_ref().span.clone()]);
                    }
                }
            }
            if let LineContent::Code { tokens, .. } = row.right {
                for (res, _, _) in tokens {
                    if res.operation != DiffOp::Delete {
                        let idx = res.token_target_idx.expect("Target index missing");
                        right_res
                            .push_str(&f2.contents[f2.tokens[idx as usize].as_ref().span.clone()]);
                    }
                }
            }
        }

        assert_eq!(s1, left_res, "Source reconstruction failed");
        assert_eq!(s2, right_res, "Target reconstruction failed");
    }

    #[test]
    fn test_reconstruct_basic_edit() {
        run_reconstruction_test(
            "fn main() {\n    let x = 10;\n}\n",
            "fn main() {\n    let x = 20;\n    let y = 30;\n}\n",
        );
    }

    #[test]
    fn test_reconstruct_empty_to_content() {
        run_reconstruction_test("", "println!(\"hello world\");\n");
    }

    #[test]
    fn test_reconstruct_trailing_newlines() {
        run_reconstruction_test("line\n", "line\n\n\n");
    }

    #[test]
    fn test_reconstruct_complex_whitespace() {
        run_reconstruction_test("\t\tindent\n    spaces\n", "\t\tindent;\n    spaces;\n");
    }

    #[test]
    fn test_reconstruct_simple_ignore_whitespace() {
        run_reconstruction_test("pub trait Processor {", "pub trait \nProcessor {");
    }
}

use std::{fmt::Write, ops::Range};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectMode {
    Replace,
    Extend,
    Toggle,
    AddExtend,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ByteSelection {
    committed: Vec<Range<usize>>,
    anchor: Option<usize>,
    active: usize,
    spans_anchor: bool,
    ranges: Vec<Range<usize>>,
}

impl ByteSelection {
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn contains(&self, offset: usize) -> bool {
        contains(&self.ranges, offset)
    }

    pub fn apply(&mut self, offset: usize, mode: SelectMode) {
        let mode = match mode {
            SelectMode::Extend | SelectMode::AddExtend if self.anchor.is_none() => SelectMode::Replace,
            mode => mode,
        };
        match mode {
            SelectMode::Replace => {
                self.committed.clear();
                self.anchor = Some(offset);
            }
            SelectMode::Extend if !self.spans_anchor && self.anchor == Some(offset) => return,
            SelectMode::Extend => {}
            SelectMode::Toggle => {
                self.anchor = Some(offset);
                if self.contains(offset) {
                    self.committed = without(&self.ranges, offset);
                    self.active = offset;
                    self.spans_anchor = false;
                    self.update();
                    return;
                }
                self.committed = self.ranges.clone();
            }
            SelectMode::AddExtend => self.committed = self.ranges.clone(),
        }
        self.active = offset;
        self.spans_anchor = true;
        self.update();
    }

    pub fn select_range(&mut self, range: Range<usize>) {
        assert!(!range.is_empty(), "empty target range {range:?}");
        self.committed.clear();
        self.anchor = Some(range.end - 1);
        self.active = range.start;
        self.spans_anchor = true;
        self.update();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self) {
        let mut ranges = self.committed.clone();
        if let Some(anchor) = self.anchor.filter(|_| self.spans_anchor) {
            ranges.push(anchor.min(self.active)..anchor.max(self.active) + 1);
        }
        self.ranges = merged(ranges);
    }
}

fn contains(ranges: &[Range<usize>], offset: usize) -> bool {
    let index = ranges.partition_point(|range| range.end <= offset);
    ranges.get(index).is_some_and(|range| range.start <= offset)
}

fn without(ranges: &[Range<usize>], offset: usize) -> Vec<Range<usize>> {
    ranges
        .iter()
        .flat_map(|range| match range.contains(&offset) {
            true => vec![range.start..offset, offset + 1..range.end],
            false => vec![range.clone()],
        })
        .filter(|range| !range.is_empty())
        .collect()
}

fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyFormat {
    Hex,
    Ascii,
    Offset,
}

pub fn ascii_char(byte: u8) -> char {
    match byte {
        0x20..=0x7E => byte as char,
        _ => '.',
    }
}

pub fn selection_text(bytes: &[u8], ranges: &[Range<usize>], format: CopyFormat) -> Option<String> {
    let mut lines = Vec::new();
    for range in ranges {
        if format == CopyFormat::Offset {
            lines.push(match range.len() {
                1 => format!("0x{:X}", range.start),
                _ => format!("0x{:X}-0x{:X}", range.start, range.end - 1),
            });
            continue;
        }
        let Some(range_bytes) = bytes.get(range.start..range.end.min(bytes.len())) else {
            continue;
        };
        if range_bytes.is_empty() {
            continue;
        }
        let mut line = String::with_capacity(range_bytes.len() * 3);
        for (i, &byte) in range_bytes.iter().enumerate() {
            match format {
                CopyFormat::Ascii => line.push(ascii_char(byte)),
                _ if i == 0 => write!(line, "{byte:02X}").unwrap(),
                _ => write!(line, " {byte:02X}").unwrap(),
            }
        }
        lines.push(line);
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub fn side_hex_text(sides: [&[u8]; 2], preferred: usize, ranges: &[Range<usize>]) -> Option<String> {
    let text = |side: usize| selection_text(sides[side], ranges, CopyFormat::Hex);
    text(preferred).or_else(|| text(1 - preferred))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(steps: &[(usize, SelectMode)]) -> ByteSelection {
        let mut selection = ByteSelection::default();
        for &(offset, mode) in steps {
            selection.apply(offset, mode);
        }
        selection
    }

    use SelectMode::*;

    #[test]
    fn a_click_selects_only_that_byte() {
        let s = selection(&[(3, Replace), (8, Extend), (20, Replace)]);
        assert_eq!(s.ranges(), [20..21]);
        assert_eq!(s.active(), 20);
    }

    #[test]
    fn shift_extends_from_the_anchor_in_either_direction() {
        assert_eq!(selection(&[(5, Replace), (9, Extend)]).ranges(), [5..10]);
        assert_eq!(selection(&[(5, Replace), (2, Extend)]).ranges(), [2..6]);
        let shrunk = selection(&[(5, Replace), (9, Extend), (7, Extend)]);
        assert_eq!(shrunk.ranges(), [5..8]);
        assert_eq!(shrunk.active(), 7);
    }

    #[test]
    fn ctrl_toggles_a_byte_into_its_own_range() {
        let s = selection(&[(5, Replace), (9, Toggle)]);
        assert_eq!(s.ranges(), [5..6, 9..10]);
        assert_eq!(s.active(), 9);
    }

    #[test]
    fn ctrl_on_a_selected_byte_splits_its_range() {
        let s = selection(&[(2, Replace), (8, Extend), (5, Toggle)]);
        assert_eq!(s.ranges(), [2..5, 6..9]);
        assert!(!s.contains(5));
        assert!(s.contains(6));
    }

    #[test]
    fn shift_after_ctrl_replaces_only_the_newest_range() {
        let s = selection(&[(2, Replace), (20, Toggle), (24, Extend), (22, Extend)]);
        assert_eq!(s.ranges(), [2..3, 20..23]);
    }

    #[test]
    fn ctrl_shift_adds_the_anchor_span_and_keeps_the_rest() {
        let s = selection(&[(2, Replace), (4, Extend), (10, Toggle), (12, AddExtend)]);
        assert_eq!(s.ranges(), [2..5, 10..13]);
        let s = selection(&[(10, Replace), (12, Extend), (6, AddExtend)]);
        assert_eq!(s.ranges(), [6..13]);
    }

    #[test]
    fn touching_ranges_merge() {
        let s = selection(&[(2, Replace), (4, Extend), (5, Toggle), (7, Extend)]);
        assert_eq!(s.ranges(), [2..8]);
    }

    #[test]
    fn a_toggled_off_byte_stays_off_until_extended() {
        let s = selection(&[(2, Replace), (6, Extend), (4, Toggle)]);
        assert_eq!(s.ranges(), [2..4, 5..7]);
        let s = selection(&[(2, Replace), (6, Extend), (4, Toggle), (9, Extend)]);
        assert_eq!(s.ranges(), [2..10]);
    }

    #[test]
    fn a_target_range_is_selected_with_the_cursor_on_its_first_byte() {
        let mut s = selection(&[(2, Replace), (40, Toggle)]);
        s.select_range(20..30);
        assert_eq!(s.ranges(), [20..30]);
        assert_eq!(s.active(), 20);
        s.apply(21, Extend);
        assert_eq!(s.ranges(), [21..30]);
    }

    #[test]
    fn extending_to_a_toggled_off_anchor_itself_keeps_it_off() {
        let s = selection(&[(2, Replace), (6, Extend), (4, Toggle), (4, Extend)]);
        assert_eq!(s.ranges(), [2..4, 5..7]);
        assert_eq!(s.active(), 4);
    }

    #[test]
    fn shift_with_nothing_selected_selects_only_that_byte() {
        assert_eq!(selection(&[(9, Extend)]).ranges(), [9..10]);
        assert_eq!(selection(&[(9, AddExtend)]).ranges(), [9..10]);
        let mut s = selection(&[(2, Replace), (6, Extend)]);
        s.clear();
        s.apply(40, Extend);
        assert_eq!(s.ranges(), [40..41]);
        s.apply(42, Extend);
        assert_eq!(s.ranges(), [40..43]);
    }

    #[test]
    fn copy_falls_back_to_the_side_that_has_the_bytes() {
        let (short, long): (&[u8], &[u8]) = (b"\x01\x02", b"\x01\x02\x03\x04");
        assert_eq!(side_hex_text([short, long], 0, &[0..2]).as_deref(), Some("01 02"));
        assert_eq!(side_hex_text([short, long], 0, &[2..4]).as_deref(), Some("03 04"));
        assert_eq!(side_hex_text([long, short], 1, &[1..3]).as_deref(), Some("02"));
        assert_eq!(side_hex_text([short, short], 0, &[5..6]), None);
    }

    #[test]
    fn clear_empties_the_selection() {
        let mut s = selection(&[(2, Replace), (6, Extend)]);
        s.clear();
        assert!(s.ranges().is_empty());
        assert!(!s.contains(2));
    }

    const BYTES: &[u8] = b"\xDE\xAD\xBE\xEFHi!\x00\x7F~";

    #[test]
    fn hex_copies_uppercase_space_separated_one_line_per_range() {
        assert_eq!(
            selection_text(BYTES, &[0..4], CopyFormat::Hex).as_deref(),
            Some("DE AD BE EF")
        );
        assert_eq!(
            selection_text(BYTES, &[0..2, 4..6], CopyFormat::Hex).as_deref(),
            Some("DE AD\n48 69")
        );
    }

    #[test]
    fn ascii_copies_like_the_ascii_column() {
        assert_eq!(
            selection_text(BYTES, &[3..10], CopyFormat::Ascii).as_deref(),
            Some(".Hi!..~")
        );
    }

    #[test]
    fn ranges_are_clipped_to_a_shorter_side() {
        assert_eq!(
            selection_text(BYTES, &[8..20], CopyFormat::Hex).as_deref(),
            Some("7F 7E")
        );
        assert_eq!(
            selection_text(BYTES, &[1..2, 30..40], CopyFormat::Ascii).as_deref(),
            Some(".")
        );
        assert_eq!(selection_text(BYTES, &[10..20], CopyFormat::Hex), None);
        assert_eq!(selection_text(BYTES, &[], CopyFormat::Hex), None);
    }

    #[test]
    fn offsets_copy_as_0x_hex_with_an_inclusive_end() {
        assert_eq!(
            selection_text(&[], &[0x1F..0x20, 0x10..0x30], CopyFormat::Offset).as_deref(),
            Some("0x1F\n0x10-0x2F")
        );
        assert_eq!(selection_text(&[], &[], CopyFormat::Offset), None);
    }
}

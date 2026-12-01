use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{BuildHasher, BuildHasherDefault, Hash, Hasher},
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use rayon::prelude::*;

use crate::{
    ignore::IgnoreMask,
    lexer::{RawTokenTrait, TokenKind},
    scope::scope_path,
    trace::{PhaseTrace, add_time, run_local, span, token_hunk},
};

pub type MyersPath = Vec<(i32, i32)>;
pub type MyersNumAddDelete = (u32, u32);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MyersDiffAlgorithm {
    Trace, // N+M^2 memory
    #[default]
    Linear, // N+M memory
    LinearMT, // N+M memory with multi-threading
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DiffPhases {
    pub scope: bool,
    pub line: bool,
    pub token: bool,
    pub character: bool,
}

impl Default for DiffPhases {
    fn default() -> Self {
        Self {
            scope: false,
            line: true,
            token: true,
            character: false,
        }
    }
}

impl DiffPhases {
    pub fn is_valid(self) -> bool {
        self.token || !self.character
    }

    pub fn all_off(self) -> bool {
        !(self.scope || self.line || self.token || self.character)
    }
}

/// Forces a source line and a target line to pair. Lines are 0-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pin {
    pub source: usize,
    pub target: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinError {
    OutOfRange {
        pin: Pin,
        source_lines: usize,
        target_lines: usize,
    },
    NotIncreasing {
        pin: Pin,
        previous: Pin,
    },
    PhasesOff,
}

impl std::fmt::Display for PinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            PinError::OutOfRange {
                pin,
                source_lines,
                target_lines,
            } => write!(
                f,
                "pin left #{} : right #{} is outside the files (left has {source_lines} lines, right has {target_lines})",
                pin.source + 1,
                pin.target + 1
            ),
            PinError::NotIncreasing { pin, previous } => write!(
                f,
                "pin left #{} : right #{} must come after pin left #{} : right #{} on both sides",
                pin.source + 1,
                pin.target + 1,
                previous.source + 1,
                previous.target + 1
            ),
            PinError::PhasesOff => write!(f, "no diff phase is on"),
        }
    }
}

/// Pins must be strictly increasing on both sides and inside both files.
pub fn validate_pins(
    pins: &[Pin],
    source_lines: usize,
    target_lines: usize,
) -> Result<(), PinError> {
    let mut previous: Option<Pin> = None;
    for &pin in pins {
        if pin.source >= source_lines || pin.target >= target_lines {
            return Err(PinError::OutOfRange {
                pin,
                source_lines,
                target_lines,
            });
        }
        if let Some(previous) = previous
            && (pin.source <= previous.source || pin.target <= previous.target)
        {
            return Err(PinError::NotIncreasing { pin, previous });
        }
        previous = Some(pin);
    }
    Ok(())
}

/// `source`/`target` may be sub-slices; their spans still index the whole `*_text`.
pub struct DiffInput<'a, T> {
    pub source: &'a [T],
    pub target: &'a [T],
    pub source_text: &'a str,
    pub target_text: &'a str,
    pub ignore: &'a IgnoreMask,
}

/// Token-level edit path of `source` -> `target` through the enabled phases. A unit-step path
/// from (0, 0) to (source.len(), target.len()). None when cancelled.
pub fn myers_diff_path<T, F>(
    algorithm: MyersDiffAlgorithm,
    input: DiffInput<T>,
    cmp: F,
    phases: DiffPhases,
    pins: &[Pin],
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    myers_diff_path_traced(algorithm, input, cmp, phases, pins, cancel_flag, None)
}

pub fn myers_diff_path_traced<T, F>(
    algorithm: MyersDiffAlgorithm,
    input: DiffInput<T>,
    cmp: F,
    phases: DiffPhases,
    pins: &[Pin],
    cancel_flag: Arc<AtomicBool>,
    trace: Option<&mut PhaseTrace>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    let Some(trace) = trace else {
        return pins_path(algorithm, input, cmp, phases, pins, cancel_flag, None);
    };
    let (source, target) = (input.source, input.target);
    let cell = RefCell::new(std::mem::take(trace));
    let path = pins_path(
        algorithm,
        input,
        cmp,
        phases,
        pins,
        cancel_flag,
        Some(&cell),
    );
    *trace = cell.into_inner();
    trace.fill_lines(source, target);
    path
}

fn pins_path<T, F>(
    algorithm: MyersDiffAlgorithm,
    input: DiffInput<T>,
    cmp: F,
    phases: DiffPhases,
    pins: &[Pin],
    cancel_flag: Arc<AtomicBool>,
    trace: Option<&RefCell<PhaseTrace>>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    let DiffInput {
        source,
        target,
        source_text,
        target_text,
        ignore,
    } = input;
    assert!(
        phases.is_valid(),
        "invalid diff phases {phases:?}: Character needs Token"
    );
    let cmp = ignore.tokens_equal(&cmp);
    if phases.all_off() {
        return Some(line_pairs_path(source, target, &cmp));
    }
    if pins.is_empty() {
        return phases_path(algorithm, input, &cmp, phases, false, cancel_flag, trace);
    }
    let (source_lines, target_lines) = (split_lines(source), split_lines(target));
    if let Err(err) = validate_pins(pins, source_lines.len(), target_lines.len()) {
        panic!("invalid pins: {err}");
    }

    // Each pinned line pair is a stretch of its own, so it can only pair with itself.
    let ends = pins
        .iter()
        .flat_map(|pin| {
            let (s, t) = (&source_lines[pin.source], &target_lines[pin.target]);
            [(s.start, t.start), (s.end, t.end)]
        })
        .chain([(source.len(), target.len())]);
    let mut path = Vec::with_capacity(source.len() + target.len() + 1);
    path.push((0, 0));
    let mut from = (0, 0);
    for (i, to) in ends.enumerate() {
        let (s, t) = (from.0..to.0, from.1..to.1);
        let local = run_local(
            trace,
            |i| from.0 + i,
            |j| from.1 + j,
            || {
                let input = DiffInput {
                    source: &source[s.clone()],
                    target: &target[t.clone()],
                    source_text,
                    target_text,
                    ignore: &slice_mask(ignore, s, t),
                };
                phases_path(
                    algorithm,
                    input,
                    &cmp,
                    phases,
                    i % 2 == 1,
                    cancel_flag.clone(),
                    trace,
                )
            },
        )?;
        path.extend(
            local[1..]
                .iter()
                .map(|&(x, y)| (from.0 as i32 + x, from.1 as i32 + y)),
        );
        from = to;
    }
    Some(path)
}

pub(crate) fn slice_mask(
    ignore: &IgnoreMask,
    source: Range<usize>,
    target: Range<usize>,
) -> IgnoreMask {
    if ignore.is_empty() {
        return IgnoreMask {
            line_endings: ignore.line_endings,
            ..Default::default()
        };
    }
    IgnoreMask {
        source: ignore.source[source].to_vec(),
        target: ignore.target[target].to_vec(),
        line_endings: ignore.line_endings,
        ..Default::default()
    }
}

/// The enabled phases over one stretch. `pinned`: the stretch is one pinned line pair.
pub(crate) fn phases_path<T, F>(
    algorithm: MyersDiffAlgorithm,
    input: DiffInput<T>,
    cmp: &F,
    phases: DiffPhases,
    pinned: bool,
    cancel_flag: Arc<AtomicBool>,
    trace: Option<&RefCell<PhaseTrace>>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    if phases.scope && !pinned {
        return scope_path(algorithm, input, cmp, phases, cancel_flag, trace);
    }
    let DiffInput {
        source,
        target,
        source_text,
        target_text,
        ignore,
    } = input;
    if !phases.line && !phases.token {
        return Some(
            key_aligned_path(source, target, cmp, ignore)
                .unwrap_or_else(|| line_pairs_path(source, target, cmp)),
        );
    }
    let hunks = if phases.line {
        let start = trace.map(|_| Instant::now());
        let key = |side: Side, t: &T| {
            let t = t.as_ref();
            let text = match side {
                Side::Source => source_text,
                Side::Target => target_text,
            };
            (t.kind, &text.as_bytes()[t.span.clone()])
        };
        let hunks = line_diff(algorithm, source, target, key, ignore, cancel_flag.clone())?;
        add_time(trace, start, |times| &mut times.line);
        if let Some(trace) = trace {
            let spans = hunks
                .iter()
                .map(|h| span(h.source.clone(), h.target.clone()));
            trace.borrow_mut().line_hunks.extend(spans);
        }
        hunks
    } else {
        vec![LineHunk {
            source: 0..source.len(),
            target: 0..target.len(),
        }]
    };
    if phases.token {
        let start = trace.map(|_| Instant::now());
        let path = token_diff(algorithm, source, target, &hunks, cmp, ignore, cancel_flag)?;
        add_time(trace, start, |times| &mut times.token);
        if let Some(trace) = trace {
            let traced = hunks
                .iter()
                .filter(|h| !h.source.is_empty() || !h.target.is_empty())
                .map(|h| token_hunk(&path, h.source.clone(), h.target.clone()));
            trace.borrow_mut().token_hunks.extend(traced);
        }
        Some(path)
    } else {
        hunks_to_path(source, target, &hunks, cmp, ignore, &cancel_flag, |hunk| {
            Some(line_pairs_path(
                &source[hunk.source.clone()],
                &target[hunk.target.clone()],
                cmp,
            ))
        })
    }
}

/// When the tokens that aren't ignored are equal in order: those paired, the ignored ones changed.
fn key_aligned_path<T, F>(
    source: &[T],
    target: &[T],
    cmp: &F,
    ignore: &IgnoreMask,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool,
{
    assert_mask_fits(ignore, source, target);
    let ignored = |mask: &[bool], i: usize| mask.get(i).copied().unwrap_or(false);
    let mut path = Vec::with_capacity(source.len() + target.len() + 1);
    path.push((0, 0));
    let (mut x, mut y) = (0, 0);
    loop {
        while x < source.len() && ignored(&ignore.source, x) {
            x += 1;
            path.push((x as i32, y as i32));
        }
        while y < target.len() && ignored(&ignore.target, y) {
            y += 1;
            path.push((x as i32, y as i32));
        }
        match (source.get(x), target.get(y)) {
            (None, None) => return Some(path),
            (Some(a), Some(b)) if cmp(a, b) => {
                (x, y) = (x + 1, y + 1);
                path.push((x as i32, y as i32));
            }
            _ => return None,
        }
    }
}

/// Line k of `source` beside line k of `target`, each pair changed whole; the lines one side has
/// beyond the other are deleted or inserted. A pair's equal line breaks stay Equal: the rows end
/// a line at a deleted line break, which would split the pair.
pub(crate) fn line_pairs_path<T, F>(source: &[T], target: &[T], cmp: &F) -> MyersPath
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool,
{
    let (source_lines, target_lines) = (split_lines(source), split_lines(target));
    let mut path = Vec::with_capacity(source.len() + target.len() + 1);
    path.push((0, 0));
    let (mut x, mut y) = (0, 0);
    let change_to = |path: &mut MyersPath, x: &mut usize, y: &mut usize, to: (usize, usize)| {
        let deletes = (*x + 1..=to.0).map(|i| (i as i32, *y as i32));
        path.extend(deletes);
        let inserts = (*y + 1..=to.1).map(|j| (to.0 as i32, j as i32));
        path.extend(inserts);
        (*x, *y) = to;
    };
    for (s, t) in source_lines.iter().zip(&target_lines) {
        let (a, b) = (&source[s.end - 1], &target[t.end - 1]);
        if a.as_ref().kind == TokenKind::Newline && cmp(a, b) {
            change_to(&mut path, &mut x, &mut y, (s.end - 1, t.end - 1));
            (x, y) = (s.end, t.end);
            path.push((x as i32, y as i32));
        } else {
            change_to(&mut path, &mut x, &mut y, (s.end, t.end));
        }
    }
    change_to(&mut path, &mut x, &mut y, (source.len(), target.len()));
    path
}

/// A run of non-equal lines, as token ranges. Either range may be empty (pure insert/delete).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHunk {
    pub source: Range<usize>,
    pub target: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Source,
    Target,
}

const INTERN_CANCEL_STRIDE: usize = 1024;
const NO_ID: u32 = u32::MAX;

#[derive(Default)]
pub(crate) struct FxHasher(u64);

impl FxHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().unwrap()));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut word = [0; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    // The multiply leaves the low bits weakly mixed; the identity-hashed heads bucket on them.
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
}

#[derive(Default)]
struct IdentityHasher(u64);

impl Hasher for IdentityHasher {
    fn write(&mut self, _: &[u8]) {
        unreachable!("IdentityHasher only hashes u64 keys");
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// One id per line of each side; two lines get the same id exactly when their tokens that aren't
/// ignored are pairwise equal in `key` (kind and bytes).
pub fn intern_lines<'k, T, K>(
    source: &[T],
    target: &[T],
    source_lines: &[Range<usize>],
    target_lines: &[Range<usize>],
    ignore: &IgnoreMask,
    key: K,
    cancel_flag: &AtomicBool,
) -> Option<(Vec<u32>, Vec<u32>)>
where
    K: Fn(Side, &T) -> (TokenKind, &'k [u8]),
{
    intern_lines_with::<_, _, BuildHasherDefault<FxHasher>>(
        source,
        target,
        source_lines,
        target_lines,
        ignore,
        key,
        cancel_flag,
    )
}

fn intern_lines_with<'k, T, K, S>(
    source: &[T],
    target: &[T],
    source_lines: &[Range<usize>],
    target_lines: &[Range<usize>],
    ignore: &IgnoreMask,
    key: K,
    cancel_flag: &AtomicBool,
) -> Option<(Vec<u32>, Vec<u32>)>
where
    K: Fn(Side, &T) -> (TokenKind, &'k [u8]),
    S: BuildHasher + Default,
{
    let hasher = S::default();
    let ignored = |mask: &[bool], i: usize| mask.get(i).copied().unwrap_or(false);
    let line_key = |side: Side, line: &Range<usize>| {
        let (tokens, mask) = match side {
            Side::Source => (source, &ignore.source),
            Side::Target => (target, &ignore.target),
        };
        let key = &key;
        line.clone()
            .filter(move |&i| !ignored(mask, i))
            .map(move |i| ignore.line_key(key(side, &tokens[i])))
    };

    let mut heads: HashMap<u64, u32, BuildHasherDefault<IdentityHasher>> = HashMap::default();
    let mut next: Vec<u32> = Vec::new();
    let mut reps: Vec<(Side, Range<usize>)> = Vec::new();
    let mut seen = 0usize;
    let mut intern_side = |side: Side, lines: &[Range<usize>]| -> Option<Vec<u32>> {
        let mut ids = Vec::with_capacity(lines.len());
        for line in lines {
            seen += 1;
            if seen.is_multiple_of(INTERN_CANCEL_STRIDE) && cancel_flag.load(Ordering::Relaxed) {
                return None;
            }
            let mut h = hasher.build_hasher();
            for (kind, bytes) in line_key(side, line) {
                std::mem::discriminant(&kind).hash(&mut h);
                bytes.hash(&mut h);
            }
            let hash = h.finish();
            let mut id = heads.get(&hash).copied().unwrap_or(NO_ID);
            let found = loop {
                if id == NO_ID {
                    break None;
                }
                let (rep_side, rep) = &reps[id as usize];
                if line_key(*rep_side, rep).eq(line_key(side, line)) {
                    break Some(id);
                }
                id = next[id as usize];
            };
            let id = found.unwrap_or_else(|| {
                let new = reps.len() as u32;
                next.push(heads.insert(hash, new).unwrap_or(NO_ID));
                reps.push((side, line.clone()));
                new
            });
            ids.push(id);
        }
        Some(ids)
    };
    let source_ids = intern_side(Side::Source, source_lines)?;
    let target_ids = intern_side(Side::Target, target_lines)?;
    Some((source_ids, target_ids))
}

/// Line phase: Myers over interned lines, where two lines are equal when their tokens are
/// pairwise equal in `key`. Returns the hunks in order; tokens outside them pair up one to one.
pub fn line_diff<'k, T, K>(
    algorithm: MyersDiffAlgorithm,
    source: &[T],
    target: &[T],
    key: K,
    ignore: &IgnoreMask,
    cancel_flag: Arc<AtomicBool>,
) -> Option<Vec<LineHunk>>
where
    T: RawTokenTrait,
    K: Fn(Side, &T) -> (TokenKind, &'k [u8]),
{
    if cancel_flag.load(Ordering::Relaxed) {
        return None;
    }
    assert_mask_fits(ignore, source, target);
    if source.len() == target.len()
        && ignore.source == ignore.target
        && source
            .iter()
            .zip(target)
            .all(|(a, b)| key(Side::Source, a) == key(Side::Target, b))
    {
        return Some(Vec::new());
    }

    let (source_lines, target_lines) = (split_lines(source), split_lines(target));
    let (source_ids, target_ids) = intern_lines(
        source,
        target,
        &source_lines,
        &target_lines,
        ignore,
        &key,
        &cancel_flag,
    )?;
    let path = raw_diff_path(
        algorithm,
        &source_ids,
        &target_ids,
        |a: &u32, b: &u32| a == b,
        cancel_flag.clone(),
    )?;
    // The inner algorithms don't check the flag on every path (Trace's backtrack skips it for a
    // one-row trace, Linear's midpoint search gives up silently), so check it here.
    if cancel_flag.load(Ordering::Relaxed) {
        return None;
    }

    let token_start = |lines: &[Range<usize>], line: usize, num_tokens: usize| {
        lines.get(line).map_or(num_tokens, |l| l.start)
    };
    let mut hunks = Vec::new();
    let (mut x, mut y) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    let mut steps = path_steps(&path);
    join_runs_to_opposite_edits(&mut steps, &source_ids, &target_ids);
    for step in steps.into_iter().chain([Step::Equal]) {
        if step != Step::Equal {
            open.get_or_insert((x, y));
        } else if let Some((x0, y0)) = open.take() {
            hunks.push(LineHunk {
                source: token_start(&source_lines, x0, source.len())
                    ..token_start(&source_lines, x, source.len()),
                target: token_start(&target_lines, y0, target.len())
                    ..token_start(&target_lines, y, target.len()),
            });
        }
        match step {
            Step::Equal => (x, y) = (x + 1, y + 1),
            Step::Delete => x += 1,
            Step::Insert => y += 1,
        }
    }
    Some(hunks)
}

/// Slides pure line insert or delete runs across identical lines onto an adjacent opposite edit.
fn join_runs_to_opposite_edits(steps: &mut [Step], source_ids: &[u32], target_ids: &[u32]) {
    let (mut x, mut y) = (0, 0);
    let mut i = 0;
    while i < steps.len() {
        if steps[i] == Step::Equal {
            (x, y) = (x + 1, y + 1);
            i += 1;
            continue;
        }
        let end = i + steps[i..].iter().take_while(|s| **s != Step::Equal).count();
        let deletes = steps[i..end].iter().filter(|s| **s == Step::Delete).count();
        let (n, inserts) = (end - i, end - i - deletes);
        if deletes != 0 && inserts != 0 {
            (x, y) = (x + deletes, y + inserts);
            i = end;
            continue;
        }
        let edit = steps[i];
        let (ids, at, opposite) = match edit {
            Step::Insert => (target_ids, y, Step::Delete),
            _ => (source_ids, x, Step::Insert),
        };
        let forward = (0..)
            .take_while(|&j| {
                steps.get(end + j) == Some(&Step::Equal) && ids[at + j] == ids[at + n + j]
            })
            .count();
        let backward = (1..=i)
            .take_while(|&j| steps[i - j] == Step::Equal && ids[at - j] == ids[at + n - j])
            .count();
        let in_block = |s: &&Step| **s != Step::Equal;
        let opposite_after = steps[end + forward..]
            .iter()
            .take_while(in_block)
            .any(|s| *s == opposite);
        let opposite_before = steps[..i - backward]
            .iter()
            .rev()
            .take_while(in_block)
            .any(|s| *s == opposite);
        if opposite_after {
            steps[i..i + forward].fill(Step::Equal);
            steps[i + forward..end + forward].fill(edit);
            (x, y) = (x + forward, y + forward);
            i += forward;
            continue;
        }
        if opposite_before {
            steps[i - backward..end - backward].fill(edit);
            steps[end - backward..end].fill(Step::Equal);
        }
        (x, y) = (x + deletes, y + inserts);
        i = end;
    }
}

/// Token phase: Myers over each hunk's tokens, Equal for every token outside the hunks.
/// Returns a unit-step path over the whole files.
pub fn token_diff<T, F>(
    algorithm: MyersDiffAlgorithm,
    source: &[T],
    target: &[T],
    hunks: &[LineHunk],
    cmp: F,
    ignore: &IgnoreMask,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    let cmp = ignore.tokens_equal(&cmp);
    let locals: Vec<Option<MyersPath>> = hunks
        .par_iter()
        .map(|hunk| {
            if cancel_flag.load(Ordering::Relaxed) {
                return None;
            }
            let (s, t) = (&source[hunk.source.clone()], &target[hunk.target.clone()]);
            if s.is_empty() || t.is_empty() {
                return Some(replace_path(s.len(), t.len()));
            }
            match surplus_ignored_lines(hunk, s, t, ignore) {
                Some(aside) => token_path_around(algorithm, s, t, aside, &cmp, cancel_flag.clone()),
                None => token_path(algorithm, s, t, &cmp, cancel_flag.clone()),
            }
        })
        .collect();
    let mut locals = locals.into_iter();
    hunks_to_path(source, target, hunks, &cmp, ignore, &cancel_flag, |_| {
        locals.next().expect("one local path per hunk")
    })
}

fn token_path<T, F>(
    algorithm: MyersDiffAlgorithm,
    s: &[T],
    t: &[T],
    cmp: &F,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    let local = raw_diff_path(algorithm, s, t, cmp, cancel_flag.clone())?;
    if cancel_flag.load(Ordering::Relaxed) {
        return None;
    }
    let is_line_end = |t: &T| t.as_ref().kind == TokenKind::Newline;
    Some(align_runs_to_line_ends(&local, s, t, cmp, is_line_end))
}

/// A hunk side's fully ignored lines, when only that side has any and its other lines alone match
/// the other side's in number: token Myers would pair their line breaks with changed lines.
fn surplus_ignored_lines<T: RawTokenTrait>(
    hunk: &LineHunk,
    s: &[T],
    t: &[T],
    ignore: &IgnoreMask,
) -> Option<(Side, Vec<Range<usize>>)> {
    if ignore.is_empty() {
        return None;
    }
    let ignored_lines = |tokens: &[T], mask: &[bool]| {
        let lines = split_lines(tokens);
        let total = lines.len();
        let ignored: Vec<Range<usize>> = lines
            .into_iter()
            .filter(|line| mask[line.clone()].iter().all(|&flag| flag))
            .collect();
        let keyed = total - ignored.len();
        (ignored, keyed, total)
    };
    let (source_lines, source_keyed, source_total) =
        ignored_lines(s, &ignore.source[hunk.source.clone()]);
    let (target_lines, target_keyed, target_total) =
        ignored_lines(t, &ignore.target[hunk.target.clone()]);
    match (source_lines.is_empty(), target_lines.is_empty()) {
        (false, true) if source_keyed >= target_total => Some((Side::Source, source_lines)),
        (true, false) if target_keyed >= source_total => Some((Side::Target, target_lines)),
        _ => None,
    }
}

/// The token path without the `aside` lines, which are then deleted or inserted whole where the
/// path reaches them.
fn token_path_around<T, F>(
    algorithm: MyersDiffAlgorithm,
    s: &[T],
    t: &[T],
    (side, aside): (Side, Vec<Range<usize>>),
    cmp: &F,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool + Sync,
{
    let without_aside = |tokens: &[T]| -> Vec<T> {
        let mut kept = Vec::with_capacity(tokens.len());
        let mut from = 0;
        for line in &aside {
            kept.extend_from_slice(&tokens[from..line.start]);
            from = line.end;
        }
        kept.extend_from_slice(&tokens[from..]);
        kept
    };
    let local = match side {
        Side::Source => token_path(algorithm, &without_aside(s), t, cmp, cancel_flag)?,
        Side::Target => token_path(algorithm, s, &without_aside(t), cmp, cancel_flag)?,
    };

    let mut path = Vec::with_capacity(s.len() + t.len() + 1);
    path.push((0, 0));
    let (mut x, mut y) = (0, 0);
    let mut aside = aside.iter().peekable();
    let mut push_aside = |path: &mut MyersPath, (mut x, mut y): (usize, usize)| {
        let at = |x, y| if side == Side::Source { x } else { y };
        while let Some(line) = aside.next_if(|line| line.start == at(x, y)) {
            let edits = line.start + 1..=line.end;
            match side {
                Side::Source => {
                    path.extend(edits.map(|i| (i as i32, y as i32)));
                    x = line.end;
                }
                Side::Target => {
                    path.extend(edits.map(|j| (x as i32, j as i32)));
                    y = line.end;
                }
            }
        }
        (x, y)
    };
    for step in path_steps(&local) {
        (x, y) = push_aside(&mut path, (x, y));
        match step {
            Step::Equal => (x, y) = (x + 1, y + 1),
            Step::Delete => x += 1,
            Step::Insert => y += 1,
        }
        path.push((x as i32, y as i32));
    }
    (x, y) = push_aside(&mut path, (x, y));
    assert_eq!((x, y), (s.len(), t.len()), "the path covers the hunk");
    Some(path)
}

/// Concatenates each hunk's local path, offset to the hunk, with the equal lines between hunks.
pub(crate) fn hunks_to_path<T, F, H>(
    source: &[T],
    target: &[T],
    hunks: &[LineHunk],
    cmp: &F,
    ignore: &IgnoreMask,
    cancel_flag: &AtomicBool,
    mut hunk_path: H,
) -> Option<MyersPath>
where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool,
    H: FnMut(&LineHunk) -> Option<MyersPath>,
{
    if cancel_flag.load(Ordering::Relaxed) {
        return None;
    }
    assert_mask_fits(ignore, source, target);
    let mut path = Vec::with_capacity(source.len() + target.len() + 1);
    path.push((0, 0));
    let (mut x, mut y) = (0, 0);

    for hunk in hunks {
        if cancel_flag.load(Ordering::Relaxed) {
            return None;
        }
        let to = (hunk.source.start, hunk.target.start);
        push_equal_lines(&mut path, source, target, (x, y), to, cmp, ignore);
        (x, y) = to;

        let local = hunk_path(hunk)?;
        path.extend(
            local[1..]
                .iter()
                .map(|&(lx, ly)| (x as i32 + lx, y as i32 + ly)),
        );
        (x, y) = (hunk.source.end, hunk.target.end);
    }
    let to = (source.len(), target.len());
    push_equal_lines(&mut path, source, target, (x, y), to, cmp, ignore);
    Some(path)
}

/// Every source token deleted, then every target token inserted.
fn replace_path(source_len: usize, target_len: usize) -> MyersPath {
    let deletes = (0..=source_len).map(|i| (i as i32, 0));
    let inserts = (1..=target_len).map(|j| (source_len as i32, j as i32));
    deletes.chain(inserts).collect()
}

fn assert_mask_fits<T>(ignore: &IgnoreMask, source: &[T], target: &[T]) {
    if !ignore.is_empty() {
        assert_eq!(
            ignore.source.len(),
            source.len(),
            "one flag per source token"
        );
        assert_eq!(
            ignore.target.len(),
            target.len(),
            "one flag per target token"
        );
    }
}

/// The tokens of equal lines between hunks, from `from` to `to`. With nothing ignored they pair
/// one to one. Otherwise equal lines can differ in ignored tokens, so each line pair is aligned
/// on its key tokens instead, and only ignored tokens become edits.
fn push_equal_lines<T, F>(
    path: &mut MyersPath,
    source: &[T],
    target: &[T],
    from: (usize, usize),
    to: (usize, usize),
    cmp: &F,
    ignore: &IgnoreMask,
) where
    T: RawTokenTrait,
    F: Fn(&T, &T) -> bool,
{
    if ignore.is_empty() {
        push_equal_run(path, from, to);
        return;
    }
    let source_lines = split_lines(&source[from.0..to.0]);
    let target_lines = split_lines(&target[from.1..to.1]);
    assert_eq!(
        source_lines.len(),
        target_lines.len(),
        "equal lines pair one to one"
    );
    for (s, t) in source_lines.into_iter().zip(target_lines) {
        let (mut x, mut y) = (from.0 + s.start, from.1 + t.start);
        let (x_end, y_end) = (from.0 + s.end, from.1 + t.end);
        loop {
            let key_x = (x..x_end).find(|&i| !ignore.source[i]).unwrap_or(x_end);
            let key_y = (y..y_end).find(|&i| !ignore.target[i]).unwrap_or(y_end);
            push_ignored_gap(path, source, target, (x, y), (key_x, key_y), cmp);
            if key_x == x_end || key_y == y_end {
                assert!(
                    key_x == x_end && key_y == y_end,
                    "equal lines must have the same key"
                );
                break;
            }
            assert!(
                cmp(&source[key_x], &target[key_y]),
                "equal lines must have the same key"
            );
            path.push(((key_x + 1) as i32, (key_y + 1) as i32));
            (x, y) = (key_x + 1, key_y + 1);
        }
    }
}

/// Ignored tokens between two key tokens: an equal prefix, deletes, inserts, an equal suffix.
/// Every edit here is hidden in the rows, so a minimal diff buys nothing; deletes come first
/// like everywhere else. The suffix pairs a line's break when both sides end with the same one.
fn push_ignored_gap<T, F>(
    path: &mut MyersPath,
    source: &[T],
    target: &[T],
    from: (usize, usize),
    to: (usize, usize),
    cmp: &F,
) where
    F: Fn(&T, &T) -> bool,
{
    let (s, t) = (&source[from.0..to.0], &target[from.1..to.1]);
    let prefix = s.iter().zip(t).take_while(|(a, b)| cmp(a, b)).count();
    let suffix = s[prefix..]
        .iter()
        .rev()
        .zip(t[prefix..].iter().rev())
        .take_while(|(a, b)| cmp(a, b))
        .count();
    let (x, y) = (from.0 + prefix, from.1 + prefix);
    let (x_end, y_end) = (to.0 - suffix, to.1 - suffix);
    push_equal_run(path, from, (x, y));
    path.extend((x + 1..=x_end).map(|i| (i as i32, y as i32)));
    path.extend((y + 1..=y_end).map(|j| (x_end as i32, j as i32)));
    push_equal_run(path, (x_end, y_end), to);
}

/// Unit diagonal steps from `from` to `to`: the tokens of equal lines between hunks.
fn push_equal_run(path: &mut MyersPath, from: (usize, usize), to: (usize, usize)) {
    assert_eq!(
        to.0 - from.0,
        to.1 - from.1,
        "equal lines must have the same number of tokens on both sides"
    );
    path.extend((1..=to.0 - from.0).map(|i| ((from.0 + i) as i32, (from.1 + i) as i32)));
}

/// Each line's token range, including its line break token. A last line without a line break
/// is included; an empty file has no lines.
pub(crate) fn split_lines<T: RawTokenTrait>(tokens: &[T]) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, token) in tokens.iter().enumerate() {
        if token.as_ref().kind == TokenKind::Newline {
            lines.push(start..i + 1);
            start = i + 1;
        }
    }
    if start < tokens.len() {
        lines.push(start..tokens.len());
    }
    lines
}

pub(crate) fn raw_diff_path<T, F>(
    algorithm: MyersDiffAlgorithm,
    source: &[T],
    target: &[T],
    cmp: F,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    T: Sync,
    F: Fn(&T, &T) -> bool + Sync,
{
    match algorithm {
        MyersDiffAlgorithm::Trace => {
            let trace = myers_diff_trace(source, target, &cmp);
            myers_backtrack(trace, source.len() as i32, target.len() as i32, cancel_flag)
        }
        MyersDiffAlgorithm::Linear => myers_diff_linear(source, target, &cmp, cancel_flag),
        MyersDiffAlgorithm::LinearMT => myers_diff_linear_mt(source, target, &cmp, cancel_flag),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Equal,
    Delete,
    Insert,
}

/// Unit steps of a path, with the same window semantics as DiffIR::generate_ir: edits first,
/// then the snake.
pub(crate) fn path_steps(path: &[(i32, i32)]) -> Vec<Step> {
    let mut steps = Vec::with_capacity(path.len());
    for w in path.windows(2) {
        let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
        let edit = if dx > dy { Step::Delete } else { Step::Insert };
        steps.extend(std::iter::repeat_n(edit, (dx - dy).unsigned_abs() as usize));
        steps.extend(std::iter::repeat_n(Step::Equal, dx.min(dy) as usize));
    }
    steps
}

/// How far a run may slide; bounds the cost on long runs of identical tokens.
const MAX_SLIDE: usize = 256;

/// Moves each pure insert or delete run to the equivalent position (same cost) where its last
/// token ends a line. Token-level Myers often places a whole-line edit across a line break
/// (`a [+\n +x] \n` instead of `a \n [+x +\n]`), which pairs the wrong lines in the rows.
/// Runs with no such position stay put. Returns a unit-step path.
pub fn align_runs_to_line_ends<T, F, L>(
    path: &[(i32, i32)],
    source: &[T],
    target: &[T],
    cmp: F,
    is_line_end: L,
) -> MyersPath
where
    F: Fn(&T, &T) -> bool,
    L: Fn(&T) -> bool,
{
    let Some(&start) = path.first() else {
        return Vec::new();
    };

    let mut steps = path_steps(path);
    // Interleaved edits (`+a -b +c`) leave no run next to the following equals, so put each
    // block's deletes first. Same cost and the same equal pairs.
    for block in steps.split_mut(|s| *s == Step::Equal) {
        let deletes = block.iter().filter(|s| **s == Step::Delete).count();
        block[..deletes].fill(Step::Delete);
        block[deletes..].fill(Step::Insert);
    }

    let (mut x, mut y) = (start.0 as usize, start.1 as usize);
    let mut i = 0;
    while i < steps.len() {
        let edit = steps[i];
        if edit == Step::Equal {
            (x, y) = (x + 1, y + 1);
            i += 1;
            continue;
        }
        let end = i + steps[i..].iter().take_while(|s| **s == edit).count();
        let n = end - i;

        // Sliding the run's edits from `split` on forward by one pairs the token at the run's
        // other-side cursor with the token at `split` for either run kind.
        let forward_from = |split: usize| {
            (0..MAX_SLIDE)
                .take_while(|&j| {
                    steps.get(end + j) == Some(&Step::Equal)
                        && match edit {
                            Step::Insert => cmp(&source[x + j], &target[y + split + j]),
                            _ => cmp(&source[x + split + j], &target[y + j]),
                        }
                })
                .count()
        };
        let backward = (1..=MAX_SLIDE.min(i))
            .take_while(|&j| {
                steps[i - j] == Step::Equal
                    && match edit {
                        Step::Insert => cmp(&source[x - j], &target[y + n - j]),
                        _ => cmp(&source[x + n - j], &target[y - j]),
                    }
            })
            .count();
        let ends_line = |d: isize| {
            let last = ((if edit == Step::Insert { y } else { x }) + n) as isize + d - 1;
            let tokens = if edit == Step::Insert { target } else { source };
            is_line_end(&tokens[last as usize])
        };
        let mut split = 0;
        let mut shift = (-(backward as isize)..=forward_from(0) as isize)
            .rev()
            .find(|&d| ends_line(d));
        if shift.is_none() {
            // The run can't move as a whole, but its tail may: in `-2 +20 +; +\n +new +( +) =; =\n`
            // keeping `+20` in place and sliding the rest gives `-2 +20 =; =\n +new +( +) +; +\n`.
            (split, shift) = (1..n.min(MAX_SLIDE))
                .find_map(|k| {
                    let d = (1..=forward_from(k) as isize)
                        .rev()
                        .find(|&d| ends_line(d))?;
                    Some((k, Some(d)))
                })
                .unwrap_or((0, None));
        }
        let shift = shift.unwrap_or(0);

        // The shifted region holds the same steps, so the cursors past it are unchanged.
        if shift > 0 {
            let d = shift as usize;
            steps[i + split..i + split + d].fill(Step::Equal);
            steps[i + split + d..end + d].fill(edit);
        } else if shift < 0 {
            let d = (-shift) as usize;
            steps[i - d..end - d].fill(edit);
            steps[end - d..end].fill(Step::Equal);
        }
        let equals = shift.max(0) as usize;
        match edit {
            Step::Insert => (x, y) = (x + equals, y + n + equals),
            _ => (x, y) = (x + n + equals, y + equals),
        }
        i = end + equals;
    }

    let mut out = Vec::with_capacity(steps.len() + 1);
    let (mut x, mut y) = start;
    out.push((x, y));
    for step in steps {
        match step {
            Step::Equal => (x, y) = (x + 1, y + 1),
            Step::Delete => x += 1,
            Step::Insert => y += 1,
        }
        out.push((x, y));
    }
    out
}

pub struct MyersTrace {
    data: Vec<i32>,
    num_rows: usize,
}

impl MyersTrace {
    fn new(edit_capacity: usize) -> Self {
        Self {
            data: Vec::with_capacity(edit_capacity * 64),
            num_rows: 0,
        }
    }

    fn push(&mut self, row: &[i32]) {
        self.data.extend_from_slice(row);
        self.num_rows += 1;
    }

    pub fn len(&self) -> usize {
        self.num_rows
    }

    pub fn is_empty(&self) -> bool {
        self.num_rows == 0
    }

    pub fn shortest_edit(&self) -> usize {
        if self.num_rows == 0 {
            0
        } else {
            self.num_rows - 1
        }
    }
}

impl std::ops::Index<usize> for MyersTrace {
    type Output = [i32];

    fn index(&self, d: usize) -> &Self::Output {
        let start = d * d;
        let end = (d + 1) * (d + 1);
        &self.data[start..end]
    }
}

/*
returns the path of lowest cost (edits) to get from source to target
Uses (N+M)^2 memory
*/
pub fn myers_diff_trace<T, F>(source: &[T], target: &[T], mut cmp: F) -> MyersTrace
where
    F: FnMut(&T, &T) -> bool,
{
    let source_len = source.len() as i32;
    let target_len = target.len() as i32;
    let max = source_len + target_len;

    let mut furthest_x_for_k = vec![0; (2 * max + 2) as usize];
    let mut trace = MyersTrace::new(max as usize + 1);

    let offset = max as usize;
    furthest_x_for_k[offset] = 0;

    for depth in 0..=max {
        for k in (-depth..=depth).step_by(2) {
            let v_index = (k + max) as usize;

            let mut x = if k == -depth
                || (k != depth && furthest_x_for_k[v_index - 1] < furthest_x_for_k[v_index + 1])
            {
                furthest_x_for_k[v_index + 1]
            } else {
                furthest_x_for_k[v_index - 1] + 1
            };

            let mut y = x - k;

            // Move diagonally
            while x < source_len && y < target_len && cmp(&source[x as usize], &target[y as usize])
            {
                x += 1;
                y += 1;
            }

            furthest_x_for_k[v_index] = x;

            if x >= source_len && y >= target_len {
                let start = offset - depth as usize;
                let end = offset + depth as usize;
                trace.push(&furthest_x_for_k[start..=end]);
                return trace;
            }
        }

        let start = offset - depth as usize;
        let end = offset + depth as usize;
        trace.push(&furthest_x_for_k[start..=end]);
    }

    trace
}

pub fn myers_backtrack(
    trace: MyersTrace,
    source_len: i32,
    target_len: i32,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath> {
    let mut path = Vec::with_capacity((source_len + target_len) as usize + 1);
    let mut current_x = source_len;
    let mut current_y = target_len;

    // Start from the final depth and work backwards to D=1
    for (i, depth) in (1..trace.len()).rev().enumerate() {
        if i % 1000 == 0 && cancel_flag.load(Ordering::Relaxed) {
            return None;
        }

        let d_idx = depth as i32;
        let k = current_x - current_y;
        let prev_v_slice = &trace[depth - 1];
        let prev_d_idx = d_idx - 1;

        // Logic check: Did we come from the diagonal above (Down) or the diagonal to the left (Right)?
        let came_from_above = k == -d_idx
            || (k != d_idx
                && prev_v_slice[(k + 1 + prev_d_idx) as usize]
                    > prev_v_slice[(k - 1 + prev_d_idx) as usize]);

        let k_prev = if came_from_above { k + 1 } else { k - 1 };
        let prev_v_idx = (k_prev + prev_d_idx) as usize;

        let x_before_snake = if came_from_above {
            prev_v_slice[prev_v_idx]
        } else {
            prev_v_slice[prev_v_idx] + 1
        };

        // 1. Backtrack the diagonal snake (matches)
        while current_x > x_before_snake {
            path.push((current_x, current_y));
            current_x -= 1;
            current_y -= 1;
        }

        // 2. Backtrack the single edit (Right or Down move)
        path.push((current_x, current_y));

        // 3. Update coordinates to the point *before* the edit
        current_x = prev_v_slice[(k_prev + prev_d_idx) as usize];
        current_y = current_x - k_prev;
    }

    // 4. Final step: handle the potential diagonal snake leading back to (0,0) at D=0
    while current_x > 0 || current_y > 0 {
        path.push((current_x, current_y));
        current_x -= 1;
        current_y -= 1;
    }
    path.push((0, 0));

    path.reverse();
    Some(path)
}

pub fn myers_count_add_deletes(diff_path: &[(i32, i32)]) -> MyersNumAddDelete {
    let mut adds = 0;
    let mut deletes = 0;

    for window in diff_path.windows(2) {
        let dx = window[1].0 - window[0].0;
        let dy = window[1].1 - window[0].1;

        if dx > 0 && dy == 0 {
            deletes += 1; // Horizontal = Source consumed = Deletion
        } else if dy > 0 && dx == 0 {
            adds += 1; // Vertical = Target consumed = Addition
        }
    }
    (adds, deletes)
}

#[derive(Clone, Copy, Debug)]
struct BoxRegion {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
impl BoxRegion {
    #[inline(always)]
    fn width(&self) -> i32 {
        self.right - self.left
    }
    #[inline(always)]
    fn height(&self) -> i32 {
        self.bottom - self.top
    }
    #[inline(always)]
    fn size(&self) -> i32 {
        self.width() + self.height()
    }
    #[inline(always)]
    fn delta(&self) -> i32 {
        self.width() - self.height()
    }
}

struct SearchBuffers {
    vf: Vec<i32>,
    vb: Vec<i32>,
    offset: usize,
}

impl SearchBuffers {
    fn new(max_size: usize) -> Self {
        Self {
            vf: vec![0; 2 * max_size + 2],
            vb: vec![0; 2 * max_size + 2],
            offset: max_size,
        }
    }

    #[inline(always)]
    fn get_f(&self, k: i32) -> i32 {
        self.vf[(k as usize).wrapping_add(self.offset)]
    }
    #[inline(always)]
    fn set_f(&mut self, k: i32, val: i32) {
        self.vf[(k as usize).wrapping_add(self.offset)] = val;
    }

    #[inline(always)]
    fn get_b(&self, c: i32) -> i32 {
        self.vb[(c as usize).wrapping_add(self.offset)]
    }
    #[inline(always)]
    fn set_b(&mut self, c: i32, val: i32) {
        self.vb[(c as usize).wrapping_add(self.offset)] = val;
    }
}

fn find_midpoint<T, F>(
    box_reg: BoxRegion,
    source: &[T],
    target: &[T],
    cmp: &mut F,
    bufs: &mut SearchBuffers,
    cancel_flag: Arc<AtomicBool>,
) -> Option<((i32, i32), (i32, i32))>
where
    F: FnMut(&T, &T) -> bool,
{
    let box_size = box_reg.size();
    if box_size == 0 {
        return None;
    }

    let delta = box_reg.delta();
    bufs.set_f(1, box_reg.left);
    bufs.set_b(1, box_reg.bottom);

    let max_d = (box_size + 1) / 2;

    for d in 0..=max_d {
        if d % 1000 == 0 && cancel_flag.load(Ordering::Relaxed) {
            return None;
        }
        for k in (-d..=d).step_by(2) {
            let c = k - delta;

            let (prev_x, x) = if k == -d || (k != d && bufs.get_f(k - 1) < bufs.get_f(k + 1)) {
                let px = bufs.get_f(k + 1);
                (px, px)
            } else {
                let px = bufs.get_f(k - 1);
                (px, px + 1)
            };

            let mut current_x = x;
            let mut current_y = current_x - box_reg.left - k + box_reg.top;

            let prev_y = if d == 0 || current_x != prev_x {
                current_y
            } else {
                current_y - 1
            };

            while current_x < box_reg.right
                && current_y < box_reg.bottom
                && cmp(&source[current_x as usize], &target[current_y as usize])
            {
                current_x += 1;
                current_y += 1;
            }

            bufs.set_f(k, current_x);

            if (delta & 1) != 0 && c >= -(d - 1) && c < d && current_y >= bufs.get_b(c) {
                return Some(((prev_x, prev_y), (current_x, current_y)));
            }
        }

        for c in (-d..=d).step_by(2) {
            let k = c + delta;

            let (prev_y, y) = if c == -d || (c != d && bufs.get_b(c - 1) > bufs.get_b(c + 1)) {
                let py = bufs.get_b(c + 1);
                (py, py)
            } else {
                let py = bufs.get_b(c - 1);
                (py, py - 1)
            };

            let mut current_y = y;
            let mut current_x = current_y - box_reg.top + k + box_reg.left;

            let prev_x = if d == 0 || current_y != prev_y {
                current_x
            } else {
                current_x + 1
            };

            while current_x > box_reg.left
                && current_y > box_reg.top
                && cmp(
                    &source[(current_x - 1) as usize],
                    &target[(current_y - 1) as usize],
                )
            {
                current_x -= 1;
                current_y -= 1;
            }

            bufs.set_b(c, current_y);

            if (delta & 1) == 0 && k >= -d && k <= d && current_x <= bufs.get_f(k) {
                return Some(((current_x, current_y), (prev_x, prev_y)));
            }
        }
    }

    None
}

fn find_path<T, F>(
    box_reg: BoxRegion,
    source: &[T],
    target: &[T],
    cmp: &mut F,
    bufs: &mut SearchBuffers,
    path: &mut MyersPath,
    cancel_flag: Arc<AtomicBool>,
) where
    F: FnMut(&T, &T) -> bool,
{
    if box_reg.size() == 0 {
        return;
    }

    if let Some((snake_start, snake_end)) =
        find_midpoint(box_reg, source, target, cmp, bufs, cancel_flag.clone())
    {
        find_path(
            BoxRegion {
                right: snake_start.0,
                bottom: snake_start.1,
                ..box_reg
            },
            source,
            target,
            cmp,
            bufs,
            path,
            cancel_flag.clone(),
        );

        if path.last() != Some(&snake_start) {
            path.push(snake_start);
        }
        if path.last() != Some(&snake_end) {
            path.push(snake_end);
        }

        find_path(
            BoxRegion {
                left: snake_end.0,
                top: snake_end.1,
                ..box_reg
            },
            source,
            target,
            cmp,
            bufs,
            path,
            cancel_flag,
        );
    }
}

pub fn myers_diff_linear<T, F>(
    source: &[T],
    target: &[T],
    mut cmp: F,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    F: FnMut(&T, &T) -> bool,
{
    let source_len = source.len() as i32;
    let target_len = target.len() as i32;

    if source_len == 0 && target_len == 0 {
        return Some(vec![(0, 0)]);
    }

    let mut bufs = SearchBuffers::new((source_len + target_len) as usize + 1);
    let mut points = Vec::with_capacity(((source_len + target_len) / 8) as usize);

    points.push((0, 0));
    find_path(
        BoxRegion {
            left: 0,
            top: 0,
            right: source_len,
            bottom: target_len,
        },
        source,
        target,
        &mut cmp,
        &mut bufs,
        &mut points,
        cancel_flag.clone(),
    );

    if points.last() != Some(&(source_len, target_len)) {
        points.push((source_len, target_len));
    }

    let mut path = Vec::with_capacity(points.len() * 2);
    path.push((0, 0));

    for i in 0..points.len() - 1 {
        if i % 1000 == 0 && cancel_flag.load(Ordering::Relaxed) {
            return None;
        }

        let mut x = points[i].0;
        let mut y = points[i].1;
        let next_point = points[i + 1];

        while x < next_point.0 || y < next_point.1 {
            if x < next_point.0 && y < next_point.1 && cmp(&source[x as usize], &target[y as usize])
            {
                x += 1;
                y += 1;
            } else if next_point.0 - x > next_point.1 - y {
                x += 1;
            } else {
                y += 1;
            }
            if path.last() != Some(&(x, y)) {
                path.push((x, y));
            }
        }
    }

    Some(path)
}

fn find_path_mt<T, F>(
    box_reg: BoxRegion,
    source: &[T],
    target: &[T],
    cmp: &F,
    path: &mut MyersPath,
    cancel_flag: Arc<AtomicBool>,
) where
    T: Sync,
    F: Fn(&T, &T) -> bool + Sync,
{
    let size = box_reg.size();
    if size == 0 {
        return;
    }

    // Allocate a scratch buffer local to this thread's scope frame
    let mut bufs = SearchBuffers::new(size as usize + 1);

    if let Some((snake_start, snake_end)) =
        find_midpoint_mt(box_reg, source, target, cmp, &mut bufs, cancel_flag.clone())
    {
        // Threshold optimization: Do not pay scheduling costs for tiny sub-problems
        if size > 2048 {
            let mut left_path = Vec::new();
            let mut right_path = Vec::new();

            // Execute the independent left and right bounding boxes on Rayon's thread pool
            rayon::join(
                || {
                    find_path_mt(
                        BoxRegion {
                            right: snake_start.0,
                            bottom: snake_start.1,
                            ..box_reg
                        },
                        source,
                        target,
                        cmp,
                        &mut left_path,
                        cancel_flag.clone(),
                    )
                },
                || {
                    find_path_mt(
                        BoxRegion {
                            left: snake_end.0,
                            top: snake_end.1,
                            ..box_reg
                        },
                        source,
                        target,
                        cmp,
                        &mut right_path,
                        cancel_flag.clone(),
                    )
                },
            );

            path.extend(left_path);
            if path.last() != Some(&snake_start) {
                path.push(snake_start);
            }
            if path.last() != Some(&snake_end) {
                path.push(snake_end);
            }
            path.extend(right_path);
        } else {
            // Fall back to sequential execution on the current thread for small segments
            find_path_mt(
                BoxRegion {
                    right: snake_start.0,
                    bottom: snake_start.1,
                    ..box_reg
                },
                source,
                target,
                cmp,
                path,
                cancel_flag.clone(),
            );
            if path.last() != Some(&snake_start) {
                path.push(snake_start);
            }
            if path.last() != Some(&snake_end) {
                path.push(snake_end);
            }
            find_path_mt(
                BoxRegion {
                    left: snake_end.0,
                    top: snake_end.1,
                    ..box_reg
                },
                source,
                target,
                cmp,
                path,
                cancel_flag,
            );
        }
    }
}

// Internal logic remains identical to your linear midpoint execution, adapted to immutable closure matching
fn find_midpoint_mt<T, F>(
    box_reg: BoxRegion,
    source: &[T],
    target: &[T],
    cmp: &F,
    bufs: &mut SearchBuffers,
    cancel_flag: Arc<AtomicBool>,
) -> Option<((i32, i32), (i32, i32))>
where
    F: Fn(&T, &T) -> bool,
{
    let box_size = box_reg.size();
    if box_size == 0 {
        return None;
    }

    let delta = box_reg.delta();
    bufs.set_f(1, box_reg.left);
    bufs.set_b(1, box_reg.bottom);

    let max_d = (box_size + 1) / 2;

    for d in 0..=max_d {
        if d % 1000 == 0 && cancel_flag.load(Ordering::Relaxed) {
            return None;
        }
        for k in (-d..=d).step_by(2) {
            let c = k - delta;
            let (prev_x, x) = if k == -d || (k != d && bufs.get_f(k - 1) < bufs.get_f(k + 1)) {
                let px = bufs.get_f(k + 1);
                (px, px)
            } else {
                let px = bufs.get_f(k - 1);
                (px, px + 1)
            };

            let mut current_x = x;
            let mut current_y = current_x - box_reg.left - k + box_reg.top;
            let prev_y = if d == 0 || current_x != prev_x {
                current_y
            } else {
                current_y - 1
            };

            while current_x < box_reg.right
                && current_y < box_reg.bottom
                && cmp(&source[current_x as usize], &target[current_y as usize])
            {
                current_x += 1;
                current_y += 1;
            }
            bufs.set_f(k, current_x);

            if (delta & 1) != 0 && c >= -(d - 1) && c < d && current_y >= bufs.get_b(c) {
                return Some(((prev_x, prev_y), (current_x, current_y)));
            }
        }

        for c in (-d..=d).step_by(2) {
            let k = c + delta;
            let (prev_y, y) = if c == -d || (c != d && bufs.get_b(c - 1) > bufs.get_b(c + 1)) {
                let py = bufs.get_b(c + 1);
                (py, py)
            } else {
                let py = bufs.get_b(c - 1);
                (py, py - 1)
            };

            let mut current_y = y;
            let mut current_x = current_y - box_reg.top + k + box_reg.left;
            let prev_x = if d == 0 || current_y != prev_y {
                current_x
            } else {
                current_x + 1
            };

            while current_x > box_reg.left
                && current_y > box_reg.top
                && cmp(
                    &source[(current_x - 1) as usize],
                    &target[(current_y - 1) as usize],
                )
            {
                current_x -= 1;
                current_y -= 1;
            }
            bufs.set_b(c, current_y);

            if (delta & 1) == 0 && k >= -d && k <= d && current_x <= bufs.get_f(k) {
                return Some(((current_x, current_y), (prev_x, prev_y)));
            }
        }
    }
    None
}

// Requires Fn + Sync instead of FnMut so it can be safely referenced across threads
pub fn myers_diff_linear_mt<T, F>(
    source: &[T],
    target: &[T],
    cmp: F,
    cancel_flag: Arc<AtomicBool>,
) -> Option<MyersPath>
where
    T: Sync,
    F: Fn(&T, &T) -> bool + Sync,
{
    let source_len = source.len() as i32;
    let target_len = target.len() as i32;

    if source_len == 0 && target_len == 0 {
        return Some(vec![(0, 0)]);
    }

    let mut points = Vec::with_capacity(((source_len + target_len) / 8) as usize);
    points.push((0, 0));

    find_path_mt(
        BoxRegion {
            left: 0,
            top: 0,
            right: source_len,
            bottom: target_len,
        },
        source,
        target,
        &cmp,
        &mut points,
        cancel_flag.clone(),
    );

    if points.last() != Some(&(source_len, target_len)) {
        points.push((source_len, target_len));
    }

    let mut path = Vec::with_capacity(points.len() * 2);
    path.push((0, 0));

    for i in 0..points.len() - 1 {
        if i % 1000 == 0 && cancel_flag.load(Ordering::Relaxed) {
            return None;
        }

        let mut x = points[i].0;
        let mut y = points[i].1;
        let next_point = points[i + 1];

        while x < next_point.0 || y < next_point.1 {
            if x < next_point.0 && y < next_point.1 && cmp(&source[x as usize], &target[y as usize])
            {
                x += 1;
                y += 1;
            } else if next_point.0 - x > next_point.1 - y {
                x += 1;
            } else {
                y += 1;
            }
            if path.last() != Some(&(x, y)) {
                path.push((x, y));
            }
        }
    }

    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::{Lexer, RawToken};

    fn text_key<'a>(
        source: &'a str,
        target: &'a str,
    ) -> impl Fn(Side, &RawToken) -> (TokenKind, &'a [u8]) {
        move |side, t| {
            let text = match side {
                Side::Source => source,
                Side::Target => target,
            };
            (t.kind, &text.as_bytes()[t.span.clone()])
        }
    }

    mod interning {
        use super::*;
        use crate::ignore::IgnoreOptions;
        use std::hash::DefaultHasher;

        #[derive(Default)]
        struct ConstHasher;
        impl Hasher for ConstHasher {
            fn finish(&self) -> u64 {
                7
            }
            fn write(&mut self, _: &[u8]) {}
        }

        fn ids_with<S: BuildHasher + Default>(
            source: &str,
            target: &str,
            ignore: &IgnoreOptions,
            cancel: &AtomicBool,
        ) -> Option<(Vec<u32>, Vec<u32>)> {
            let (ts, tt): (Vec<RawToken>, Vec<RawToken>) =
                (Lexer::new(source).parse(), Lexer::new(target).parse());
            let mask = ignore.mask(&ts, source, &tt, target);
            intern_lines_with::<_, _, S>(
                &ts,
                &tt,
                &split_lines(&ts),
                &split_lines(&tt),
                &mask,
                text_key(source, target),
                cancel,
            )
        }

        fn ids(source: &str, target: &str, ignore: &IgnoreOptions) -> (Vec<u32>, Vec<u32>) {
            ids_with::<BuildHasherDefault<DefaultHasher>>(
                source,
                target,
                ignore,
                &AtomicBool::new(false),
            )
            .unwrap()
        }

        #[test]
        fn equal_lines_share_ids_across_sides_and_unequal_lines_do_not() {
            let (s, t) = ids("a\nb\na\n", "b\nc\na\n", &IgnoreOptions::default());
            assert_eq!(s[0], s[2]);
            assert_eq!(s[0], t[2]);
            assert_eq!(s[1], t[0]);
            assert_ne!(s[0], s[1]);
            assert_ne!(t[1], s[0]);
            assert_ne!(t[1], s[1]);
        }

        #[test]
        fn lines_differing_only_in_ignored_tokens_share_an_id() {
            let ignore = IgnoreOptions {
                whitespace: true,
                ..Default::default()
            };
            let (s, t) = ids("let  a = 1;\n", "\tlet a=1;\n", &ignore);
            assert_eq!(s, t);
            let (s, t) = ids("let  a = 1;\n", "\tlet a=1;\n", &IgnoreOptions::default());
            assert_ne!(s, t);
        }

        #[test]
        fn colliding_hashes_keep_unequal_lines_apart() {
            let (s, t) = ids_with::<BuildHasherDefault<ConstHasher>>(
                "a\nb\nc\n",
                "c\nb\nd\n",
                &IgnoreOptions::default(),
                &AtomicBool::new(false),
            )
            .unwrap();
            assert_eq!(s[1], t[1]);
            assert_eq!(s[2], t[0]);
            let mut all = [s[0], s[1], s[2], t[2]].to_vec();
            all.sort();
            all.dedup();
            assert_eq!(all.len(), 4);
        }

        #[test]
        fn cancelling_returns_none() {
            let text = "x\n".repeat(INTERN_CANCEL_STRIDE * 2);
            let cancel = AtomicBool::new(true);
            assert!(
                ids_with::<BuildHasherDefault<DefaultHasher>>(
                    &text,
                    &text,
                    &IgnoreOptions::default(),
                    &cancel
                )
                .is_none()
            );
        }
    }

    fn distance_from_path(path: &[(i32, i32)]) -> usize {
        if path.is_empty() {
            return 0;
        }
        path.windows(2)
            .filter(|w| {
                let (x1, y1) = w[0];
                let (x2, y2) = w[1];
                (x1 == x2 && y1 != y2) || (x1 != x2 && y1 == y2)
            })
            .count()
    }

    #[test]
    fn test_identical_sequences() {
        let a = vec!["a", "b", "c"];
        let b = vec!["a", "b", "c"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let trace = myers_diff_trace(&a, &b, cmp);
        let dist = trace.shortest_edit();
        let path = myers_backtrack(
            trace,
            a.len() as i32,
            b.len() as i32,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("myers backtrack failed");

        assert_eq!(dist, 0);
        assert_eq!(distance_from_path(&path), 0);
        assert_eq!(path.len(), 4); // (0,0) -> (1,1) -> (2,2) -> (3,3)
    }

    #[test]
    fn test_completely_different() {
        let a = vec!["a", "b"];
        let b = vec!["c", "d"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let trace = myers_diff_trace(&a, &b, cmp);
        let dist = trace.shortest_edit();
        assert_eq!(dist, 4); // 2 deletes, 2 inserts
    }

    #[test]
    fn test_empty_sequences() {
        let a: Vec<&str> = vec![];
        let b: Vec<&str> = vec!["a", "b"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let trace = myers_diff_trace(&a, &b, cmp);
        assert_eq!(trace.shortest_edit(), 2);
        let trace = myers_diff_trace(&b, &a, cmp);
        assert_eq!(trace.shortest_edit(), 2);
        let trace = myers_diff_trace(&a, &a, cmp);
        assert_eq!(trace.shortest_edit(), 0);
    }

    #[test]
    fn test_complex_interleaving() {
        let a: Vec<char> = "ABCABBA".chars().collect();
        let b: Vec<char> = "CBABAC".chars().collect();
        let cmp = |t1: &char, t2: &char| t1 == t2;

        let trace = myers_diff_trace(&a, &b, cmp);
        let dist = trace.shortest_edit();
        let path = myers_backtrack(
            trace,
            a.len() as i32,
            b.len() as i32,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("myers backtrack failed");

        assert_eq!(dist, 5);
        assert_eq!(distance_from_path(&path), 5);
    }

    #[test]
    fn test_path_continuity() {
        let a = vec!["A", "B", "C"];
        let b = vec!["A", "X", "C"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let trace = myers_diff_trace(&a, &b, cmp);
        let path = myers_backtrack(
            trace,
            a.len() as i32,
            b.len() as i32,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("myers backtrack failed");

        // Verify every step in the path is valid (Right, Down, or Diagonal)
        for w in path.windows(2) {
            let (x1, y1) = w[0];
            let (x2, y2) = w[1];
            let dx = x2 - x1;
            let dy = y2 - y1;

            // Valid moves: (1,0), (0,1), or (1,1)
            assert!(
                (dx == 1 && dy == 0) || (dx == 0 && dy == 1) || (dx == 1 && dy == 1),
                "Invalid path jump from ({},{}) to ({},{})",
                x1,
                y1,
                x2,
                y2
            );
        }
    }

    // LINEAR
    #[test]
    fn test_linear_identical_sequences() {
        let a = vec!["a", "b", "c"];
        let b = vec!["a", "b", "c"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let path = myers_diff_linear(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");

        assert_eq!(distance_from_path(&path), 0);
        assert_eq!(path.len(), 4); // (0,0) -> (1,1) -> (2,2) -> (3,3)
    }

    #[test]
    fn test_linear_completely_different() {
        let a = vec!["a", "b"];
        let b = vec!["c", "d"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let path = myers_diff_linear(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");
        assert_eq!(distance_from_path(&path), 4); // 2 deletes, 2 inserts
    }

    #[test]
    fn test_linear_empty_sequences() {
        let a: Vec<&str> = vec![];
        let b: Vec<&str> = vec!["a", "b"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        assert_eq!(
            myers_diff_linear(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
                .expect("myers diff failed")
                .len()
                - 1,
            2
        );
        assert_eq!(
            myers_diff_linear(&b, &a, cmp, Arc::new(AtomicBool::new(false)))
                .expect("myers diff failed")
                .len()
                - 1,
            2
        );
        assert_eq!(
            myers_diff_linear(&a, &a, cmp, Arc::new(AtomicBool::new(false)))
                .expect("myers diff failed")
                .len()
                - 1,
            0
        );
    }

    #[test]
    fn test_linear_complex_interleaving() {
        let a: Vec<char> = "ABCABBA".chars().collect();
        let b: Vec<char> = "CBABAC".chars().collect();
        let cmp = |t1: &char, t2: &char| t1 == t2;

        let path = myers_diff_linear(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");

        // assert_eq!(dist, 5);
        assert_eq!(distance_from_path(&path), 5);
    }

    #[test]
    fn test_linear_path_continuity() {
        let a = vec!["A", "B", "C"];
        let b = vec!["A", "X", "C"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let path = myers_diff_linear(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");

        // Verify every step in the path is valid (Right, Down, or Diagonal)
        for w in path.windows(2) {
            let (x1, y1) = w[0];
            let (x2, y2) = w[1];
            let dx = x2 - x1;
            let dy = y2 - y1;

            // Valid moves: (1,0), (0,1), or (1,1)
            assert!(
                (dx == 1 && dy == 0) || (dx == 0 && dy == 1) || (dx == 1 && dy == 1),
                "Invalid path jump from ({},{}) to ({},{})",
                x1,
                y1,
                x2,
                y2
            );
        }
    }

    // LINEAR MT
    #[test]
    fn test_linear_mt_identical_sequences() {
        let a = vec!["a", "b", "c"];
        let b = vec!["a", "b", "c"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let path = myers_diff_linear_mt(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");

        assert_eq!(distance_from_path(&path), 0);
        assert_eq!(path.len(), 4); // (0,0) -> (1,1) -> (2,2) -> (3,3)
    }

    #[test]
    fn test_linear_mt_completely_different() {
        let a = vec!["a", "b"];
        let b = vec!["c", "d"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let path = myers_diff_linear_mt(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");
        assert_eq!(distance_from_path(&path), 4); // 2 deletes, 2 inserts
    }

    #[test]
    fn test_linear_mt_empty_sequences() {
        let a: Vec<&str> = vec![];
        let b: Vec<&str> = vec!["a", "b"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        assert_eq!(
            myers_diff_linear_mt(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
                .expect("myers diff failed")
                .len()
                - 1,
            2
        );
        assert_eq!(
            myers_diff_linear_mt(&b, &a, cmp, Arc::new(AtomicBool::new(false)))
                .expect("myers diff failed")
                .len()
                - 1,
            2
        );
        assert_eq!(
            myers_diff_linear_mt(&a, &a, cmp, Arc::new(AtomicBool::new(false)))
                .expect("myers diff failed")
                .len()
                - 1,
            0
        );
    }

    #[test]
    fn test_linear_mt_complex_interleaving() {
        let a: Vec<char> = "ABCABBA".chars().collect();
        let b: Vec<char> = "CBABAC".chars().collect();
        let cmp = |t1: &char, t2: &char| t1 == t2;

        let path = myers_diff_linear_mt(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");

        // assert_eq!(dist, 5);
        assert_eq!(distance_from_path(&path), 5);
    }

    #[test]
    fn test_linear_mt_path_continuity() {
        let a = vec!["A", "B", "C"];
        let b = vec!["A", "X", "C"];
        let cmp = |t1: &&str, t2: &&str| t1 == t2;

        let path = myers_diff_linear_mt(&a, &b, cmp, Arc::new(AtomicBool::new(false)))
            .expect("myers diff failed");

        // Verify every step in the path is valid (Right, Down, or Diagonal)
        for w in path.windows(2) {
            let (x1, y1) = w[0];
            let (x2, y2) = w[1];
            let dx = x2 - x1;
            let dy = y2 - y1;

            // Valid moves: (1,0), (0,1), or (1,1)
            assert!(
                (dx == 1 && dy == 0) || (dx == 0 && dy == 1) || (dx == 1 && dy == 1),
                "Invalid path jump from ({},{}) to ({},{})",
                x1,
                y1,
                x2,
                y2
            );
        }
    }

    /// Edit script of a unit-step path: `=c` equal, `-c` delete, `+c` insert.
    fn script(path: &[(i32, i32)], source: &[char], target: &[char]) -> String {
        path.windows(2)
            .map(|w| {
                let ((x, y), (x2, y2)) = (w[0], w[1]);
                match (x2 - x, y2 - y) {
                    (1, 1) => format!("={}", source[x as usize]),
                    (1, 0) => format!("-{}", source[x as usize]),
                    (0, 1) => format!("+{}", target[y as usize]),
                    step => panic!("not a unit step: {step:?}"),
                }
            })
            .collect()
    }

    fn align(path: &[(i32, i32)], source: &str, target: &str) -> String {
        let (s, t): (Vec<char>, Vec<char>) = (source.chars().collect(), target.chars().collect());
        let aligned = align_runs_to_line_ends(path, &s, &t, |a, b| a == b, |c| *c == '\n');
        script(&aligned, &s, &t)
    }

    #[test]
    fn insert_run_straddling_a_line_break_slides_to_end_at_it() {
        // a [+\n +x] \n b \n
        let path = [(0, 0), (1, 1), (1, 2), (1, 3), (2, 4), (3, 5), (4, 6)];
        assert_eq!(align(&path, "a\nb\n", "a\nx\nb\n"), "=a=\n+x+\n=b=\n");
    }

    #[test]
    fn delete_run_straddling_a_line_break_slides_to_end_at_it() {
        // k e e p [-\n -o -l -d] \n e n d \n
        let mut path = vec![(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)];
        path.extend((5..=8).map(|x| (x, 4)));
        path.extend((9..=13).map(|x| (x, x - 4)));
        assert_eq!(
            align(&path, "keep\nold\nend\n", "keep\nend\n"),
            "=k=e=e=p=\n-o-l-d-\n=e=n=d=\n"
        );
    }

    #[test]
    fn run_that_cannot_end_at_a_line_break_stays_put() {
        let path = [(0, 0), (1, 1), (1, 2), (2, 3), (3, 4)];
        assert_eq!(align(&path, "ab\n", "axb\n"), "=a+x=b=\n");
    }

    #[test]
    fn run_slides_back_when_it_cannot_slide_forward() {
        // a \n b [+\n +b] at the end of the file
        let path = [(0, 0), (1, 1), (2, 2), (3, 3), (3, 4), (3, 5)];
        assert_eq!(align(&path, "a\nb", "a\nb\nb"), "=a=\n+b+\n=b");
    }

    #[test]
    fn already_aligned_run_stays_put() {
        let path = [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (4, 5), (4, 6)];
        assert_eq!(align(&path, "a\nx\n", "a\nx\nx\n"), "=a=\n=x=\n+x+\n");
    }

    mod line_then_token {
        use super::*;
        use crate::{
            ignore::IgnoreOptions,
            lexer::{Lexer, RawToken},
        };

        const ALGORITHMS: [MyersDiffAlgorithm; 3] = [
            MyersDiffAlgorithm::Trace,
            MyersDiffAlgorithm::Linear,
            MyersDiffAlgorithm::LinearMT,
        ];

        #[derive(Debug, Clone, Copy, PartialEq)]
        enum Op {
            Equal,
            Delete,
            Insert,
        }

        /// One entry per token: the op, the source and target line of the token (None on the
        /// side that doesn't have it).
        type Script = Vec<(Op, Option<usize>, Option<usize>)>;

        fn lex(text: &str) -> Vec<RawToken> {
            Lexer::new(text).parse()
        }

        fn line_of(text: &str, token: &RawToken) -> usize {
            text[..token.span.start].matches('\n').count()
        }

        fn diff(
            algorithm: MyersDiffAlgorithm,
            source: &str,
            target: &str,
            cancel: bool,
        ) -> Option<Script> {
            diff_with(algorithm, source, target, &IgnoreOptions::default(), cancel)
        }

        fn diff_with(
            algorithm: MyersDiffAlgorithm,
            source: &str,
            target: &str,
            ignore: &IgnoreOptions,
            cancel: bool,
        ) -> Option<Script> {
            diff_phases(
                algorithm,
                source,
                target,
                ignore,
                DiffPhases::default(),
                cancel,
            )
        }

        fn diff_phases(
            algorithm: MyersDiffAlgorithm,
            source: &str,
            target: &str,
            ignore: &IgnoreOptions,
            phases: DiffPhases,
            cancel: bool,
        ) -> Option<Script> {
            let (ts, tt) = (lex(source), lex(target));
            let cmp = |a: &RawToken, b: &RawToken| {
                a.kind == b.kind && source[a.span.clone()] == target[b.span.clone()]
            };
            let path = myers_diff_path(
                algorithm,
                DiffInput {
                    source: &ts,
                    target: &tt,
                    source_text: source,
                    target_text: target,
                    ignore: &ignore.mask(&ts, source, &tt, target),
                },
                cmp,
                phases,
                &[],
                Arc::new(AtomicBool::new(cancel)),
            )?;

            assert_eq!(path.first(), Some(&(0, 0)), "{algorithm:?}");
            assert_eq!(
                path.last(),
                Some(&(ts.len() as i32, tt.len() as i32)),
                "{algorithm:?}"
            );
            let mut script = Script::new();
            let (mut rebuilt_source, mut rebuilt_target) = (String::new(), String::new());
            for w in path.windows(2) {
                let ((x, y), (x2, y2)) = (w[0], w[1]);
                let (s, t) = (ts.get(x as usize), tt.get(y as usize));
                let entry = match (x2 - x, y2 - y) {
                    (1, 1) => {
                        let (s, t) = (s.unwrap(), t.unwrap());
                        let line_breaks = ignore.line_endings
                            && s.kind == TokenKind::Newline
                            && t.kind == TokenKind::Newline;
                        assert!(
                            line_breaks || cmp(s, t),
                            "{algorithm:?}: Equal pairs unequal tokens"
                        );
                        rebuilt_source.push_str(&source[s.span.clone()]);
                        rebuilt_target.push_str(&target[t.span.clone()]);
                        (
                            Op::Equal,
                            Some(line_of(source, s)),
                            Some(line_of(target, t)),
                        )
                    }
                    (1, 0) => {
                        rebuilt_source.push_str(&source[s.unwrap().span.clone()]);
                        (Op::Delete, Some(line_of(source, s.unwrap())), None)
                    }
                    (0, 1) => {
                        rebuilt_target.push_str(&target[t.unwrap().span.clone()]);
                        (Op::Insert, None, Some(line_of(target, t.unwrap())))
                    }
                    step => panic!("{algorithm:?}: not a unit step: {step:?}"),
                };
                script.push(entry);
            }
            assert_eq!(
                rebuilt_source, source,
                "{algorithm:?}: source reconstruction"
            );
            assert_eq!(
                rebuilt_target, target,
                "{algorithm:?}: target reconstruction"
            );
            Some(script)
        }

        /// The concatenated text of the deleted and of the inserted tokens.
        fn changed_text(source: &str, target: &str, script: &Script) -> (String, String) {
            let (ts, tt) = (lex(source), lex(target));
            let (mut si, mut ti) = (0, 0);
            let (mut deleted, mut inserted) = (String::new(), String::new());
            for (op, _, _) in script {
                match op {
                    Op::Equal => (si, ti) = (si + 1, ti + 1),
                    Op::Delete => {
                        deleted.push_str(&source[ts[si].span.clone()]);
                        si += 1;
                    }
                    Op::Insert => {
                        inserted.push_str(&target[tt[ti].span.clone()]);
                        ti += 1;
                    }
                }
            }
            (deleted, inserted)
        }

        #[test]
        fn edit_script_reconstructs_both_inputs() {
            let pairs = [
                (
                    "fn main() {\n    let x = 10;\n}\n",
                    "fn main() {\n    let x = 20;\n    let y = 30;\n}\n",
                ),
                ("a\r\nb\r\nc\r\n", "a\r\nB\r\nc\r\nd"),
                ("no newline at end", "no newline\nat end\n"),
                ("line\n", "line\n\n\n"),
                ("\t\tindent\n    spaces\n", "\t\tindent;\n    spaces;\n"),
                ("/* a\n b */ x\n", "/* a\n c */ x\n// y\n"),
                ("x\ny\nx\ny\n", "y\nx\ny\nx\n"),
            ];
            for algorithm in ALGORITHMS {
                for (source, target) in pairs {
                    diff(algorithm, source, target, false).expect("not cancelled");
                    diff(algorithm, target, source, false).expect("not cancelled");
                }
            }
        }

        #[test]
        fn insert_delete_and_replace_hunks_change_only_their_lines() {
            let base = "fn f() {\n    let a = 1;\n    let b = 2;\n}\n";
            let inserted = "fn f() {\n    let a = 1;\n    call(a);\n    let b = 2;\n}\n";
            let replaced = "fn f() {\n    let a = 7;\n    let b = 2;\n}\n";
            for algorithm in ALGORITHMS {
                let script = diff(algorithm, base, inserted, false).unwrap();
                assert_eq!(
                    changed_text(base, inserted, &script),
                    (String::new(), "    call(a);\n".into()),
                    "{algorithm:?}: insert"
                );

                let script = diff(algorithm, inserted, base, false).unwrap();
                assert_eq!(
                    changed_text(inserted, base, &script),
                    ("    call(a);\n".into(), String::new()),
                    "{algorithm:?}: delete"
                );

                let script = diff(algorithm, base, replaced, false).unwrap();
                assert_eq!(
                    changed_text(base, replaced, &script),
                    ("1".into(), "7".into()),
                    "{algorithm:?}: replace"
                );
            }
        }

        #[test]
        fn line_inserted_mid_hunk_does_not_shift_later_pairings() {
            // Every line changes, so the line phase sees one hunk; the new line sits in the middle.
            let source = "let a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\n";
            let target = "let a = 10;\nlet b = 20;\nnew();\nlet c = 30;\nlet d = 40;\n";
            for algorithm in ALGORITHMS {
                let script = diff(algorithm, source, target, false).unwrap();
                let pairs: Vec<(usize, usize)> = script
                    .iter()
                    .filter(|(op, _, _)| *op == Op::Equal)
                    .map(|&(_, s, t)| (s.unwrap(), t.unwrap()))
                    .collect();
                assert!(
                    pairs
                        .iter()
                        .all(|&(s, t)| t == if s < 2 { s } else { s + 1 }),
                    "{algorithm:?}: {pairs:?}"
                );
                for line in 0..4 {
                    assert!(
                        pairs.iter().any(|&(s, _)| s == line),
                        "{algorithm:?}: {line}"
                    );
                }
                assert_eq!(
                    changed_text(source, target, &script),
                    ("1234".into(), "1020new();\n3040".into()),
                    "{algorithm:?}"
                );
            }
        }

        #[test]
        fn identical_files_produce_no_hunks() {
            let text = "fn main() {\r\n    // comment\r\n    let x = \"s\";\r\n}";
            for algorithm in ALGORITHMS {
                let script = diff(algorithm, text, text, false).unwrap();
                assert!(
                    script.iter().all(|(op, _, _)| *op == Op::Equal),
                    "{algorithm:?}"
                );
                assert_eq!(script.len(), lex(text).len());
                assert_eq!(diff(algorithm, "", "", false).unwrap(), Script::new());
            }
        }

        #[test]
        fn one_empty_file() {
            let text = "a\nb c\n\nd";
            for algorithm in ALGORITHMS {
                let script = diff(algorithm, "", text, false).unwrap();
                assert!(
                    script.iter().all(|(op, _, _)| *op == Op::Insert),
                    "{algorithm:?}"
                );
                let script = diff(algorithm, text, "", false).unwrap();
                assert!(
                    script.iter().all(|(op, _, _)| *op == Op::Delete),
                    "{algorithm:?}"
                );
            }
        }

        /// Deterministic generator (xorshift64*): no rand dependency.
        struct Rng(u64);

        impl Rng {
            fn below(&mut self, n: u64) -> u64 {
                self.0 ^= self.0 >> 12;
                self.0 ^= self.0 << 25;
                self.0 ^= self.0 >> 27;
                self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n
            }

            /// Words from a small vocabulary plus a unique id, so lines never repeat but their
            /// tokens do.
            fn line(&mut self, id: &mut usize) -> String {
                let words = ["let", "x", "y", "=", "+", "1", "2", "(", ")", ";", "{", "}"];
                let len = 1 + self.below(8);
                *id += 1;
                (0..len)
                    .map(|_| words[self.below(words.len() as u64) as usize])
                    .chain([format!("id{id}").as_str()])
                    .collect::<Vec<_>>()
                    .join(" ")
            }
        }

        #[test]
        fn large_generated_pair_marks_only_edited_lines() {
            // Tokens repeat across lines, so a global token diff may match tokens of unrelated
            // lines around an edit; the line phase must keep unedited lines equal.
            let (mut rng, mut id) = (Rng(7), 0);
            let (mut source, mut target) = (Vec::new(), Vec::new());
            let (mut edited_source, mut edited_target) = (Vec::new(), Vec::new());
            for _ in 0..1500 {
                let line = rng.line(&mut id);
                match rng.below(20) {
                    0 => {
                        edited_source.push(source.len());
                        source.push(line);
                    }
                    1 => {
                        edited_target.push(target.len());
                        target.push(rng.line(&mut id));
                        source.push(line.clone());
                        target.push(line);
                    }
                    2 => {
                        edited_source.push(source.len());
                        edited_target.push(target.len());
                        source.push(line);
                        target.push(rng.line(&mut id));
                    }
                    _ => {
                        source.push(line.clone());
                        target.push(line);
                    }
                }
            }
            let (source, target) = (source.join("\n") + "\n", target.join("\n") + "\n");

            for algorithm in ALGORITHMS {
                let script = diff(algorithm, &source, &target, false).unwrap();
                for (op, s, t) in &script {
                    match op {
                        Op::Delete => assert!(
                            edited_source.contains(&s.unwrap()),
                            "{algorithm:?}: delete on unedited source line {s:?}"
                        ),
                        Op::Insert => assert!(
                            edited_target.contains(&t.unwrap()),
                            "{algorithm:?}: insert on unedited target line {t:?}"
                        ),
                        Op::Equal => {}
                    }
                }
            }
        }

        #[test]
        fn cancellation_returns_none() {
            let pairs = [
                ("a\nb\nc\n", "a\nx\nc\nd\n"),
                ("same\ntext\n", "same\ntext\n"),
                ("", "only target\n"),
                ("", ""),
            ];
            for algorithm in ALGORITHMS {
                for (source, target) in pairs {
                    assert_eq!(
                        diff(algorithm, source, target, true),
                        None,
                        "{algorithm:?}: {source:?} -> {target:?}"
                    );
                }
            }
        }

        mod phases {
            use super::*;

            const LINE_ONLY: DiffPhases = DiffPhases {
                scope: false,
                line: true,
                token: false,
                character: false,
            };
            const TOKEN_ONLY: DiffPhases = DiffPhases {
                scope: false,
                line: false,
                token: true,
                character: false,
            };

            fn phases(scope: bool, line: bool, token: bool, character: bool) -> DiffPhases {
                DiffPhases {
                    scope,
                    line,
                    token,
                    character,
                }
            }

            fn path(
                algorithm: MyersDiffAlgorithm,
                source: &str,
                target: &str,
                phases: DiffPhases,
                pins: &[Pin],
            ) -> MyersPath {
                let (ts, tt) = (lex(source), lex(target));
                let cmp = |a: &RawToken, b: &RawToken| {
                    a.kind == b.kind && source[a.span.clone()] == target[b.span.clone()]
                };
                myers_diff_path(
                    algorithm,
                    DiffInput {
                        source: &ts,
                        target: &tt,
                        source_text: source,
                        target_text: target,
                        ignore: &IgnoreMask::default(),
                    },
                    cmp,
                    phases,
                    pins,
                    Arc::new(AtomicBool::new(false)),
                )
                .expect("not cancelled")
            }

            fn whole_file_token_diff(
                algorithm: MyersDiffAlgorithm,
                source: &str,
                target: &str,
            ) -> MyersPath {
                let (ts, tt) = (lex(source), lex(target));
                let cmp = |a: &RawToken, b: &RawToken| {
                    a.kind == b.kind && source[a.span.clone()] == target[b.span.clone()]
                };
                let path = raw_diff_path(algorithm, &ts, &tt, cmp, Arc::default()).unwrap();
                let is_line_end = |t: &RawToken| t.kind == TokenKind::Newline;
                align_runs_to_line_ends(&path, &ts, &tt, cmp, is_line_end)
            }

            #[test]
            fn line_only_changes_whole_lines() {
                let cases = [
                    (
                        "fn f() {\n    let a = 1;\n    let b = 2;\n}\n",
                        "fn f() {\n    let a = 7;\n    let b = 2;\n}\n",
                        ("    let a = 1;", "    let a = 7;"),
                    ),
                    (
                        "keep\nlet a = 1;\nlet b = 2;\nend",
                        "keep\nlet a = 10;\nnew();\nlet b = 20;\nend",
                        ("let a = 1;let b = 2;", "let a = 10;new();let b = 20;\n"),
                    ),
                    ("a\nold\nb\n", "a\nb\n", ("old\n", "")),
                    ("", "x\n", ("", "x\n")),
                ];
                for algorithm in ALGORITHMS {
                    for (source, target, (deleted, inserted)) in cases {
                        let script = diff_phases(
                            algorithm,
                            source,
                            target,
                            &IgnoreOptions::default(),
                            LINE_ONLY,
                            false,
                        )
                        .unwrap();
                        assert_eq!(
                            changed_text(source, target, &script),
                            (deleted.into(), inserted.into()),
                            "{algorithm:?}: {source:?} -> {target:?}"
                        );
                    }
                }
            }

            #[test]
            fn token_only_equals_the_whole_file_token_diff() {
                let pairs = [
                    ("a b\nc\n", "c\na x\n"),
                    (
                        "let a = 1;\nlet b = 2;\nlet c = 3;\nlet d = 4;\n",
                        "let a = 10;\nlet b = 20;\nnew();\nlet c = 30;\nlet d = 40;\n",
                    ),
                    ("x\ny\nx\ny\n", "y\nx\ny\nx\n"),
                    ("same\ntext\n", "same\ntext\n"),
                    ("", "only target\n"),
                    ("", ""),
                ];
                for algorithm in ALGORITHMS {
                    for (source, target) in pairs {
                        for (s, t) in [(source, target), (target, source)] {
                            assert_eq!(
                                path(algorithm, s, t, TOKEN_ONLY, &[]),
                                whole_file_token_diff(algorithm, s, t),
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn character_needs_token() {
                for valid in [
                    phases(false, false, false, false),
                    phases(true, false, false, false),
                    phases(false, true, false, false),
                    phases(false, false, true, false),
                    phases(false, true, true, false),
                    phases(false, false, true, true),
                    phases(true, true, false, false),
                    phases(true, true, true, true),
                ] {
                    assert!(valid.is_valid(), "{valid:?}");
                }
                for invalid in [
                    phases(false, false, false, true),
                    phases(false, true, false, true),
                    phases(true, true, false, true),
                ] {
                    assert!(!invalid.is_valid(), "{invalid:?}");
                }
            }

            #[test]
            #[should_panic(expected = "invalid diff phases")]
            fn driver_rejects_character_without_token() {
                path(
                    MyersDiffAlgorithm::Linear,
                    "a\n",
                    "b\n",
                    phases(false, true, false, true),
                    &[],
                );
            }

            #[test]
            #[should_panic(expected = "invalid pins")]
            fn driver_rejects_invalid_pins() {
                let pins = [Pin {
                    source: 0,
                    target: 2,
                }];
                path(
                    MyersDiffAlgorithm::Linear,
                    "a\nb\n",
                    "a\nb\n",
                    DiffPhases::default(),
                    &pins,
                );
            }
        }

        mod ignore_whitespace {
            use super::*;

            fn on() -> IgnoreOptions {
                IgnoreOptions {
                    whitespace: true,
                    ..Default::default()
                }
            }

            /// The line phase's hunks, as (source text, target text).
            pub(super) fn hunks(
                algorithm: MyersDiffAlgorithm,
                source: &str,
                target: &str,
                ignore: &IgnoreOptions,
            ) -> Vec<(String, String)> {
                let (ts, tt) = (lex(source), lex(target));
                let text = |text: &str, tokens: &[RawToken], range: Range<usize>| -> String {
                    tokens[range]
                        .iter()
                        .map(|t| &text[t.span.clone()])
                        .collect()
                };
                line_diff(
                    algorithm,
                    &ts,
                    &tt,
                    text_key(source, target),
                    &ignore.mask(&ts, source, &tt, target),
                    Arc::new(AtomicBool::new(false)),
                )
                .expect("not cancelled")
                .into_iter()
                .map(|h| (text(source, &ts, h.source), text(target, &tt, h.target)))
                .collect()
            }

            /// Lines that differ only in whitespace: indentation, inner and trailing blanks,
            /// line endings, a missing final newline.
            const WHITESPACE_ONLY: [(&str, &str); 4] = [
                (
                    "fn f() {\n    let a = 1;\n\tlet b  =  2;   \n}\n",
                    "fn f() {\nlet a = 1;\n    let b = 2;\n}\n",
                ),
                // A plain token diff matches the blanks and edits `a` (see below).
                ("\t a\n", "a\t \n"),
                ("a\r\nb\r\n", "a\nb\n"),
                ("a\n b", "a\nb\n"),
            ];

            #[test]
            fn whitespace_only_line_changes_form_a_hunk_only_with_the_option_off() {
                for algorithm in ALGORITHMS {
                    for (source, target) in WHITESPACE_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            assert_eq!(
                                hunks(algorithm, s, t, &on()),
                                vec![],
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );
                            assert_ne!(
                                hunks(algorithm, s, t, &IgnoreOptions::default()),
                                vec![],
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn whitespace_only_changes_reconstruct_and_edit_only_whitespace() {
                for algorithm in ALGORITHMS {
                    let script = diff(algorithm, "\t a\n", "a\t \n", false).unwrap();
                    assert!(
                        changed_text("\t a\n", "a\t \n", &script).0.contains('a'),
                        "{algorithm:?}: the pair no longer tests key alignment"
                    );

                    for (source, target) in WHITESPACE_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            let script = diff_with(algorithm, s, t, &on(), false).unwrap();
                            let (deleted, inserted) = changed_text(s, t, &script);
                            assert!(
                                deleted.trim().is_empty() && inserted.trim().is_empty(),
                                "{algorithm:?}: {s:?} -> {t:?}: -{deleted:?} +{inserted:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn a_real_change_among_reindented_lines_is_the_only_hunk() {
                let source = "fn f() {\n    let a = 1;\n    let b = 2;\n    let c = 3;\n}\n";
                let target = "fn f()  {\n\tlet a = 1;\n\tlet b = 20;\n\tlet c = 3;\n}";
                let non_blank = |s: &str| s.split_whitespace().collect::<String>();
                for algorithm in ALGORITHMS {
                    assert_eq!(
                        hunks(algorithm, source, target, &on()),
                        vec![("    let b = 2;\n".into(), "\tlet b = 20;\n".into())],
                        "{algorithm:?}"
                    );
                    for (s, t) in [(source, target), (target, source)] {
                        let script = diff_with(algorithm, s, t, &on(), false).unwrap();
                        let (deleted, inserted) = changed_text(s, t, &script);
                        let mut changed = [non_blank(&deleted), non_blank(&inserted)];
                        changed.sort();
                        assert_eq!(changed, ["2", "20"], "{algorithm:?}: {s:?} -> {t:?}");
                    }
                }
            }
        }

        mod ignore_comments {
            use super::{ignore_whitespace::hunks, *};
            use crate::lexer::TokenKind;

            fn on() -> IgnoreOptions {
                IgnoreOptions {
                    comments: true,
                    ..Default::default()
                }
            }

            fn with_whitespace() -> IgnoreOptions {
                IgnoreOptions {
                    whitespace: true,
                    comments: true,
                    ..Default::default()
                }
            }

            /// Lines that differ only in comments: a line comment, words added inside a block
            /// comment (its blanks are part of it), an inline block comment, and comments added
            /// after code (the blanks before them go with them).
            const COMMENT_ONLY: [(&str, &str); 4] = [
                ("let a = 1; // old\n", "let a = 1; // new text\n"),
                ("/*\n * foo bar\n */\nx();\n", "/*\n * foo\n */\nx();\n"),
                (
                    "call(a, /* first */ b);\n",
                    "call(a, /* the first one */ b);\n",
                ),
                ("x();\ny();\n", "x(); // note\ny();  /* more */\n"),
            ];

            /// The (kind, text) of every deleted and inserted token.
            pub(super) fn edited(
                source: &str,
                target: &str,
                script: &Script,
            ) -> Vec<(TokenKind, String)> {
                let (ts, tt) = (lex(source), lex(target));
                let (mut si, mut ti) = (0, 0);
                let mut edited = Vec::new();
                for (op, _, _) in script {
                    match op {
                        Op::Equal => (si, ti) = (si + 1, ti + 1),
                        Op::Delete => {
                            edited.push((ts[si].kind, source[ts[si].span.clone()].to_string()));
                            si += 1;
                        }
                        Op::Insert => {
                            edited.push((tt[ti].kind, target[tt[ti].span.clone()].to_string()));
                            ti += 1;
                        }
                    }
                }
                edited
            }

            fn is_comment_or_blank(kind: TokenKind) -> bool {
                kind.is_comment() || matches!(kind, TokenKind::Whitespace | TokenKind::Tab)
            }

            #[test]
            fn comment_only_line_changes_form_a_hunk_only_with_the_option_off() {
                for algorithm in ALGORITHMS {
                    for (source, target) in COMMENT_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            assert_eq!(
                                hunks(algorithm, s, t, &on()),
                                vec![],
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );
                            assert_ne!(
                                hunks(algorithm, s, t, &IgnoreOptions::default()),
                                vec![],
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn comment_only_changes_edit_only_comments_and_their_blanks() {
                for algorithm in ALGORITHMS {
                    for (source, target) in COMMENT_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            let script = diff_with(algorithm, s, t, &on(), false).unwrap();
                            let edited = edited(s, t, &script);
                            assert!(
                                edited.iter().all(|(kind, _)| is_comment_or_blank(*kind)),
                                "{algorithm:?}: {s:?} -> {t:?}: {edited:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn a_code_change_next_to_a_comment_change_is_still_a_hunk() {
                let source = "a();\nlet a = 1; // old\nb();\n";
                let target = "a();\nlet a = 2; // new\nb();\n";
                for algorithm in ALGORITHMS {
                    for ignore in [on(), with_whitespace()] {
                        assert_eq!(
                            hunks(algorithm, source, target, &ignore),
                            vec![("let a = 1; // old\n".into(), "let a = 2; // new\n".into())],
                            "{algorithm:?}, {ignore:?}"
                        );
                        let script = diff_with(algorithm, source, target, &ignore, false).unwrap();
                        let code: Vec<_> = edited(source, target, &script)
                            .into_iter()
                            .filter(|(kind, _)| !is_comment_or_blank(*kind))
                            .map(|(_, text)| text)
                            .collect();
                        assert_eq!(code, ["1", "2"], "{algorithm:?}, {ignore:?}");
                    }
                }
            }

            #[test]
            fn whitespace_and_comment_changes_need_both_options() {
                let source = "fn f() {\n    let a = 1; // old\n    let b = 2;\n}\n";
                let target = "fn f() {\n\tlet a = 1;   /* new */\n\tlet b = 2; // added\n}";
                for algorithm in ALGORITHMS {
                    for (s, t) in [(source, target), (target, source)] {
                        let whitespace_only = IgnoreOptions {
                            whitespace: true,
                            ..Default::default()
                        };
                        assert_ne!(hunks(algorithm, s, t, &on()), vec![], "{algorithm:?}");
                        assert_ne!(
                            hunks(algorithm, s, t, &whitespace_only),
                            vec![],
                            "{algorithm:?}"
                        );
                        assert_eq!(
                            hunks(algorithm, s, t, &with_whitespace()),
                            vec![],
                            "{algorithm:?}: {s:?} -> {t:?}"
                        );

                        let script = diff_with(algorithm, s, t, &with_whitespace(), false).unwrap();
                        let edited = edited(s, t, &script);
                        assert!(
                            edited
                                .iter()
                                .all(|(kind, _)| kind.is_comment() || kind.is_whitespace()),
                            "{algorithm:?}: {s:?} -> {t:?}: {edited:?}"
                        );
                    }
                }
            }
        }

        mod ignore_regex {
            use super::{ignore_comments::edited, ignore_whitespace::hunks, *};
            use crate::ignore::IgnorePatterns;

            const TIME: &str = r"\d\d:\d\d:\d\d";

            fn on(patterns: &str) -> IgnoreOptions {
                IgnoreOptions {
                    patterns: IgnorePatterns::new(patterns),
                    ..Default::default()
                }
            }

            /// Lines that differ only in text the patterns match: timestamps (several tokens per
            /// match), and an id under a second pattern.
            const MATCHED_ONLY: [(&str, &str); 3] = [
                (
                    "[12:00:01] start\n[12:00:02] done\n",
                    "[12:00:05] start\n[12:00:09] done\n",
                ),
                ("a();\nid=1234 ok\nb();\n", "a();\nid=98 ok\nb();\n"),
                ("[01:02:03] id=7\n", "[23:59:59] id=1234\n"),
            ];
            const PATTERNS: &str = "\\d\\d:\\d\\d:\\d\\d\nid=\\d+";

            /// Token text the patterns can cover. An ignored run is edited as a whole, so equal
            /// separators inside a timestamp may be deleted and reinserted (all hidden).
            fn is_matched_text(text: &str) -> bool {
                ["id", "="].contains(&text) || text.chars().all(|c| c.is_ascii_digit() || c == ':')
            }

            #[test]
            fn matched_only_line_changes_form_a_hunk_only_with_patterns() {
                for algorithm in ALGORITHMS {
                    for (source, target) in MATCHED_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            assert_eq!(
                                hunks(algorithm, s, t, &on(PATTERNS)),
                                vec![],
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );
                            assert_ne!(
                                hunks(algorithm, s, t, &IgnoreOptions::default()),
                                vec![],
                                "{algorithm:?}: {s:?} -> {t:?}"
                            );

                            let script = diff_with(algorithm, s, t, &on(PATTERNS), false).unwrap();
                            let edited = edited(s, t, &script);
                            assert!(
                                edited.iter().all(|(_, text)| is_matched_text(text)),
                                "{algorithm:?}: {s:?} -> {t:?}: {edited:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn a_partially_matched_token_change_is_still_a_hunk() {
                // `fooba` covers part of the changed identifier only.
                let (source, target) = ("x();\nfoobar();\n", "x();\nfoobaz();\n");
                for algorithm in ALGORITHMS {
                    assert_eq!(
                        hunks(algorithm, source, target, &on("fooba")),
                        vec![("foobar();\n".into(), "foobaz();\n".into())],
                        "{algorithm:?}"
                    );
                }
            }

            #[test]
            fn an_invalid_pattern_leaves_the_valid_ones_working() {
                let (source, target) = MATCHED_ONLY[0];
                for algorithm in ALGORITHMS {
                    let ignore = on(&format!("(\n{TIME}\n["));
                    assert_eq!(ignore.patterns.errors().len(), 2);
                    assert_eq!(hunks(algorithm, source, target, &ignore), vec![]);
                }
            }

            #[test]
            fn a_pattern_never_matches_across_lines() {
                // `\d\n\d` would cover both changed numbers if lines were joined.
                let (source, target) = ("a 1\n2 b\n", "a 3\n4 b\n");
                for algorithm in ALGORITHMS {
                    assert_ne!(
                        hunks(algorithm, source, target, &on(r"\d\n\d")),
                        vec![],
                        "{algorithm:?}"
                    );
                }
            }

            #[test]
            fn matched_whitespace_and_comment_changes_need_all_three_options() {
                let source = "\t[12:00:01] run(); // a\n";
                let target = "    [12:00:07] run();   /* b */\n";
                let options = |whitespace, comments, patterns| IgnoreOptions {
                    whitespace,
                    comments,
                    patterns: IgnorePatterns::new(if patterns { TIME } else { "" }),
                    ..Default::default()
                };
                for algorithm in ALGORITHMS {
                    for (s, t) in [(source, target), (target, source)] {
                        for two in [
                            options(true, true, false),
                            options(true, false, true),
                            options(false, true, true),
                        ] {
                            assert_ne!(hunks(algorithm, s, t, &two), vec![], "{algorithm:?}");
                        }
                        let all = options(true, true, true);
                        assert_eq!(hunks(algorithm, s, t, &all), vec![], "{algorithm:?}");

                        let script = diff_with(algorithm, s, t, &all, false).unwrap();
                        let edited = edited(s, t, &script);
                        assert!(
                            edited.iter().all(|(kind, text)| kind.is_comment()
                                || kind.is_whitespace()
                                || is_matched_text(text)),
                            "{algorithm:?}: {s:?} -> {t:?}: {edited:?}"
                        );
                    }
                }
            }
        }

        mod ignore_line_endings {
            use super::{ignore_comments::edited, ignore_whitespace::hunks, *};

            fn on() -> IgnoreOptions {
                IgnoreOptions {
                    line_endings: true,
                    ..Default::default()
                }
            }

            const LINE_ENDINGS_ONLY: [(&str, &str); 3] = [
                ("a\r\nb\r\n", "a\nb\n"),
                ("a\rb\r", "a\r\nb\n"),
                ("a\r\nb\nc\r", "a\nb\r\nc\n"),
            ];

            #[test]
            fn crlf_lf_and_cr_lines_are_equal_only_with_the_option_on() {
                for algorithm in ALGORITHMS {
                    for (source, target) in LINE_ENDINGS_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            assert_eq!(hunks(algorithm, s, t, &on()), vec![], "{algorithm:?}");
                            let script = diff_with(algorithm, s, t, &on(), false).unwrap();
                            assert_eq!(edited(s, t, &script), vec![], "{algorithm:?}: {s:?}");
                            let off = diff(algorithm, s, t, false).unwrap();
                            assert_ne!(edited(s, t, &off), vec![], "{algorithm:?}: {s:?}");
                        }
                    }
                }
            }

            #[test]
            fn every_phase_combination_pairs_the_line_breaks() {
                let (source, target) = ("fn f() {\r\n  x();\r\n}\r\n", "fn f() {\n  x();\n}\n");
                for algorithm in ALGORITHMS {
                    for bits in 1..16u8 {
                        let phases = DiffPhases {
                            scope: bits & 1 != 0,
                            line: bits & 2 != 0,
                            token: bits & 4 != 0,
                            character: bits & 8 != 0,
                        };
                        if !phases.is_valid() {
                            continue;
                        }
                        let script =
                            diff_phases(algorithm, source, target, &on(), phases, false).unwrap();
                        assert!(
                            script.iter().all(|(op, ..)| *op == Op::Equal),
                            "{algorithm:?} {phases:?}: {script:?}"
                        );
                    }
                }
            }

            #[test]
            fn a_real_change_next_to_changed_line_endings_edits_only_the_change() {
                let (source, target) = ("a\r\nb c\r\nd\r\n", "a\nb x\nd\n");
                for algorithm in ALGORITHMS {
                    assert_eq!(
                        hunks(algorithm, source, target, &on()),
                        vec![("b c\r\n".into(), "b x\n".into())],
                        "{algorithm:?}"
                    );
                    let script = diff_with(algorithm, source, target, &on(), false).unwrap();
                    assert_eq!(
                        edited(source, target, &script),
                        [
                            (TokenKind::Identifier, "c".into()),
                            (TokenKind::Identifier, "x".into())
                        ],
                        "{algorithm:?}"
                    );
                }
            }

            #[test]
            fn a_missing_final_line_break_still_differs() {
                for algorithm in ALGORITHMS {
                    assert_eq!(
                        hunks(algorithm, "a\r\nb", "a\nb\n", &on()),
                        vec![("b".into(), "b\n".into())],
                        "{algorithm:?}"
                    );
                }
            }
        }

        mod ignore_file_markers {
            use super::{ignore_comments::edited, ignore_whitespace::hunks, *};

            fn on() -> IgnoreOptions {
                IgnoreOptions {
                    file_markers: true,
                    ..Default::default()
                }
            }

            const MARKERS_ONLY: [(&str, &str); 3] = [
                ("\u{feff}a\nb\n", "a\nb\n"),
                ("a\nb", "a\nb\n"),
                ("\u{feff}if x {\n}", "if x {\n}\n"),
            ];

            #[test]
            fn a_bom_and_a_missing_final_line_break_are_ignored_only_with_the_option_on() {
                for algorithm in ALGORITHMS {
                    for (source, target) in MARKERS_ONLY {
                        for (s, t) in [(source, target), (target, source)] {
                            assert_eq!(hunks(algorithm, s, t, &on()), vec![], "{algorithm:?}");
                            assert_ne!(
                                hunks(algorithm, s, t, &IgnoreOptions::default()),
                                vec![],
                                "{algorithm:?}: {s:?}"
                            );
                            let script = diff_with(algorithm, s, t, &on(), false).unwrap();
                            let edited = edited(s, t, &script);
                            assert!(
                                edited.iter().all(|(kind, _)| matches!(
                                    kind,
                                    TokenKind::Bom | TokenKind::Newline
                                )),
                                "{algorithm:?}: {s:?} -> {t:?}: {edited:?}"
                            );
                        }
                    }
                }
            }

            #[test]
            fn blanks_line_endings_and_extra_blank_lines_still_differ() {
                let pairs = [
                    ("a b\n", "a  b\n"),
                    (" a\n", "a\n"),
                    ("a \n", "a\n"),
                    ("a\n", "a\n\n"),
                    ("a\r\nb\n", "a\nb\n"),
                ];
                for algorithm in ALGORITHMS {
                    for (s, t) in pairs {
                        assert_ne!(
                            hunks(algorithm, s, t, &on()),
                            vec![],
                            "{algorithm:?}: {s:?}"
                        );
                    }
                }
            }

            #[test]
            fn with_line_endings_ignored_too_only_the_markers_are_edited() {
                let both = IgnoreOptions {
                    line_endings: true,
                    file_markers: true,
                    ..Default::default()
                };
                let (source, target) = ("\u{feff}a\r\nb\r\n", "a\nb");
                for algorithm in ALGORITHMS {
                    for (s, t) in [(source, target), (target, source)] {
                        assert_eq!(hunks(algorithm, s, t, &both), vec![], "{algorithm:?}");
                        let script = diff_with(algorithm, s, t, &both, false).unwrap();
                        assert_eq!(
                            edited(s, t, &script),
                            [
                                (TokenKind::Bom, "\u{feff}".into()),
                                (TokenKind::Newline, "\r\n".into())
                            ],
                            "{algorithm:?}: {s:?}"
                        );
                    }
                }
            }
        }
    }

    mod pins {
        use super::*;

        fn pin(source: usize, target: usize) -> Pin {
            Pin { source, target }
        }

        #[test]
        fn increasing_pins_inside_both_files_are_valid() {
            assert_eq!(validate_pins(&[], 0, 0), Ok(()));
            assert_eq!(validate_pins(&[pin(0, 0)], 1, 1), Ok(()));
            assert_eq!(
                validate_pins(&[pin(0, 0), pin(2, 5), pin(3, 6)], 4, 7),
                Ok(())
            );
        }

        #[test]
        fn crossing_and_repeated_pins_are_rejected() {
            for pins in [
                [pin(1, 4), pin(2, 3)],
                [pin(2, 3), pin(1, 4)],
                [pin(1, 3), pin(1, 4)],
                [pin(1, 3), pin(2, 3)],
                [pin(1, 3), pin(1, 3)],
            ] {
                assert_eq!(
                    validate_pins(&pins, 10, 10),
                    Err(PinError::NotIncreasing {
                        pin: pins[1],
                        previous: pins[0],
                    }),
                    "{pins:?}"
                );
            }
        }

        #[test]
        fn out_of_range_pins_are_rejected() {
            for bad in [pin(4, 0), pin(0, 7), pin(9, 9)] {
                assert_eq!(
                    validate_pins(&[pin(0, 0), bad], 4, 7),
                    Err(PinError::OutOfRange {
                        pin: bad,
                        source_lines: 4,
                        target_lines: 7,
                    }),
                    "{bad:?}"
                );
            }
            assert!(validate_pins(&[pin(0, 0)], 0, 1).is_err());
        }

        #[test]
        fn reasons_use_one_based_lines() {
            assert_eq!(
                validate_pins(&[pin(4, 0)], 4, 7).unwrap_err().to_string(),
                "pin left #5 : right #1 is outside the files (left has 4 lines, right has 7)"
            );
            assert_eq!(
                validate_pins(&[pin(1, 4), pin(2, 3)], 10, 10)
                    .unwrap_err()
                    .to_string(),
                "pin left #3 : right #4 must come after pin left #2 : right #5 on both sides"
            );
        }

        mod in_driver {
            use std::sync::atomic::AtomicUsize;

            use super::*;
            use crate::{
                diff_builder::{DiffBuilderOptions, LineContent, RowBg, RowSides, build_diff_rows},
                diff_ir::DiffIR,
                ignore::IgnoreOptions,
                lexer::{Lexer, RawToken},
                test_harness::DiffTestHarness,
            };

            const ALGORITHMS: [MyersDiffAlgorithm; 3] = [
                MyersDiffAlgorithm::Trace,
                MyersDiffAlgorithm::Linear,
                MyersDiffAlgorithm::LinearMT,
            ];
            const LINE_ONLY: DiffPhases = DiffPhases {
                scope: false,
                line: true,
                token: false,
                character: false,
            };
            const TOKEN_ONLY: DiffPhases = DiffPhases {
                scope: false,
                line: false,
                token: true,
                character: false,
            };
            const PHASE_SETS: [DiffPhases; 3] = [
                DiffPhases {
                    scope: false,
                    line: true,
                    token: true,
                    character: false,
                },
                LINE_ONLY,
                TOKEN_ONLY,
            ];

            fn lex(text: &str) -> Vec<RawToken> {
                Lexer::new(text).collect()
            }

            fn path(
                algorithm: MyersDiffAlgorithm,
                s1: &str,
                s2: &str,
                ignore: &IgnoreOptions,
                phases: DiffPhases,
                pins: &[Pin],
            ) -> MyersPath {
                let (t1, t2) = (lex(s1), lex(s2));
                let cmp = |a: &RawToken, b: &RawToken| {
                    a.kind == b.kind && s1[a.span.clone()] == s2[b.span.clone()]
                };
                myers_diff_path(
                    algorithm,
                    DiffInput {
                        source: &t1,
                        target: &t2,
                        source_text: s1,
                        target_text: s2,
                        ignore: &ignore.mask(&t1, s1, &t2, s2),
                    },
                    cmp,
                    phases,
                    pins,
                    Arc::new(AtomicBool::new(false)),
                )
                .expect("not cancelled")
            }

            fn options() -> DiffBuilderOptions {
                DiffBuilderOptions {
                    ghost_rows: false,
                    ..Default::default()
                }
            }

            fn rows<'a>(
                algorithm: MyersDiffAlgorithm,
                s1: &'a str,
                s2: &'a str,
                phases: DiffPhases,
                pins: &[Pin],
            ) -> DiffTestHarness<'a> {
                let path = path(algorithm, s1, s2, &IgnoreOptions::default(), phases, pins);
                DiffTestHarness::new(s1, s2, path, options(), 8)
            }

            #[test]
            fn one_pin_aligns_lines_the_plain_diff_does_not() {
                let s1 = "boot\nlinked\nserve\n";
                let s2 = "boot\nwait\nwait\nonline\nserve\n";
                for algorithm in ALGORITHMS {
                    rows(algorithm, s1, s2, DiffPhases::default(), &[])
                        .assert_row(1, 2, 2, "linked\n", "wait\n");

                    for phases in PHASE_SETS {
                        let h = rows(algorithm, s1, s2, phases, &[pin(1, 3)]);
                        h.assert_row(0, 1, 1, "boot\n", "boot\n");
                        h.assert_row(1, -1, 2, "VOID", "wait\n");
                        h.assert_row(2, -1, 3, "VOID", "wait\n");
                        h.assert_row(3, 2, 4, "linked\n", "online\n");
                        h.assert_row(4, 3, 5, "serve\n", "serve\n");
                        assert_eq!(h.rows().len(), 5, "{algorithm:?} {phases:?}");
                    }
                }
            }

            #[test]
            fn several_pins_align_each_stretch() {
                let s1 = "boot\nlinked\nack\ngone\nserve\n";
                let s2 = "boot\nwait\nwait\nonline\nreply\nreply\nok\nserve\n";
                let pins = [pin(0, 0), pin(1, 3), pin(2, 6)];
                for algorithm in ALGORITHMS {
                    for phases in PHASE_SETS {
                        let h = rows(algorithm, s1, s2, phases, &pins);
                        h.assert_row(0, 1, 1, "boot\n", "boot\n");
                        h.assert_row(1, -1, 2, "VOID", "wait\n");
                        h.assert_row(2, -1, 3, "VOID", "wait\n");
                        h.assert_row(3, 2, 4, "linked\n", "online\n");
                        h.assert_row(4, -1, 5, "VOID", "reply\n");
                        h.assert_row(5, -1, 6, "VOID", "reply\n");
                        h.assert_row(6, 3, 7, "ack\n", "ok\n");
                        h.assert_row(7, 4, -1, "gone\n", "VOID");
                        h.assert_row(8, 5, 8, "serve\n", "serve\n");
                        assert_eq!(h.rows().len(), 9, "{algorithm:?} {phases:?}");
                    }
                }
            }

            #[test]
            fn pinned_lines_with_different_text_are_a_changed_pair_on_one_row() {
                let s1 = "a\ngone\nlet x = 1;\nb\n";
                let s2 = "a\nfn y() {}\n";
                for algorithm in ALGORITHMS {
                    for phases in PHASE_SETS {
                        let h = rows(algorithm, s1, s2, phases, &[pin(2, 1)]);
                        h.assert_row(0, 1, 1, "a\n", "a\n");
                        h.assert_row(1, 2, -1, "gone\n", "VOID");
                        h.assert_row(2, 3, 2, "let x = 1;\n", "fn y() {}\n");
                        h.assert_row(3, 4, -1, "b\n", "VOID");
                        assert_eq!(h.rows().len(), 4, "{algorithm:?} {phases:?}");
                    }
                }

                let (s1, s2) = ("a\nold", "new");
                for algorithm in ALGORITHMS {
                    for phases in PHASE_SETS {
                        let h = rows(algorithm, s1, s2, phases, &[pin(1, 0)]);
                        h.assert_row(0, 1, -1, "a\n", "VOID");
                        h.assert_row(1, 2, 1, "old", "new");
                        assert_eq!(h.rows().len(), 2, "{algorithm:?} {phases:?}");
                    }
                }
            }

            #[test]
            fn pinned_lines_honor_the_ignore_options() {
                let s1 = "a\n  x = 1;\nb\n";
                let s2 = "a\nb\nx  =  1;\n";
                let ignore = IgnoreOptions {
                    whitespace: true,
                    ..Default::default()
                };
                for algorithm in ALGORITHMS {
                    for phases in PHASE_SETS {
                        let path = path(algorithm, s1, s2, &ignore, phases, &[pin(1, 2)]);
                        let options = DiffBuilderOptions {
                            ignore: ignore.clone(),
                            ..options()
                        };
                        let h = DiffTestHarness::new(s1, s2, path, options, 8);
                        h.assert_row(0, 1, 1, "a\n", "a\n");
                        h.assert_row(1, -1, 2, "VOID", "b\n");
                        h.assert_row(2, 2, 3, "  x = 1;\n", "x  =  1;\n");
                        h.assert_row(3, 3, -1, "b\n", "VOID");
                        assert_eq!(h.rows().len(), 4, "{algorithm:?} {phases:?}");
                    }
                }
            }

            #[test]
            fn a_pinned_pair_of_equal_lines_where_only_one_ends_the_file_still_diffs() {
                let s = "x\nx\n";
                let ignore = IgnoreOptions {
                    file_markers: true,
                    ..Default::default()
                };
                for algorithm in ALGORITHMS {
                    for phases in PHASE_SETS {
                        let path = path(algorithm, s, s, &ignore, phases, &[pin(0, 1)]);
                        let options = DiffBuilderOptions {
                            ignore: ignore.clone(),
                            ..options()
                        };
                        let h = DiffTestHarness::new(s, s, path, options, 8);
                        h.assert_row(0, -1, 1, "VOID", "x\n");
                        h.assert_row(1, 1, 2, "x\n", "x\n");
                        h.assert_row(2, 2, -1, "x\n", "VOID");
                        assert_eq!(h.rows().len(), 3, "{algorithm:?} {phases:?}");
                    }
                }
            }

            #[test]
            fn line_only_puts_a_changed_line_beside_its_counterpart() {
                let s1 = "a\nlet x = 1;\nb\n";
                let s2 = "a\nlet x = 2;\nnew\nb\n";
                for algorithm in ALGORITHMS {
                    let h = rows(algorithm, s1, s2, LINE_ONLY, &[]);
                    h.assert_row(0, 1, 1, "a\n", "a\n");
                    h.assert_row(1, 2, 2, "let x = 1;\n", "let x = 2;\n");
                    h.assert_row(2, -1, 3, "VOID", "new\n");
                    h.assert_row(3, 3, 4, "b\n", "b\n");
                    assert_eq!(h.rows().len(), 4, "{algorithm:?}");
                }
            }

            #[test]
            fn no_phases_put_line_k_beside_line_k_unmarked() {
                let (s1, s2) = ("a\nb\n", "x\ny\nz\n");
                let none = DiffPhases {
                    scope: false,
                    line: false,
                    token: false,
                    character: false,
                };
                for algorithm in ALGORITHMS {
                    let path = path(algorithm, s1, s2, &IgnoreOptions::default(), none, &[]);
                    let options = DiffBuilderOptions {
                        phases: none,
                        ghost_rows: true,
                        ..options()
                    };
                    let h = DiffTestHarness::new(s1, s2, path, options, 8);
                    h.assert_row(0, 1, 1, "a\n", "x\n");
                    h.assert_row(1, 2, 2, "b\n", "y\n");
                    h.assert_row(2, -1, 3, "VOID", "z\n");
                    assert_eq!(h.rows().len(), 3, "{algorithm:?}");
                    for row in h.rows() {
                        for side in [&row.left, &row.right] {
                            if let LineContent::Code { tokens, bg, .. } = side {
                                assert_eq!(*bg, RowBg::None, "{algorithm:?} {row:?}");
                                assert!(tokens.iter().all(|(_, _, ghost)| !ghost), "{row:?}");
                            }
                        }
                    }
                }
            }

            #[test]
            fn scope_on_top_of_line_shows_what_line_alone_shows() {
                let s1 = "fn a() {\n    x();\n}\nfn b() {\n    y();\n    keep();\n}\nfn c() {\n    z();\n}\n";
                let s2 = "fn a() {\n    x();\n}\nfn renamed() {\n    y();\n    keep();\n}\nfn c() {\n    w();\n}\n";
                let with_token = DiffPhases {
                    token: true,
                    ..LINE_ONLY
                };
                for algorithm in ALGORITHMS {
                    for phases in [LINE_ONLY, with_token] {
                        let scoped = DiffPhases {
                            scope: true,
                            ..phases
                        };
                        assert_eq!(
                            format!("{:?}", rows(algorithm, s1, s2, scoped, &[]).rows()),
                            format!("{:?}", rows(algorithm, s1, s2, phases, &[]).rows()),
                            "{algorithm:?} {phases:?}"
                        );
                    }
                }
            }

            #[test]
            fn no_pins_equals_the_plain_diff() {
                let pairs = [
                    (
                        "boot\nretry\nlinked\nserve\n",
                        "boot\nwait\nwait\nonline\nserve\n",
                    ),
                    ("a\ngone\nlet x = 1;\nb\n", "a\nb\nfn y() {}"),
                    ("x\ny\nx\ny\n", "y\nx\ny\nx\n"),
                    ("", "only target\n"),
                ];
                for algorithm in ALGORITHMS {
                    for (s1, s2) in pairs {
                        let (t1, t2) = (lex(s1), lex(s2));
                        let cmp = |a: &RawToken, b: &RawToken| {
                            a.kind == b.kind && s1[a.span.clone()] == s2[b.span.clone()]
                        };
                        let (mask, cancel) = (IgnoreMask::default(), Arc::default());
                        let key = text_key(s1, s2);
                        let hunks = line_diff(algorithm, &t1, &t2, key, &mask, Arc::clone(&cancel))
                            .unwrap();
                        let plain =
                            token_diff(algorithm, &t1, &t2, &hunks, cmp, &mask, cancel).unwrap();
                        let ir = DiffIR::new(&plain, false, Arc::default()).unwrap();
                        let plain_rows = build_diff_rows(
                            ir,
                            RowSides {
                                tokens_source: Some(&t1),
                                tokens_target: Some(&t2),
                                text_source: s1,
                                text_target: s2,
                            },
                            &options(),
                            8,
                        );

                        let h = rows(algorithm, s1, s2, DiffPhases::default(), &[]);
                        assert_eq!(
                            format!("{:?}", h.rows()),
                            format!("{plain_rows:?}"),
                            "{algorithm:?}: {s1:?} -> {s2:?}"
                        );
                    }
                }
            }

            fn large_pinned_input() -> (String, String, Vec<Pin>) {
                let (mut s1, mut s2, mut pins) = (String::new(), String::new(), Vec::new());
                let (mut l1, mut l2) = (0, 0);
                for i in 0..4000 {
                    let line = format!("let v{} = {} + {};\n", i % 13, i % 7, i);
                    match i % 10 {
                        0 => {
                            pins.push(pin(l1, l2));
                            s1 += &line;
                            s2 += &format!("log({i});\n");
                        }
                        3 => s1 += &line,
                        6 => s2 += &line,
                        _ => {
                            s1 += &line;
                            s2 += &format!("let v{} = {} + {};\n", i % 13, i % 5, i);
                        }
                    }
                    if i % 10 != 6 {
                        l1 += 1;
                    }
                    if i % 10 != 3 {
                        l2 += 1;
                    }
                }
                (s1, s2, pins)
            }

            #[test]
            fn cancellation_returns_none_promptly_with_pins() {
                let (s1, s2, pins) = large_pinned_input();
                let (t1, t2) = (lex(&s1), lex(&s2));
                validate_pins(&pins, split_lines(&t1).len(), split_lines(&t2).len()).unwrap();
                for algorithm in ALGORITHMS {
                    for phases in PHASE_SETS {
                        let run = |cancel_after: usize| {
                            let calls = AtomicUsize::new(0);
                            let cancel = Arc::new(AtomicBool::new(cancel_after == 0));
                            let cmp = |a: &RawToken, b: &RawToken| {
                                if calls.fetch_add(1, Ordering::Relaxed) + 1 >= cancel_after {
                                    cancel.store(true, Ordering::Relaxed);
                                }
                                a.kind == b.kind && s1[a.span.clone()] == s2[b.span.clone()]
                            };
                            let path = myers_diff_path(
                                algorithm,
                                DiffInput {
                                    source: &t1,
                                    target: &t2,
                                    source_text: &s1,
                                    target_text: &s2,
                                    ignore: &IgnoreMask::default(),
                                },
                                cmp,
                                phases,
                                &pins,
                                Arc::clone(&cancel),
                            );
                            (path.is_some(), calls.into_inner())
                        };
                        let (finished, total) = run(usize::MAX);
                        assert!(finished, "{algorithm:?} {phases:?}");
                        let (finished, cancelled) = run(total / 10);
                        assert!(!finished, "{algorithm:?} {phases:?}");
                        assert!(
                            cancelled < total / 2,
                            "{algorithm:?} {phases:?}: {cancelled} of {total} compares"
                        );
                        assert_eq!(run(0), (false, 0), "{algorithm:?} {phases:?}");
                    }
                }
            }
        }
    }
}

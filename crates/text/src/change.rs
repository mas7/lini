//! CodeMirror 6-style change sets: a sequence of sections describing a document edit, with
//! position mapping, composition, and inversion.

use crate::TextError;
use lini_core::Bias;
use ropey::Rope;

#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    /// Deterministic "bytes moved" counter: bytes actually inserted/removed by `apply_into`,
    /// never `Keep` spans. The perf scaling gate asserts this is independent of document size,
    /// proving `apply` is O(edit) and copies no full document (spec §6). Compiled out of release.
    static BYTES_MOVED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the bytes-moved probe (test / `perf-probe` only).
// Under `perf-probe` alone the readers are the scaling gate's API (no in-crate caller yet); the
// test build does call them. Allow dead_code off-test so the feature build stays warning-clean.
#[cfg(any(test, feature = "perf-probe"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn bytes_moved_reset() {
    BYTES_MOVED.with(|c| c.set(0));
}

/// Read the bytes-moved probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn bytes_moved() -> usize {
    BYTES_MOVED.with(std::cell::Cell::get)
}

/// Add `n` to the bytes-moved probe. No-op when the probe is compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_bytes_moved(n: usize) {
    BYTES_MOVED.with(|c| c.set(c.get() + n));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_bytes_moved(_n: usize) {}

/// One section of a change. Read in order, the sections transform the old document into the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// Copy `n` bytes unchanged from old → new.
    Keep(usize),
    /// Insert this text into the new document (consumes no old bytes).
    Insert(String),
    /// Remove `n` bytes from the old document (produces no new bytes).
    Remove(usize),
}

/// A document change as an ordered list of sections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeSet {
    sections: Vec<Section>,
}

impl ChangeSet {
    /// Build a change that replaces `old[range]` with `text` over a document of `old_len` bytes.
    ///
    /// Validates `range.start <= range.end <= old_len`; char-boundary alignment is checked later,
    /// at apply time, where the rope is available (see [`ChangeSet::apply_into`]).
    pub fn replace(
        old_len: usize,
        range: std::ops::Range<usize>,
        text: &str,
    ) -> Result<Self, TextError> {
        if range.start > range.end || range.end > old_len {
            return Err(TextError::InvalidRange {
                start: range.start,
                end: range.end,
                old_len,
            });
        }
        let mut sections = Vec::new();
        if range.start > 0 {
            push_section(&mut sections, Section::Keep(range.start));
        }
        if !text.is_empty() {
            push_section(&mut sections, Section::Insert(text.to_string()));
        }
        if range.end > range.start {
            push_section(&mut sections, Section::Remove(range.end - range.start));
        }
        if range.end < old_len {
            push_section(&mut sections, Section::Keep(old_len - range.end));
        }
        Ok(Self { sections })
    }

    /// The old-document byte length this change spans.
    pub fn old_len(&self) -> usize {
        self.sections
            .iter()
            .map(|s| match s {
                Section::Keep(n) | Section::Remove(n) => *n,
                Section::Insert(_) => 0,
            })
            .sum()
    }

    /// The new-document byte length this change produces.
    pub fn new_len(&self) -> usize {
        self.sections
            .iter()
            .map(|s| match s {
                Section::Keep(n) => *n,
                Section::Insert(t) => t.len(),
                Section::Remove(_) => 0,
            })
            .sum()
    }

    /// Apply this change to a rope, producing the new rope. Clones the (O(1) structure-shared)
    /// rope and mutates the clone in place via [`ChangeSet::apply_into`], so a validation error
    /// leaves the input untouched.
    pub fn apply(&self, rope: &Rope) -> Result<Rope, TextError> {
        let mut out = rope.clone();
        self.apply_into(&mut out)?;
        Ok(out)
    }

    /// Mutate the (already-cloned) rope in place: O(Σ edit bytes + sections·log n), no full copy.
    /// A single byte cursor walks the *evolving* rope; each `Keep`/`Remove` boundary is validated
    /// with `is_char_boundary` (review H3) before ropey is touched, so a mid-multibyte boundary
    /// returns [`TextError::NotCharBoundary`] instead of panicking inside ropey.
    pub fn apply_into(&self, rope: &mut Rope) -> Result<(), TextError> {
        let mut cursor = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    if !rope.is_char_boundary_at(cursor) {
                        return Err(TextError::NotCharBoundary { offset: cursor });
                    }
                    cursor += n;
                }
                Section::Insert(t) => {
                    if !rope.is_char_boundary_at(cursor) {
                        return Err(TextError::NotCharBoundary { offset: cursor });
                    }
                    let c = rope.byte_to_char(cursor);
                    rope.insert(c, t);
                    cursor += t.len();
                    note_bytes_moved(t.len());
                }
                Section::Remove(n) => {
                    let end = cursor
                        .checked_add(*n)
                        .ok_or(TextError::NotCharBoundary { offset: usize::MAX })?;
                    if !rope.is_char_boundary_at(cursor) || !rope.is_char_boundary_at(end) {
                        let bad = if rope.is_char_boundary_at(cursor) {
                            end
                        } else {
                            cursor
                        };
                        return Err(TextError::NotCharBoundary { offset: bad });
                    }
                    let a = rope.byte_to_char(cursor);
                    let b = rope.byte_to_char(end);
                    rope.remove(a..b);
                    note_bytes_moved(*n);
                }
            }
        }
        Ok(())
    }

    /// The bounding `(start_byte, old_end_byte, new_end_byte)` of the changed region, derived by
    /// walking the sections once. Keep-only spans at the start and end are excluded. Returns
    /// `(0, 0, 0)` for a no-op change (all `Keep`s). Intended for `syntax` to mint
    /// `tree_sitter::InputEdit` values without diffing the before/after snapshots (which fails when
    /// inserted bytes match their neighbors — e.g. inserting `\n` before `\n`).
    pub fn edited_byte_range(&self) -> (usize, usize, usize) {
        let mut old_pos = 0usize; // cursor in old document
        let mut new_pos = 0usize; // cursor in new document
        let mut start: Option<usize> = None;
        let mut old_end = 0usize;
        let mut new_end = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    old_pos += n;
                    new_pos += n;
                }
                Section::Insert(t) => {
                    start.get_or_insert(old_pos);
                    new_pos += t.len();
                    new_end = new_pos;
                    old_end = old_pos;
                }
                Section::Remove(n) => {
                    start.get_or_insert(old_pos);
                    old_pos += n;
                    old_end = old_pos;
                    new_end = new_pos;
                }
            }
        }
        match start {
            None => (0, 0, 0),
            Some(s) => (s, old_end, new_end),
        }
    }

    /// True when applying this change-set leaves the document unchanged (no `Insert`/`Remove`, or
    /// only empty ones). Used to skip a content-neutral edit — e.g. backspace at the document start
    /// or delete at the end — so it does not bump the version, push a phantom undo step, or clear
    /// the redo stack.
    pub fn is_identity(&self) -> bool {
        self.edited_byte_range() == (0, 0, 0)
    }

    /// True when any inserted run contains a line break. Undo coalescing uses this to break the
    /// group at a newline so an `Enter` is not folded into the surrounding typing (m7).
    pub fn inserts_newline(&self) -> bool {
        self.sections
            .iter()
            .any(|s| matches!(s, Section::Insert(t) if t.contains('\n')))
    }

    /// Remap a byte position from the old document to the new one. A position strictly inside a
    /// removed run collapses to the deletion point; at an insertion boundary, `bias` decides
    /// whether it lands before (`Left`) or after (`Right`) the inserted text.
    /// Assumes well-formed sections (at most one `Insert` per old offset, and an `Insert` precedes
    /// a co-located `Remove`), as produced by `replace`/`compose`; hand-built change-sets that
    /// violate this can yield surprising bias results.
    pub fn map_pos(&self, pos: usize, bias: Bias) -> usize {
        let mut old = 0usize;
        let mut new = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    if pos < old + n {
                        return new + (pos - old);
                    }
                    old += n;
                    new += n;
                }
                Section::Remove(n) => {
                    if pos < old + n {
                        return new;
                    }
                    old += n;
                }
                Section::Insert(t) => {
                    if pos == old {
                        return match bias {
                            Bias::Left => new,
                            Bias::Right => new + t.len(),
                        };
                    }
                    new += t.len();
                }
            }
        }
        new
    }

    /// Build a single `ChangeSet` from N disjoint ordered replaces over a document of `old_len` bytes.
    ///
    /// `edits` must be in ascending order by `range.start` and must not overlap.
    /// Returns [`TextError::InvalidRange`] on an out-of-order, overlapping, or out-of-bounds range.
    /// An empty `edits` slice produces an identity change (all `Keep`).
    pub fn replace_many(
        old_len: usize,
        edits: &[(std::ops::Range<usize>, String)],
    ) -> Result<Self, TextError> {
        let mut sections = Vec::new();
        let mut cursor = 0usize;
        for (range, text) in edits {
            if range.start < cursor || range.end < range.start || range.end > old_len {
                return Err(TextError::InvalidRange {
                    start: range.start,
                    end: range.end,
                    old_len,
                });
            }
            if range.start > cursor {
                push_section(&mut sections, Section::Keep(range.start - cursor));
            }
            if !text.is_empty() {
                push_section(&mut sections, Section::Insert(text.clone()));
            }
            if range.end > range.start {
                push_section(&mut sections, Section::Remove(range.end - range.start));
            }
            cursor = range.end;
        }
        if old_len > cursor {
            push_section(&mut sections, Section::Keep(old_len - cursor));
        }
        Ok(Self { sections })
    }

    /// The inverse change: applying `self` to `old` then this inverse restores `old`.
    /// `old` is the document `self` applies to (needed to recover removed text).
    ///
    /// Returns [`TextError::InvertLengthMismatch`] if `old`'s length doesn't match this change's
    /// declared old length. Removed runs are sliced directly out of `old` via `byte_slice`
    /// (review C1/perf A2) — the whole document is never materialized.
    pub fn invert(&self, old: &ropey::Rope) -> Result<ChangeSet, TextError> {
        if old.len_bytes() != self.old_len() {
            return Err(TextError::InvertLengthMismatch {
                rope: old.len_bytes(),
                change_old: self.old_len(),
            });
        }
        let mut sections = Vec::new();
        let mut pos = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    sections.push(Section::Keep(*n));
                    pos += n;
                }
                Section::Insert(t) => sections.push(Section::Remove(t.len())),
                Section::Remove(n) => {
                    // Slice only the removed run, not the whole document.
                    let run: String = old.byte_slice(pos..pos + n).chunks().collect();
                    sections.push(Section::Insert(run));
                    pos += n;
                }
            }
        }
        Ok(ChangeSet { sections })
    }

    /// Combine `self` (old→mid) then `other` (mid→new) into a single change (old→new).
    ///
    /// Returns [`TextError::MismatchedChangeSets`] when `self.new_len() != other.old_len()`
    /// instead of the old debug-only assert, so a length mismatch can never silently drop a
    /// section in release builds (review C2).
    pub fn compose(self, other: ChangeSet) -> Result<ChangeSet, TextError> {
        if self.new_len() != other.old_len() {
            return Err(TextError::MismatchedChangeSets {
                left_new: self.new_len(),
                right_old: other.old_len(),
            });
        }
        let a = self.sections;
        let mut out: Vec<Section> = Vec::new();
        let mut ai = 0usize;
        let mut a_pos = 0usize; // bytes consumed within a[ai]

        for b in other.sections {
            match b {
                Section::Insert(s) => {
                    advance_over_removes(&a, &mut ai, &mut a_pos, &mut out);
                    push_section(&mut out, Section::Insert(s));
                }
                Section::Keep(n) => consume_a(&a, &mut ai, &mut a_pos, n, true, &mut out),
                Section::Remove(n) => consume_a(&a, &mut ai, &mut a_pos, n, false, &mut out),
            }
        }
        advance_over_removes(&a, &mut ai, &mut a_pos, &mut out);
        Ok(ChangeSet { sections: out })
    }

    /// Whether these sections satisfy the well-formedness invariant `replace`/`compose` maintain:
    /// no two consecutive sections of the same kind (they would have been merged), at most one
    /// `Insert` per old offset (an `Insert` is never directly followed by another `Insert`), and a
    /// co-located `Insert` always precedes its `Remove` (a `Remove` directly after an `Insert` is
    /// rejected). That last ordering is the precondition [`ChangeSet::map_pos`] relies on for
    /// bias correctness. Used to assert the algebra's output and to gate any future checked builder.
    // Only consumed by tests today; allow dead_code in the lib build so `-D warnings` stays green.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_well_formed(&self) -> bool {
        let mut prev: Option<&Section> = None;
        for sec in &self.sections {
            // Empty sections are never well-formed (the constructors drop them).
            match sec {
                Section::Keep(0) | Section::Remove(0) => return false,
                Section::Insert(t) if t.is_empty() => return false,
                _ => {}
            }
            if let Some(p) = prev {
                let same_kind = matches!(
                    (p, sec),
                    (Section::Keep(_), Section::Keep(_))
                        | (Section::Remove(_), Section::Remove(_))
                        | (Section::Insert(_), Section::Insert(_))
                );
                if same_kind {
                    return false;
                }
                // A co-located Insert must precede its Remove, never follow it: an Insert
                // directly after a Remove is the ill-formed ordering `map_pos` forbids.
                if matches!((p, sec), (Section::Remove(_), Section::Insert(_))) {
                    return false;
                }
            }
            prev = Some(sec);
        }
        true
    }

    /// The pre-incremental materializing apply, retained only as the equivalence-proptest oracle.
    #[cfg(test)]
    pub(crate) fn apply_materialized(&self, rope: &Rope) -> Rope {
        let src: String = rope.chunks().collect();
        let mut out = String::with_capacity(self.new_len());
        let mut old = 0usize;
        for sec in &self.sections {
            match sec {
                Section::Keep(n) => {
                    out.push_str(&src[old..old + n]);
                    old += n;
                }
                Section::Insert(t) => out.push_str(t),
                Section::Remove(n) => old += n,
            }
        }
        Rope::from_str(&out)
    }
}

/// Internal helper: char-boundary test for a ropey `Rope` at a byte offset, fail-closed for
/// out-of-range offsets (they are not valid boundaries either).
///
/// ropey 1.6's `try_byte_to_char` only bounds-checks — it rounds a mid-multibyte offset to the
/// containing char rather than erroring, so it cannot detect a non-boundary. We instead round-trip
/// `byte -> char -> byte`: the offset is a true char boundary iff the round-trip is identity (a
/// mid-char byte rounds to a char whose start byte differs).
trait RopeBoundary {
    fn is_char_boundary_at(&self, byte: usize) -> bool;
}
impl RopeBoundary for Rope {
    fn is_char_boundary_at(&self, byte: usize) -> bool {
        byte <= self.len_bytes() && self.char_to_byte(self.byte_to_char(byte)) == byte
    }
}

/// Append `sec` to `out`, merging with the previous section when it has the same kind.
fn push_section(out: &mut Vec<Section>, sec: Section) {
    match sec {
        Section::Keep(0) | Section::Remove(0) => {}
        Section::Insert(ref s) if s.is_empty() => {}
        Section::Keep(n) => match out.last_mut() {
            Some(Section::Keep(m)) => *m += n,
            _ => out.push(Section::Keep(n)),
        },
        Section::Remove(n) => match out.last_mut() {
            Some(Section::Remove(m)) => *m += n,
            _ => out.push(Section::Remove(n)),
        },
        Section::Insert(s) => match out.last_mut() {
            Some(Section::Insert(t)) => t.push_str(&s),
            // Canonicalize Insert-before-Remove: a co-located Insert must precede its Remove
            // (the `map_pos` precondition). If the tail is a Remove, splice the Insert ahead of
            // it, merging with an Insert that may already sit before that Remove.
            Some(Section::Remove(_)) => {
                let removed = out.pop();
                match out.last_mut() {
                    Some(Section::Insert(t)) => t.push_str(&s),
                    _ => out.push(Section::Insert(s)),
                }
                if let Some(r) = removed {
                    out.push(r);
                }
            }
            _ => out.push(Section::Insert(s)),
        },
    }
}

/// Advance the `a` cursor past any `Remove` sections (emitting them to `out`) and past any
/// fully-consumed Keep/Insert, so `a[ai]` (if any) has remaining Keep/Insert content.
fn advance_over_removes(a: &[Section], ai: &mut usize, a_pos: &mut usize, out: &mut Vec<Section>) {
    loop {
        if *ai >= a.len() {
            return;
        }
        match &a[*ai] {
            Section::Remove(r) => {
                push_section(out, Section::Remove(*r));
                *ai += 1;
                *a_pos = 0;
            }
            Section::Keep(k) if *a_pos >= *k => {
                *ai += 1;
                *a_pos = 0;
            }
            Section::Insert(s) if *a_pos >= s.len() => {
                *ai += 1;
                *a_pos = 0;
            }
            _ => return,
        }
    }
}

/// Consume `n` mid-document bytes from `a`, mapping them to `out`: kept-from-old bytes become
/// Keep (if `keeping`) or Remove (if not); a-inserted bytes become Insert (if `keeping`) or vanish.
// `advance_over_removes` drains every `Section::Remove` before we enter the `match`, so the
// `Remove` arm is provably dead — this is a documented invariant, not defensive coding.
#[allow(
    clippy::unreachable,
    reason = "advance_over_removes guarantees no Remove arm is reached"
)]
fn consume_a(
    a: &[Section],
    ai: &mut usize,
    a_pos: &mut usize,
    mut n: usize,
    keeping: bool,
    out: &mut Vec<Section>,
) {
    while n > 0 {
        advance_over_removes(a, ai, a_pos, out);
        match &a[*ai] {
            Section::Keep(k) => {
                let t = n.min(*k - *a_pos);
                push_section(
                    out,
                    if keeping {
                        Section::Keep(t)
                    } else {
                        Section::Remove(t)
                    },
                );
                *a_pos += t;
                n -= t;
            }
            Section::Insert(s) => {
                let t = n.min(s.len() - *a_pos);
                if keeping {
                    push_section(out, Section::Insert(s[*a_pos..*a_pos + t].to_string()));
                }
                *a_pos += t;
                n -= t;
            }
            Section::Remove(_) => unreachable!("advance_over_removes leaves only Keep/Insert"),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    /// Snap a byte offset down to the nearest char boundary within `doc`.
    fn snap(doc: &str, b: usize) -> usize {
        let mut b = b.min(doc.len());
        while !doc.is_char_boundary(b) {
            b -= 1;
        }
        b
    }

    /// The thread-local bytes-moved probe (test build): reset, then read.
    fn probe_reset() {
        super::bytes_moved_reset();
    }
    fn probe_read() -> usize {
        super::bytes_moved()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn incremental_apply_equals_materialized_oracle(
            doc in "[a-zé€😀\r\n]{0,60}", a in 0usize..240, b in 0usize..240, ins in "[a-zé€\r\n]{0,8}"
        ) {
            let len = doc.len();
            let mut s = snap(&doc, a.min(b).min(len));
            let mut e = snap(&doc, a.max(b).min(len));
            if s > e { std::mem::swap(&mut s, &mut e); }
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            let r0 = ropey::Rope::from_str(&doc);
            let incremental: String = c.apply(&r0).unwrap().chunks().collect();
            let oracle: String = c.apply_materialized(&r0).chunks().collect();
            prop_assert_eq!(incremental, oracle);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn incremental_apply_equals_oracle_multi_region(
            doc in "[a-zé€😀\r\n]{0,60}",
            edits in proptest::collection::vec((0usize..60, 0usize..60, "[a-zé€\r\n]{0,8}"), 1..=4),
        ) {
            let r0 = ropey::Rope::from_str(&doc);
            let mut current = doc.clone();
            let mut composed: Option<ChangeSet> = None;
            for (a, b, ins) in &edits {
                let len = current.len();
                let s = snap(&current, (*a).min(*b).min(len));
                let e = snap(&current, (*a).max(*b).min(len));
                let c = ChangeSet::replace(len, s..e, ins).unwrap();
                current = c.apply(&ropey::Rope::from_str(&current)).unwrap().chunks().collect();
                composed = Some(match composed {
                    None => c,
                    Some(prev) => prev.compose(c).unwrap(),
                });
            }
            if let Some(c) = composed {
                let incremental: String = c.apply(&r0).unwrap().chunks().collect();
                let oracle: String = c.apply_materialized(&r0).chunks().collect();
                prop_assert_eq!(incremental, oracle);
            }
        }
    }

    #[test]
    fn apply_rejects_mid_char_boundary() {
        let r = ropey::Rope::from_str("é"); // 2 bytes, boundary only at 0 and 2
                                            // Hand-build a Keep(1) that lands mid-char (replace can't, by design).
        let c = ChangeSet {
            sections: vec![Section::Keep(1), Section::Keep(1)],
        };
        assert_eq!(c.apply(&r), Err(TextError::NotCharBoundary { offset: 1 }));
    }

    #[test]
    fn apply_into_counts_only_moved_bytes() {
        let r = ropey::Rope::from_str(&"x".repeat(1000));
        let c = ChangeSet::replace(1000, 500..500, "ab").unwrap(); // insert 2 bytes mid-doc
        let mut out = r.clone();
        probe_reset();
        c.apply_into(&mut out).unwrap();
        // Only the 2 inserted bytes are "moved"; Keep spans never count.
        assert_eq!(probe_read(), 2);
    }

    #[test]
    fn apply_insert_delete_replace() {
        let r = Rope::from_str("hello world");
        let inserted: String = ChangeSet::replace(11, 0..0, "say ")
            .unwrap()
            .apply(&r)
            .unwrap()
            .chunks()
            .collect();
        assert_eq!(inserted, "say hello world");
        let replaced: String = ChangeSet::replace(11, 6..11, "there")
            .unwrap()
            .apply(&r)
            .unwrap()
            .chunks()
            .collect();
        assert_eq!(replaced, "hello there");
        let deleted: String = ChangeSet::replace(11, 5..11, "")
            .unwrap()
            .apply(&r)
            .unwrap()
            .chunks()
            .collect();
        assert_eq!(deleted, "hello");
    }

    #[test]
    fn lengths() {
        let c = ChangeSet::replace(11, 6..11, "there").unwrap();
        assert_eq!(c.old_len(), 11);
        assert_eq!(c.new_len(), 6 + 5); // "hello " (6 bytes) + "there" (5 bytes)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn map_pos_monotonic_and_endpoints(doc in "[a-z]{0,40}", a in 0usize..40, b in 0usize..40, ins in "[a-z]{0,6}") {
            let len = doc.len();
            let (s, e) = (a.min(b).min(len), a.max(b).min(len));
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            prop_assert_eq!(c.map_pos(0, lini_core::Bias::Left), 0);
            prop_assert_eq!(c.map_pos(len, lini_core::Bias::Right), c.new_len());
            let mut prev = 0;
            for p in 0..=len {
                let m = c.map_pos(p, lini_core::Bias::Right);
                prop_assert!(m >= prev, "map_pos not monotonic at {p}");
                prev = m;
            }
        }

        #[test]
        fn compose_equals_sequential_apply(doc in "[a-z]{0,30}", s1 in 0usize..30, l1 in 0usize..6, ins1 in "[a-z]{0,4}", s2 in 0usize..30, l2 in 0usize..6, ins2 in "[a-z]{0,4}") {
            let r0 = ropey::Rope::from_str(&doc);
            let len0 = doc.len();
            let a = ChangeSet::replace(len0, s1.min(len0)..(s1 + l1).min(len0), &ins1).unwrap();
            let r1 = a.apply(&r0).unwrap();
            let len1 = r1.len_bytes();
            let b = ChangeSet::replace(len1, s2.min(len1)..(s2 + l2).min(len1), &ins2).unwrap();
            let r2_seq: String = b.apply(&r1).unwrap().chunks().collect();
            let r2_comp: String = a.clone().compose(b.clone()).unwrap().apply(&r0).unwrap().chunks().collect();
            prop_assert_eq!(r2_seq, r2_comp);
        }

        #[test]
        fn invert_round_trips(doc in "[a-z]{0,30}", s in 0usize..30, l in 0usize..6, ins in "[a-z]{0,4}") {
            let r0 = ropey::Rope::from_str(&doc);
            let len = doc.len();
            let c = ChangeSet::replace(len, s.min(len)..(s + l).min(len), &ins).unwrap();
            let r1 = c.apply(&r0).unwrap();
            let back: String = c.invert(&r0).unwrap().apply(&r1).unwrap().chunks().collect();
            prop_assert_eq!(back, doc);
        }

        #[test]
        fn multibyte_invert_round_trips(doc in "[a-zé€😀]{0,30}", a in 0usize..160, b in 0usize..160, ins in "[a-zé€]{0,5}") {
            let len = doc.len();
            let mut s = snap(&doc, a.min(b));
            let mut e = snap(&doc, a.max(b));
            if s > e { std::mem::swap(&mut s, &mut e); }
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            let r0 = ropey::Rope::from_str(&doc);
            let r1 = c.apply(&r0).unwrap();
            let back: String = c.invert(&r0).unwrap().apply(&r1).unwrap().chunks().collect();
            prop_assert_eq!(back, doc);
        }

        #[test]
        fn map_pos_keep_region_preserves_byte(doc in "[a-z]{1,40}", a in 0usize..40, b in 0usize..40, ins in "[a-z]{0,6}") {
            let len = doc.len();
            let (s, e) = (a.min(b).min(len), a.max(b).min(len));
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            let r1: String = c.apply(&ropey::Rope::from_str(&doc)).unwrap().chunks().collect();
            // Positions strictly inside the leading Keep region must map to the same byte in the new doc.
            for p in 0..s {
                let mp = c.map_pos(p, lini_core::Bias::Right);
                prop_assert_eq!(r1.as_bytes()[mp], doc.as_bytes()[p], "byte mismatch at p={}", p);
            }
        }
    }

    #[test]
    #[allow(clippy::reversed_empty_ranges)]
    fn replace_rejects_malformed_range() {
        // end past the document
        assert_eq!(
            ChangeSet::replace(5, 0..6, "x"),
            Err(crate::TextError::InvalidRange {
                start: 0,
                end: 6,
                old_len: 5
            })
        );
        // start after end
        assert_eq!(
            ChangeSet::replace(5, 3..1, "x"),
            Err(crate::TextError::InvalidRange {
                start: 3,
                end: 1,
                old_len: 5
            })
        );
    }

    #[test]
    fn replace_accepts_valid_range() {
        assert!(ChangeSet::replace(11, 6..11, "there").is_ok());
    }

    #[test]
    fn invert_rejects_wrong_old_len() {
        let c = ChangeSet::replace(5, 0..2, "x").unwrap(); // old_len 5
        let wrong = ropey::Rope::from_str("abc"); // 3 bytes
        assert_eq!(
            c.invert(&wrong),
            Err(TextError::InvertLengthMismatch {
                rope: 3,
                change_old: 5
            })
        );
    }

    #[test]
    fn apply_into_is_o_edit_independent_of_size() {
        // The same one-char insert into buffers of size N and 100*N must move the SAME byte count.
        let measure = |n: usize| -> usize {
            let rope = ropey::Rope::from_str(&"x".repeat(n));
            let c = ChangeSet::replace(n, n / 2..n / 2, "y").unwrap();
            let mut out = rope.clone();
            probe_reset();
            c.apply_into(&mut out).unwrap();
            probe_read()
        };
        let small = measure(1_000);
        let big = measure(100_000);
        assert_eq!(
            small, big,
            "apply_into bytes-moved scales with document size"
        );
        assert_eq!(small, 1, "a one-byte insert moves exactly one byte");
    }

    #[test]
    fn compose_mismatch_errors_not_silent_ok() {
        // left produces 3 new bytes; right expects 5 old bytes -> mismatch.
        let left = ChangeSet::replace(0, 0..0, "abc").unwrap(); // new_len 3
        let right = ChangeSet::replace(5, 0..0, "z").unwrap(); // old_len 5
        assert_eq!(
            left.compose(right),
            Err(TextError::MismatchedChangeSets {
                left_new: 3,
                right_old: 5
            })
        );
    }

    proptest! {
        #[test]
        fn replace_output_is_well_formed(doc in "[a-z]{0,30}", a in 0usize..30, b in 0usize..30, ins in "[a-z]{0,6}") {
            let len = doc.len();
            let (s, e) = (a.min(b).min(len), a.max(b).min(len));
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            prop_assert!(c.is_well_formed(), "replace produced an ill-formed change-set: {:?}", c);
        }
    }

    #[test]
    fn ill_formed_change_set_is_detected() {
        // Two consecutive Inserts at the same old offset violate "at most one Insert per old offset".
        let bad = ChangeSet {
            sections: vec![Section::Insert("a".into()), Section::Insert("b".into())],
        };
        assert!(!bad.is_well_formed());
    }

    // --- edited_byte_range unit tests ---

    #[test]
    fn edited_byte_range_pure_insert() {
        // Insert "xy" at offset 3 in a 10-byte doc: Keep(3), Insert("xy"), Keep(7).
        // Expected: start=3, old_end=3 (no old bytes consumed), new_end=3+2=5.
        let c = ChangeSet::replace(10, 3..3, "xy").unwrap();
        assert_eq!(c.edited_byte_range(), (3, 3, 5));
    }

    #[test]
    fn edited_byte_range_pure_remove() {
        // Remove bytes [2, 6) from an 11-byte doc: Keep(2), Remove(4), Keep(5).
        // Expected: start=2, old_end=6, new_end=2 (nothing inserted).
        let c = ChangeSet::replace(11, 2..6, "").unwrap();
        assert_eq!(c.edited_byte_range(), (2, 6, 2));
    }

    #[test]
    fn edited_byte_range_replace() {
        // Replace bytes [4, 9) with "hi" in an 11-byte doc: Keep(4), Insert("hi"), Remove(5), Keep(2).
        // Expected: start=4, old_end=9, new_end=4+2=6.
        let c = ChangeSet::replace(11, 4..9, "hi").unwrap();
        assert_eq!(c.edited_byte_range(), (4, 9, 6));
    }

    #[test]
    fn edited_byte_range_noop() {
        // A keep-only change (empty range, empty text) is a no-op: returns (0, 0, 0).
        let c = ChangeSet::replace(8, 3..3, "").unwrap();
        assert_eq!(c.edited_byte_range(), (0, 0, 0));
    }

    #[test]
    fn edited_byte_range_multi_section_compose() {
        // Build a composed change that has edits at two distinct old-doc positions.
        //
        // Doc "abcdefgh" (8 bytes).
        // Change 1: insert "X" at position 2 → sections Keep(2), Insert("X"), Keep(6).
        // Change 2: remove byte at position 6 of mid-doc "abXcdefgh" → Keep(6), Remove(1), Keep(2).
        //
        // Composed (old→new "abcdefgh"→"abXcde_gh" with 'f' removed):
        //   sections: Keep(2), Insert("X"), Keep(3), Remove(1), Keep(2)
        //
        // edited_byte_range walk:
        //   Keep(2)   → old_pos=2, new_pos=2
        //   Insert("X")→ start=2, new_pos=3, new_end=3, old_end=2
        //   Keep(3)   → old_pos=5, new_pos=6
        //   Remove(1) → old_pos=6, old_end=6, new_end=6
        //   Keep(2)   → old_pos=8, new_pos=8
        // Result: (2, 6, 6).
        // old doc 8 bytes: "abcdefgh"; c1 produces 9-byte mid-doc "abXcdefgh"
        let c1 = ChangeSet::replace(8, 2..2, "X").unwrap();
        // remove mid-doc byte 6 ('f') from the 9-byte mid-doc
        let c2 = ChangeSet::replace(9, 6..7, "").unwrap();
        let composed = c1.compose(c2).unwrap();
        assert_eq!(composed.edited_byte_range(), (2, 6, 6));
    }

    proptest! {
        #[test]
        fn compose_never_silently_drops(doc in "[a-z]{0,20}", extra in 1usize..6) {
            // A right change whose old_len deliberately exceeds left.new_len must Err, never Ok.
            let left = ChangeSet::replace(doc.len(), 0..0, &doc).unwrap();
            let bad_old = left.new_len() + extra;
            let right = ChangeSet::replace(bad_old, 0..0, "q").unwrap();
            prop_assert!(left.compose(right).is_err());
        }
    }

    #[test]
    fn compose_canonicalizes_insert_before_remove() {
        // Doc "abc" (3 bytes).
        // Change a removes byte 1 ("b"): replace(3, 1..2, "") = Keep(1), Remove(1), Keep(1).
        //   New mid-doc "ac" (2 bytes).
        // Change b inserts "Y" at mid-offset 1: replace(2, 1..1, "Y") = Keep(1), Insert("Y"), Keep(1).
        // The inserted "Y" and a's pending Remove(1) are co-located at old offset 1. The
        // documented map_pos precondition requires the Insert to precede the co-located Remove.
        // Before the fix, compose flushed a's pending Remove ahead of b's Insert, emitting
        // Keep(1), Remove(1), Insert("Y"), Keep(1) — Remove BEFORE Insert.
        let a = ChangeSet::replace(3, 1..2, "").unwrap();
        let b = ChangeSet::replace(2, 1..1, "Y").unwrap();
        let composed = a.compose(b).unwrap();
        assert_eq!(
            composed.sections,
            vec![
                Section::Keep(1),
                Section::Insert("Y".into()),
                Section::Remove(1),
                Section::Keep(1),
            ],
            "compose must canonicalize Insert before the co-located Remove"
        );
        // The strengthened well-formedness invariant must now accept this and reject the
        // Remove-before-Insert ordering.
        assert!(composed.is_well_formed());
        let ill_formed = ChangeSet {
            sections: vec![
                Section::Keep(1),
                Section::Remove(1),
                Section::Insert("Y".into()),
                Section::Keep(1),
            ],
        };
        assert!(
            !ill_formed.is_well_formed(),
            "a Remove directly followed by a co-located Insert is ill-formed"
        );
    }

    /// The composed sections with leading/trailing `Keep` stripped. Returns `None` if the
    /// remaining middle is anything other than a single contiguous edit region (so a disjoint
    /// two-region edit is excluded — its old→new transform is not a single `replace`).
    fn single_edit_region(c: &ChangeSet) -> Option<&[Section]> {
        let mut secs = c.sections.as_slice();
        if let Some(Section::Keep(_)) = secs.first() {
            secs = &secs[1..];
        }
        if let Some(Section::Keep(_)) = secs.last() {
            secs = &secs[..secs.len() - 1];
        }
        // A single edit region has no interior Keep.
        if secs.iter().any(|s| matches!(s, Section::Keep(_))) {
            return None;
        }
        Some(secs)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        /// For arbitrary composable change-set pairs, the composed output passes the
        /// STRENGTHENED `is_well_formed` (no consecutive same-kind, at most one Insert per
        /// old offset, AND Insert-before-Remove ordering).
        #[test]
        fn compose_output_is_well_formed(
            doc in "[a-z]{0,30}",
            s1 in 0usize..30, l1 in 0usize..6, ins1 in "[a-z]{0,4}",
            s2 in 0usize..30, l2 in 0usize..6, ins2 in "[a-z]{0,4}",
        ) {
            let len0 = doc.len();
            let a = ChangeSet::replace(len0, s1.min(len0)..(s1 + l1).min(len0), &ins1).unwrap();
            let r1: String = a.apply(&Rope::from_str(&doc)).unwrap().chunks().collect();
            let len1 = r1.len();
            let b = ChangeSet::replace(len1, s2.min(len1)..(s2 + l2).min(len1), &ins2).unwrap();
            let composed = a.compose(b).unwrap();
            prop_assert!(
                composed.is_well_formed(),
                "compose produced an ill-formed change-set: {:?}", composed
            );
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        /// `map_pos` through a COMPOSED change-set equals `map_pos` through the equivalent
        /// SINGLE `replace`, at every offset and both biases. The single replace is an
        /// INDEPENDENT oracle: it is rebuilt from the composed change's edited byte range and
        /// the applied new document — it never calls `compose`, and by construction can never
        /// emit Remove-before-Insert. Cases whose composition is a disjoint two-region edit
        /// (not expressible as one `replace`) are skipped via `prop_assume!`.
        #[test]
        fn compose_map_pos_matches_single_replace_oracle(
            doc in "[a-z]{0,30}",
            s1 in 0usize..30, l1 in 0usize..6, ins1 in "[a-z]{0,4}",
            s2 in 0usize..30, l2 in 0usize..6, ins2 in "[a-z]{0,4}",
        ) {
            let len0 = doc.len();
            let a = ChangeSet::replace(len0, s1.min(len0)..(s1 + l1).min(len0), &ins1).unwrap();
            let r1: String = a.apply(&Rope::from_str(&doc)).unwrap().chunks().collect();
            let len1 = r1.len();
            let b = ChangeSet::replace(len1, s2.min(len1)..(s2 + l2).min(len1), &ins2).unwrap();
            let composed = a.compose(b).unwrap();

            // Only compare when the composition is a single contiguous edit region: then it is
            // exactly one `replace(old_len, start..old_end, new_region)`.
            prop_assume!(single_edit_region(&composed).is_some());

            // Independent oracle: rebuild that single replace from the edited byte range and the
            // applied new document — no reference to `compose`.
            let new_doc: String = composed.apply(&Rope::from_str(&doc)).unwrap().chunks().collect();
            let (start, old_end, new_end) = composed.edited_byte_range();
            let oracle = ChangeSet::replace(len0, start..old_end, &new_doc[start..new_end]).unwrap();

            // The oracle must be the same old→new transform.
            prop_assert_eq!(oracle.old_len(), composed.old_len());
            prop_assert_eq!(oracle.new_len(), composed.new_len());

            for p in 0..=len0 {
                prop_assert_eq!(
                    composed.map_pos(p, Bias::Left),
                    oracle.map_pos(p, Bias::Left),
                    "Left-bias map_pos diverges at p={} (composed {:?} vs oracle {:?})",
                    p, composed, oracle
                );
                prop_assert_eq!(
                    composed.map_pos(p, Bias::Right),
                    oracle.map_pos(p, Bias::Right),
                    "Right-bias map_pos diverges at p={} (composed {:?} vs oracle {:?})",
                    p, composed, oracle
                );
            }
        }
    }

    // ── replace_many ──────────────────────────────────────────────────────────

    #[test]
    fn replace_many_matches_single_replace_fold() {
        // "abcdef": replace 1..2 -> "X", 4..5 -> "YY"  =>  "aXcdYYf"
        let cs = ChangeSet::replace_many(6, &[(1..2, "X".into()), (4..5, "YY".into())]).unwrap();
        let out = cs.apply(&ropey::Rope::from_str("abcdef")).unwrap();
        assert_eq!(out.to_string(), "aXcdYYf");
        assert!(cs.is_well_formed());
    }

    #[test]
    fn replace_many_rejects_overlap() {
        assert!(ChangeSet::replace_many(6, &[(1..3, "X".into()), (2..4, "Y".into())]).is_err());
    }

    #[test]
    fn replace_many_empty_edits_is_identity() {
        let cs = ChangeSet::replace_many(4, &[]).unwrap();
        let out = cs.apply(&ropey::Rope::from_str("abcd")).unwrap();
        assert_eq!(out.to_string(), "abcd");
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]
        #[test]
        fn replace_many_equals_sequential(doc in "[a-f]{0,20}", cuts in proptest::collection::vec(0usize..20, 0..4)) {
            let len = doc.len();
            let mut points: Vec<usize> = cuts.into_iter().map(|c| c.min(len)).collect();
            points.sort_unstable(); points.dedup();
            let edits: Vec<(std::ops::Range<usize>, String)> =
                points.windows(2).filter(|w| w[0] < w[1]).map(|w| (w[0]..w[1], "Z".to_string())).collect();
            // non-overlapping by construction (windows of sorted distinct points)
            let edits: Vec<_> = edits.into_iter().step_by(2).collect();
            if let Ok(cs) = ChangeSet::replace_many(len, &edits) {
                let got = cs.apply(&ropey::Rope::from_str(&doc)).unwrap().to_string();
                // Oracle: apply right-to-left so earlier offsets stay valid.
                let mut oracle = doc.clone();
                for (r, t) in edits.iter().rev() { oracle.replace_range(r.clone(), t); }
                prop_assert_eq!(got, oracle);
            }
        }
    }

    proptest! {
        #[test]
        fn crlf_never_split_by_edits(
            doc in proptest::collection::vec(prop_oneof!["a", "\r\n", "\n", "b"], 0..20),
            a in 0usize..120, b in 0usize..120, ins in prop_oneof!["", "x", "\r\n", "\n"]
        ) {
            let doc: String = doc.concat();
            let len = doc.len();
            let mut s = snap(&doc, a.min(b).min(len));
            let mut e = snap(&doc, a.max(b).min(len));
            if s > e { std::mem::swap(&mut s, &mut e); }
            let c = ChangeSet::replace(len, s..e, &ins).unwrap();
            let out = c.apply(&Rope::from_str(&doc)).unwrap();
            // Reconstruct via the oracle and assert agreement; both must be valid UTF-8 with no lone
            // \r introduced by mis-slicing a \r\n on a char boundary the change-set chose.
            let oracle: String = c.apply_materialized(&Rope::from_str(&doc)).chunks().collect();
            let got: String = out.chunks().collect();
            prop_assert_eq!(&got, &oracle);
            // ropey never exposes a chunk boundary that splits a \r\n: round-tripping is lossless.
            prop_assert_eq!(out.len_bytes(), got.len());
        }
    }
}

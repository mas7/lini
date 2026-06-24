//! The text buffer (rope) and its read-only snapshot. The single edit chokepoint and the single
//! unit-conversion site.

use ropey::Rope;

/// An immutable, cheap (O(1)) clone of a buffer's text + version, safe to read off-thread.
#[derive(Clone)]
pub struct Snapshot {
    rope: ropey::Rope,
    version: u64,
}

impl Snapshot {
    /// The snapshot text as a `String`.
    pub fn text(&self) -> String {
        self.rope.chunks().collect()
    }

    /// Total length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// The buffer version this snapshot was taken at.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Number of lines.
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// The text of line `row` (including its trailing line break), zero-copy.
    pub fn line(&self, row: usize) -> crate::TextSlice<'_> {
        crate::rope_ops::line(&self.rope, row)
    }

    /// An iterator yielding the byte length of each line in document order. O(1) amortized per
    /// line (ropey's linear B-tree walk), making a full scan O(n) — not O(n·log n). The iterator
    /// includes the trailing newline byte(s) in each line's length, exactly as `line(row).len_bytes()`
    /// would, but without an O(log n) per-row descent.
    pub fn line_byte_lens(&self) -> impl Iterator<Item = usize> + '_ {
        self.rope.lines().map(|s| s.len_bytes())
    }

    /// The text of a byte range, zero-copy. `range` ends must be on char boundaries.
    pub fn byte_slice(&self, range: std::ops::Range<usize>) -> crate::TextSlice<'_> {
        crate::rope_ops::byte_slice(&self.rope, range)
    }

    /// The rope chunk containing `byte`, plus that chunk's start byte (total; clamps). The chunk is
    /// a borrowed `&str`; concatenating the chunks from 0 reconstructs the text. Feeds the
    /// tree-sitter chunked parse callback without materializing the whole document.
    pub fn chunk_at_byte(&self, byte: usize) -> (&str, usize) {
        crate::rope_ops::chunk_at_byte(&self.rope, byte)
    }

    /// Byte offset → char index (total; clamps). See [`crate::Buffer::byte_to_char`].
    pub fn byte_to_char(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_char(&self.rope, byte)
    }

    /// Char index → byte offset (total; clamps).
    pub fn char_to_byte(&self, ch: usize) -> usize {
        crate::rope_ops::char_to_byte(&self.rope, ch)
    }

    /// Byte offset → UTF-16 code-unit index (total; clamps).
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_utf16(&self.rope, byte)
    }

    /// UTF-16 code-unit index → byte offset (total; clamps).
    pub fn utf16_to_byte(&self, cu: usize) -> usize {
        crate::rope_ops::utf16_to_byte(&self.rope, cu)
    }

    /// Byte offset → row/col `Point` (total; clamps).
    pub fn byte_to_point(&self, byte: usize) -> lini_core::Point {
        crate::rope_ops::byte_to_point(&self.rope, byte)
    }

    /// `Point` → byte offset (total; clamps).
    pub fn point_to_byte(&self, p: lini_core::Point) -> usize {
        crate::rope_ops::point_to_byte(&self.rope, p)
    }

    /// Byte offset of the first byte on `row` (0-based line index).
    ///
    /// Equivalent to `point_to_byte(Point { row, col: 0 })` with an explicit clamp:
    /// if `row >= len_lines()`, returns `len_bytes()` (past-end — safe for range-clamping
    /// at call sites). O(log n) via the rope B-tree index.
    pub fn byte_offset_for_line(&self, row: usize) -> usize {
        if row >= self.len_lines() {
            return self.len_bytes();
        }
        self.point_to_byte(lini_core::Point { row, col: 0 })
    }

    /// Number of Unicode-scalar (char) indices.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }
}

/// An editable text buffer backed by a rope.
pub struct Buffer {
    rope: Rope,
    version: u64,
    selection: crate::Selection,
    history: crate::history::History,
}

impl Buffer {
    /// Create a buffer from a string slice.
    pub fn new(text: &str) -> Self {
        Self {
            rope: Rope::from_str(text),
            version: 0,
            selection: crate::Selection::cursor(0),
            history: crate::history::History::default(),
        }
    }

    /// Total length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Number of Unicode-scalar (char) indices.
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Byte offset → char index (total; clamps).
    pub fn byte_to_char(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_char(&self.rope, byte)
    }

    /// Char index → byte offset (total; clamps).
    pub fn char_to_byte(&self, ch: usize) -> usize {
        crate::rope_ops::char_to_byte(&self.rope, ch)
    }

    /// Byte offset → UTF-16 code-unit index (total; clamps).
    pub fn byte_to_utf16(&self, byte: usize) -> usize {
        crate::rope_ops::byte_to_utf16(&self.rope, byte)
    }

    /// UTF-16 code-unit index → byte offset (total; clamps).
    pub fn utf16_to_byte(&self, cu: usize) -> usize {
        crate::rope_ops::utf16_to_byte(&self.rope, cu)
    }

    /// Byte offset → row/col `Point` (total; clamps).
    pub fn byte_to_point(&self, byte: usize) -> lini_core::Point {
        crate::rope_ops::byte_to_point(&self.rope, byte)
    }

    /// `Point` → byte offset (total; clamps).
    pub fn point_to_byte(&self, p: lini_core::Point) -> usize {
        crate::rope_ops::point_to_byte(&self.rope, p)
    }

    /// Number of lines (a trailing newline yields a final empty line, per ropey semantics).
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// The whole buffer text as a `String`.
    pub fn text(&self) -> String {
        self.rope.chunks().collect::<String>()
    }

    /// The text of line `row` (including its trailing line break, per ropey), zero-copy.
    pub fn line(&self, row: usize) -> crate::TextSlice<'_> {
        crate::rope_ops::line(&self.rope, row)
    }

    /// The text of a byte range (a windowed read for rendering/search), zero-copy. `range` ends
    /// must be on char boundaries.
    pub fn byte_slice(&self, range: std::ops::Range<usize>) -> crate::TextSlice<'_> {
        crate::rope_ops::byte_slice(&self.rope, range)
    }

    /// The monotonic edit version.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Replace the selection.
    pub fn set_selection(&mut self, sel: crate::Selection) {
        self.selection = sel;
    }

    /// The current selection.
    pub fn selection(&self) -> &crate::Selection {
        &self.selection
    }

    /// A read-only reference to the underlying rope (crate-internal; used by `motion`).
    pub(crate) fn rope(&self) -> &ropey::Rope {
        &self.rope
    }

    /// Take a cheap, immutable snapshot for off-thread reads (parse/search). The live buffer keeps
    /// editing independently.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            rope: self.rope.clone(),
            version: self.version,
        }
    }

    /// Apply a transaction — the single edit chokepoint. Records an undo step when
    /// `tx.add_to_history`. Returns the applied change so external owners can remap. On any
    /// validation error the buffer is left completely untouched (atomic).
    pub fn apply(&mut self, tx: crate::Transaction) -> Result<crate::ChangeSet, crate::TextError> {
        let expected = self.rope.len_bytes();
        if tx.changes.old_len() != expected {
            return Err(crate::TextError::LengthMismatch {
                expected,
                got: tx.changes.old_len(),
            });
        }
        // Apply into a clone first: a NotCharBoundary error here leaves `self` untouched.
        let mut new_rope = self.rope.clone();
        tx.changes.apply_into(&mut new_rope)?;
        // The inverse is also fallible; compute it before committing any state.
        let inverse = if tx.add_to_history {
            Some(tx.changes.invert(&self.rope)?)
        } else {
            None
        };

        // All fallible work done — commit.
        let selection_before = self.selection.clone();
        self.rope = new_rope;
        self.selection = match &tx.selection {
            Some(s) => s.clone(),
            None => selection_before.map(&tx.changes),
        };
        self.version += 1;
        if let Some(inverse) = inverse {
            self.history.record(
                tx.changes.clone(),
                inverse,
                selection_before,
                self.selection.clone(),
                tx.origin,
            );
        }
        Ok(tx.changes)
    }

    /// The single rope-mutation path shared by `apply`, `undo`, and `redo`. Applies a change-set
    /// in place via `apply_into` (so the chokepoint invariant holds literally) and bumps the
    /// version. The change-sets stored in history are always well-formed, so this never errors in
    /// practice; on the impossible error it leaves the rope untouched and reports failure.
    fn set_rope_via(&mut self, change: &crate::ChangeSet, sel: crate::Selection) -> bool {
        let mut new_rope = self.rope.clone();
        if change.apply_into(&mut new_rope).is_err() {
            return false;
        }
        self.rope = new_rope;
        self.selection = sel;
        self.version += 1;
        true
    }

    /// Undo the most recent (coalesced) edit step. Returns `true` if something was undone.
    pub fn undo(&mut self) -> bool {
        match self.history.undo() {
            Some((inverse, sel)) => self.set_rope_via(&inverse, sel),
            None => false,
        }
    }

    /// Redo the most recently undone edit step. Returns `true` if something was redone.
    pub fn redo(&mut self) -> bool {
        match self.history.redo() {
            Some((forward, sel)) => self.set_rope_via(&forward, sel),
            None => false,
        }
    }
}

impl std::str::FromStr for Buffer {
    type Err = std::convert::Infallible;

    /// Create a buffer from a string slice.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::new(s))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn reads_basics() {
        let b = Buffer::new("héllo\nworld");
        assert_eq!(b.text(), "héllo\nworld");
        assert_eq!(b.len_bytes(), "héllo\nworld".len()); // é is 2 bytes
        assert_eq!(b.len_lines(), 2);
        assert_eq!(b.version(), 0);
    }

    #[test]
    fn apply_edits_and_maps_selection() {
        use crate::{Origin, Selection, Transaction};
        let mut b = Buffer::new("hello world");
        b.set_selection(Selection::cursor(11));
        let tx = Transaction::edit(b.len_bytes(), 0..0, "say ", Origin::Type).unwrap(); // insert at start
        let applied = b.apply(tx).unwrap();
        assert_eq!(b.text(), "say hello world");
        assert_eq!(b.selection().primary().head, 15); // 11 + 4
        assert_eq!(applied.new_len(), 15);
        assert_eq!(b.version(), 1);
    }

    #[test]
    fn apply_rejects_length_mismatch() {
        use crate::{Origin, Transaction};
        let mut b = Buffer::new("hello");
        let tx = Transaction::edit(99, 0..0, "x", Origin::Type).unwrap(); // wrong old_len
        assert!(b.apply(tx).is_err());
    }

    #[test]
    fn typing_coalesces_into_one_undo_step() {
        use crate::{Origin, Transaction};
        let mut b = Buffer::new("");
        b.apply(Transaction::edit(0, 0..0, "a", Origin::Type).unwrap())
            .unwrap();
        b.apply(Transaction::edit(1, 1..1, "b", Origin::Type).unwrap())
            .unwrap();
        assert_eq!(b.text(), "ab");
        assert!(b.undo());
        assert_eq!(b.text(), ""); // both typed chars undone in one step
        assert!(b.redo());
        assert_eq!(b.text(), "ab");
        assert!(b.undo());
        assert_eq!(b.text(), "");
        assert!(!b.undo()); // nothing left
    }

    #[test]
    fn distinct_origin_splits_undo_steps() {
        use crate::{Origin, Transaction};
        let mut b = Buffer::new("");
        b.apply(Transaction::edit(0, 0..0, "a", Origin::Type).unwrap())
            .unwrap();
        b.apply(Transaction::edit(1, 1..1, "X", Origin::Paste).unwrap())
            .unwrap();
        assert!(b.undo());
        assert_eq!(b.text(), "a"); // only the paste
        assert!(b.undo());
        assert_eq!(b.text(), ""); // then the type
    }

    #[test]
    fn caret_jump_splits_undo_steps() {
        // m7: two Type bursts in different regions must NOT coalesce — a caret jump between them
        // breaks the undo group, so each undoes separately (the old origin-only rule merged them).
        use crate::{Origin, Selection, Transaction};
        let mut b = Buffer::new("abcdef");
        b.set_selection(Selection::cursor(1));
        b.apply(Transaction::edit(6, 1..1, "X", Origin::Type).unwrap())
            .unwrap(); // "aXbcdef"
                       // Jump the caret to a different region, then type again.
        b.set_selection(Selection::cursor(5));
        b.apply(Transaction::edit(7, 5..5, "Y", Origin::Type).unwrap())
            .unwrap(); // "aXbcdYef"
        assert_eq!(b.text(), "aXbcdYef");
        assert!(b.undo());
        assert_eq!(
            b.text(),
            "aXbcdef",
            "first undo removes only the jumped (second) edit"
        );
        assert!(b.undo());
        assert_eq!(b.text(), "abcdef", "second undo removes the first edit");
    }

    #[test]
    fn newline_breaks_undo_coalescing() {
        // m7: an Enter starts a fresh undo group instead of folding into the surrounding typing.
        use crate::{Origin, Transaction};
        let mut b = Buffer::new("");
        b.apply(Transaction::edit(0, 0..0, "a", Origin::Type).unwrap())
            .unwrap();
        b.apply(Transaction::edit(1, 1..1, "\n", Origin::Type).unwrap())
            .unwrap();
        b.apply(Transaction::edit(2, 2..2, "b", Origin::Type).unwrap())
            .unwrap();
        assert_eq!(b.text(), "a\nb");
        assert!(b.undo());
        assert_eq!(
            b.text(),
            "a",
            "the newline starts a new group: the \\n and the 'b' after it undo together"
        );
        assert!(b.undo());
        assert_eq!(b.text(), "", "then the initial 'a' undoes on its own");
    }

    #[test]
    fn undo_restores_selection() {
        use crate::{Origin, Selection, Transaction};
        let mut b = Buffer::new("hello");
        b.set_selection(Selection::cursor(5));
        b.apply(Transaction::edit(5, 0..0, "X", Origin::Paste).unwrap())
            .unwrap(); // insert at 0
        assert_eq!(b.selection().primary().head, 6); // mapped past the insert
        b.undo();
        assert_eq!(b.text(), "hello");
        assert_eq!(b.selection().primary().head, 5); // restored to before
    }

    #[test]
    fn snapshot_is_independent_of_later_edits() {
        use crate::{Origin, Transaction};
        let mut b = Buffer::new("hello");
        let snap = b.snapshot();
        assert_eq!(snap.len_bytes(), 5);
        assert_eq!(snap.version(), 0);
        b.apply(Transaction::edit(5, 5..5, " world", Origin::Type).unwrap())
            .unwrap();
        // The snapshot is readable from another thread and unaffected by the later edit.
        let s = std::thread::spawn(move || snap.text()).join().unwrap();
        assert_eq!(s, "hello");
        assert_eq!(b.text(), "hello world");
        assert_eq!(b.version(), 1);
    }

    #[test]
    fn line_and_byte_slice_reads() {
        let b = Buffer::new("ab\ncd\nef");
        assert_eq!(b.line(1).to_string(), "cd\n");
        assert_eq!(b.byte_slice(3..5).to_string(), "cd");
        let snap = b.snapshot();
        assert_eq!(snap.len_lines(), 3);
        assert_eq!(snap.line(2).to_string(), "ef");
        assert_eq!(snap.byte_slice(0..2).to_string(), "ab");
    }

    #[test]
    fn apply_with_explicit_selection_overrides_mapping() {
        use crate::{Origin, Selection, Transaction};
        let mut b = Buffer::new("hello");
        let mut tx = Transaction::edit(5, 5..5, "!", Origin::Command).unwrap();
        tx.selection = Some(Selection::cursor(0)); // explicit selection wins over auto-mapping
        b.apply(tx).unwrap();
        assert_eq!(b.text(), "hello!");
        assert_eq!(b.selection().primary().head, 0);
    }

    proptest::proptest! {
        #[test]
        fn conversions_are_total_no_panic(doc in "[a-zé€😀\n]{0,40}", probe in 0usize..200) {
            let b = Buffer::new(&doc);
            // None of these may panic for any probe, in-range or far past the end.
            let _ = b.byte_to_char(probe);
            let _ = b.char_to_byte(probe);
            let _ = b.byte_to_utf16(probe);
            let _ = b.utf16_to_byte(probe);
            let _ = b.byte_to_point(probe);
            let p = lini_core::Point { row: probe, col: probe };
            let off = b.point_to_byte(p);
            // point_to_byte never points past the document.
            proptest::prop_assert!(off <= b.len_bytes());
        }
    }

    #[test]
    fn out_of_range_conversions_clamp_to_boundary() {
        let b = Buffer::new("héllo"); // 6 bytes, 5 chars
        assert_eq!(b.byte_to_char(999), b.len_chars()); // clamp byte -> len_chars
        assert_eq!(b.char_to_byte(999), b.len_bytes()); // clamp char -> len_bytes
                                                        // col past the line clamps to line end (line 0 is the whole doc, 6 bytes).
        let off = b.point_to_byte(lini_core::Point { row: 0, col: 999 });
        assert_eq!(off, b.len_bytes());
    }

    proptest::proptest! {
        #[test]
        fn byte_char_utf16_point_round_trip(doc in "[a-zé€😀\n]{0,60}") {
            let b = Buffer::new(&doc);
            for ci in 0..=b.len_chars() {
                let byte = b.char_to_byte(ci);
                proptest::prop_assert_eq!(b.byte_to_char(byte), ci);
                let u16 = b.byte_to_utf16(byte);
                proptest::prop_assert_eq!(b.utf16_to_byte(u16), byte);
                let p = b.byte_to_point(byte);
                proptest::prop_assert_eq!(b.point_to_byte(p), byte);
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn full_undo_restores_original(doc in "[a-z]{0,20}", inserts in proptest::collection::vec(("[a-z]{0,3}", 0usize..25), 0..6)) {
            use crate::{Origin, Transaction};
            let mut b = Buffer::new(&doc);
            for (ins, at) in &inserts {
                let len = b.len_bytes();
                let pos = (*at).min(len);
                // Origin::Command -> each is a distinct (non-coalesced) undo step.
                b.apply(Transaction::edit(len, pos..pos, ins, Origin::Command).unwrap()).unwrap();
            }
            while b.undo() {}
            proptest::prop_assert_eq!(b.text(), doc);
        }
    }

    #[test]
    fn apply_is_atomic_on_validation_error() {
        use crate::{ChangeSet, Origin, Transaction};
        let mut b = Buffer::new("é"); // 2 bytes
        let before = b.text();
        let before_version = b.version();
        // Hand-build a mid-char Keep that apply_into rejects; length still matches (2 bytes).
        let tx = Transaction {
            changes: ChangeSet::replace(2, 1..1, "x").unwrap(), // start=1 is mid-é -> NotCharBoundary at apply
            selection: None,
            origin: Origin::Command,
            add_to_history: true,
        };
        assert!(b.apply(tx).is_err());
        assert_eq!(b.text(), before); // untouched
        assert_eq!(b.version(), before_version); // version not bumped
    }

    #[test]
    fn undo_redo_route_through_apply_into() {
        use crate::{Origin, Transaction};
        // Behavioral pin: undo/redo via the private mutator yield the same results as before.
        let mut b = Buffer::new("hello");
        b.apply(Transaction::edit(5, 5..5, " world", Origin::Command).unwrap())
            .unwrap();
        assert_eq!(b.text(), "hello world");
        assert!(b.undo());
        assert_eq!(b.text(), "hello");
        assert!(b.redo());
        assert_eq!(b.text(), "hello world");
    }

    #[test]
    fn line_byte_lens_matches_per_line_byte_spans() {
        // Each line's length includes its trailing break; the lengths partition the document, so
        // their sum is always len_bytes(). Covers empty/single/trailing-newline/multibyte.
        let cases: &[(&str, &[usize])] = &[
            ("", &[0]),
            ("a", &[1]),
            ("a\n", &[2, 0]),
            ("a\nbb\n", &[2, 3, 0]),
            ("é€😀", &[9]),    // 2 + 3 + 4 bytes, single line
            ("é\n€", &[3, 3]), // "é\n" = 3, "€" = 3
        ];
        for &(doc, expected) in cases {
            let s = Buffer::new(doc).snapshot();
            let got: Vec<usize> = s.line_byte_lens().collect();
            assert_eq!(got, expected, "line_byte_lens mismatch for {doc:?}");
            assert_eq!(
                got.iter().sum::<usize>(),
                s.len_bytes(),
                "line byte lengths must sum to len_bytes for {doc:?}"
            );
        }
    }

    proptest::proptest! {
        #[test]
        fn snapshot_conversions_match_buffer(doc in "[a-zé€😀\n]{0,40}", probe in 0usize..120) {
            let b = Buffer::new(&doc);
            let s = b.snapshot();
            proptest::prop_assert_eq!(b.byte_to_char(probe), s.byte_to_char(probe));
            proptest::prop_assert_eq!(b.char_to_byte(probe), s.char_to_byte(probe));
            proptest::prop_assert_eq!(b.byte_to_utf16(probe), s.byte_to_utf16(probe));
            proptest::prop_assert_eq!(b.utf16_to_byte(probe), s.utf16_to_byte(probe));
            proptest::prop_assert_eq!(b.byte_to_point(probe), s.byte_to_point(probe));
            let p = lini_core::Point { row: probe, col: probe };
            proptest::prop_assert_eq!(b.point_to_byte(p), s.point_to_byte(p));
        }
    }

    #[test]
    fn chunk_at_byte_returns_chunk_and_start() {
        let b = Buffer::new("hello world");
        let snap = b.snapshot();
        let (chunk, start) = snap.chunk_at_byte(0);
        assert!(start == 0);
        assert!(chunk.starts_with("hello")); // a small doc is one chunk
                                             // The chunk at byte 6 contains byte 6, and start <= 6 < start + chunk.len().
        let (chunk6, start6) = snap.chunk_at_byte(6);
        assert!(start6 <= 6 && 6 < start6 + chunk6.len());
    }

    proptest::proptest! {
        #[test]
        fn chunks_concatenate_to_text_and_contain_their_byte(
            doc in "[a-zé€😀\n ]{0,400}", probe in 0usize..400
        ) {
            let b = Buffer::new(&doc);
            let snap = b.snapshot();
            // 1) Walking chunk-by-chunk from 0 reconstructs the whole text.
            let mut acc = String::new();
            let mut at = 0usize;
            while at < snap.len_bytes() {
                let (chunk, start) = snap.chunk_at_byte(at);
                proptest::prop_assert!(start <= at);
                acc.push_str(&chunk[at - start..]);
                at = start + chunk.len();
            }
            proptest::prop_assert_eq!(acc, doc.clone());
            // 2) For any in-range byte, the returned chunk contains it.
            if probe < snap.len_bytes() {
                let (chunk, start) = snap.chunk_at_byte(probe);
                proptest::prop_assert!(start <= probe && probe < start + chunk.len());
            }
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(1024))]
        #[test]
        fn redo_round_trips_multibyte(doc in "[a-zé€😀]{0,20}", inserts in proptest::collection::vec(("[a-zé€]{0,3}", 0usize..200), 0..6)) {
            use crate::{Origin, Transaction};
            let mut b = Buffer::new(&doc);
            let mut snaps = vec![b.text()];
            for (ins, at) in &inserts {
                let len = b.len_bytes();
                // snap `at` to a char boundary in the current buffer text.
                let txt = b.text();
                let mut pos = (*at).min(len);
                while !txt.is_char_boundary(pos) { pos -= 1; }
                b.apply(Transaction::edit(len, pos..pos, ins, Origin::Command).unwrap()).unwrap();
                snaps.push(b.text());
            }
            // Undo all the way, then redo all the way; each redo restores the recorded snapshot.
            while b.undo() {}
            proptest::prop_assert_eq!(b.text(), snaps[0].clone());
            let mut i = 1;
            while b.redo() {
                proptest::prop_assert_eq!(b.text(), snaps[i].clone());
                i += 1;
            }
        }
    }

    #[test]
    fn textslice_is_zero_copy_and_displays() {
        let b = Buffer::new("ab\ncd\nef");
        let line = b.line(1);
        assert_eq!(line.to_string(), "cd\n");
        assert_eq!(line.len_bytes(), 3);
        let slice = b.byte_slice(3..5);
        assert_eq!(slice.to_string(), "cd");
        // chunks() yields borrowed &str without allocating a String.
        let joined: String = slice.chunks().collect();
        assert_eq!(joined, "cd");
        // Same surface on Snapshot.
        let s = b.snapshot();
        assert_eq!(s.line(2).to_string(), "ef");
        assert_eq!(s.byte_slice(0..2).to_string(), "ab");
    }

    #[test]
    fn byte_offset_for_line_zero_is_zero() {
        let s = Buffer::new("hello\nworld\n").snapshot();
        assert_eq!(s.byte_offset_for_line(0), 0);
    }

    #[test]
    fn byte_offset_for_line_second_line() {
        // "hello\n" is 6 bytes; line 1 starts at byte 6.
        let s = Buffer::new("hello\nworld\n").snapshot();
        assert_eq!(s.byte_offset_for_line(1), 6);
    }

    #[test]
    fn byte_offset_for_line_clamps_past_end() {
        let s = Buffer::new("hello\nworld\n").snapshot();
        // row 99 is past all lines → clamps to len_bytes().
        assert_eq!(s.byte_offset_for_line(99), s.len_bytes());
    }

    #[test]
    fn byte_offset_for_line_empty_doc() {
        let s = Buffer::new("").snapshot();
        assert_eq!(s.byte_offset_for_line(0), 0);
    }

    #[test]
    fn byte_offset_for_line_multibyte_lines() {
        // "café\n" = 6 bytes (c a f é[2 bytes] \n). Line 1 starts at byte 6.
        let s = Buffer::new("café\nworld\n").snapshot();
        assert_eq!(s.byte_offset_for_line(1), 6);
    }
}

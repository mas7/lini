//! Undo/redo history with origin coalescing (consecutive `Type` edits become one step).
//! A time-window refinement is deferred; coalescing is purely origin-based for determinism.

use crate::{ChangeSet, Origin, Selection};

/// Maximum retained undo entries. Bounds memory on a long editing session; the
/// oldest entry is dropped once the cap is reached (redo is unaffected). 10k
/// distinct undo steps is far beyond any realistic single session, so dropping
/// the oldest is invisible in practice while guaranteeing the stack cannot grow
/// without bound.
pub(crate) const MAX_UNDO_ENTRIES: usize = 10_000;

/// One (possibly coalesced) history step, symmetric so undo and redo are both O(1) applies.
struct Entry {
    inverse: ChangeSet,
    forward: ChangeSet,
    selection_before: Selection,
    selection_after: Selection,
    origin: Origin,
}

/// Undo/redo stacks. Consecutive `Type` edits coalesce into one entry.
#[derive(Default)]
pub(crate) struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

impl History {
    /// Record a just-applied edit (its forward change, its inverse, and the bracketing selections).
    pub(crate) fn record(
        &mut self,
        forward: ChangeSet,
        inverse: ChangeSet,
        selection_before: Selection,
        selection_after: Selection,
        origin: Origin,
    ) {
        self.redo.clear();
        // Coalesce consecutive interactive typing into one undo step, but only a *continuous* run
        // (spec §4.5, m7): break the seam when the caret jumped between edits (two Type bursts in
        // different regions must undo separately) or when this edit inserts a newline (Enter starts
        // a fresh group rather than folding into the surrounding word).
        let coalesce = matches!(origin, Origin::Type)
            && !forward.inserts_newline()
            && self
                .undo
                .last()
                .map(|e| {
                    matches!(e.origin, Origin::Type)
                        && e.selection_after.primary().head == selection_before.primary().head
                })
                .unwrap_or(false);
        if coalesce {
            if let Some(prev) = self.undo.pop() {
                // On well-formed history these always compose; if they ever didn't, declining to
                // coalesce keeps undo correct rather than corrupting it. (?-unreachable in practice.)
                match (
                    inverse.clone().compose(prev.inverse.clone()),
                    prev.forward.clone().compose(forward.clone()),
                ) {
                    (Ok(new_inverse), Ok(new_forward)) => {
                        self.undo.push(Entry {
                            inverse: new_inverse,
                            forward: new_forward,
                            selection_before: prev.selection_before,
                            selection_after,
                            origin,
                        });
                        return;
                    }
                    _ => {
                        // Restore the popped entry and fall through to push standalone.
                        self.undo.push(prev);
                    }
                }
            }
        }
        self.undo.push(Entry {
            inverse,
            forward,
            selection_before,
            selection_after,
            origin,
        });
        // Bound the undo stack: drop the oldest entry once past the cap. Only the
        // standalone-push path can grow the stack (the coalesce path returns early
        // after replacing an entry), so this single check covers every growth site.
        if self.undo.len() > MAX_UNDO_ENTRIES {
            self.undo.remove(0);
        }
    }

    /// Pop the top undo step, stash it for redo, and return its (inverse change, selection to restore).
    pub(crate) fn undo(&mut self) -> Option<(ChangeSet, Selection)> {
        let entry = self.undo.pop()?;
        let out = (entry.inverse.clone(), entry.selection_before.clone());
        self.redo.push(entry);
        Some(out)
    }

    /// Pop the top redo step, stash it for undo, and return its (forward change, selection to restore).
    pub(crate) fn redo(&mut self) -> Option<(ChangeSet, Selection)> {
        let entry = self.redo.pop()?;
        let out = (entry.forward.clone(), entry.selection_after.clone());
        self.undo.push(entry);
        Some(out)
    }

    /// The number of recorded undo steps. Test-only window into the bounded stack.
    #[cfg(test)]
    pub(crate) fn undo_depth(&self) -> usize {
        self.undo.len()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    /// A trivial, self-consistent (forward, inverse) pair: insert `"x"` at offset 0
    /// of an empty document, and its inverse (delete that one byte). Distinct entries
    /// are guaranteed because we record with `Origin::Command`, which never coalesces.
    fn noop_change_pair() -> (ChangeSet, ChangeSet) {
        let forward = ChangeSet::replace(0, 0..0, "x").unwrap();
        let inverse = ChangeSet::replace(1, 0..1, "").unwrap();
        (forward, inverse)
    }

    #[test]
    fn undo_history_is_capped() {
        let mut h = History::default();
        for _ in 0..(MAX_UNDO_ENTRIES + 50) {
            let (fwd, inv) = noop_change_pair();
            // Origin::Command never coalesces, so each record pushes a fresh entry.
            h.record(
                fwd,
                inv,
                Selection::cursor(0),
                Selection::cursor(1),
                Origin::Command,
            );
        }
        assert_eq!(
            h.undo_depth(),
            MAX_UNDO_ENTRIES,
            "undo stack must be bounded at the cap"
        );
    }

    #[test]
    fn under_cap_keeps_every_entry() {
        let mut h = History::default();
        for _ in 0..10 {
            let (fwd, inv) = noop_change_pair();
            h.record(
                fwd,
                inv,
                Selection::cursor(0),
                Selection::cursor(1),
                Origin::Command,
            );
        }
        assert_eq!(h.undo_depth(), 10, "below the cap nothing is dropped");
    }
}

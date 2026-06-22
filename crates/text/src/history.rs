//! Undo/redo history with origin coalescing (consecutive `Type` edits become one step).
//! A time-window refinement is deferred; coalescing is purely origin-based for determinism.

use crate::{ChangeSet, Origin, Selection};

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
}

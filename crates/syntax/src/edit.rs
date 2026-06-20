//! Converts `lini-text` `ChangeSet` entries into `tree_sitter::InputEdit` values.
//!
//! Filled in task 8.

use lini_text::ChangeSet;
use lini_text::Snapshot;

/// Convert a single change from `change_set` applied to `before` (producing `after`) into the
/// corresponding `tree_sitter::InputEdit` values.
///
/// The byte offsets and row/column positions are derived from `before` via
/// `Snapshot::byte_to_point`, so they cannot drift from the tree's internal state.
pub fn input_edit_from_change(
    _change_set: &ChangeSet,
    _before: &Snapshot,
    _after: &Snapshot,
) -> Vec<tree_sitter::InputEdit> {
    // Populated in task 8.
    Vec::new()
}

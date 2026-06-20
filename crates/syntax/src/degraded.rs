//! Degraded-mode threshold: above a certain snapshot size, syntax highlighting is skipped to
//! avoid blocking the UI thread. Filled in task 10.

use lini_text::Snapshot;

/// Maximum byte size of a `Snapshot` for which syntax highlighting is attempted.
///
/// Documents larger than this threshold fall back to plain-text rendering.
const MAX_HIGHLIGHT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB

/// Return `true` if `snapshot` is small enough that syntax highlighting should be attempted.
pub fn should_highlight(snapshot: &Snapshot) -> bool {
    snapshot.len_bytes() <= MAX_HIGHLIGHT_BYTES
}

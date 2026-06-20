//! `lini-editor` — the GPU editor surface. See AGENTS.md for this crate's charter.
//!
//! Module map: `projection` (pure layout math, no gpui) · `document` (the `Document` state) ·
//! `element` (the custom GPUI `Element`) · `view` (`EditorView` + scroll) · `input` (keyboard).

pub mod projection;

mod document;
pub use document::Document;

// `EditorElement` is the custom GPUI `Element`. It is constructed by `EditorView::render` (task 6);
// until that caller lands, the inherent constructor + private draw helpers have no non-test caller,
// so the module carries a scoped `dead_code` allow with the task that removes it. The deterministic
// gate test in this module DOES exercise the full `request_layout → prepaint → paint` path.
#[allow(dead_code, reason = "EditorElement is constructed by EditorView in task 6")]
mod element;
#[cfg(any(test, feature = "perf-probe"))]
pub use element::{lines_shaped, lines_shaped_reset};

// Filled in by later tasks:
// mod view;      // task 6
// mod input;     // task 7
// mod hud;       // task 11

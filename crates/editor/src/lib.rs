//! `lini-editor` — the GPU editor surface. See AGENTS.md for this crate's charter.
//!
//! Module map: `projection` (pure layout math, no gpui) · `document` (the `Document` state) ·
//! `element` (the custom GPUI `Element`) · `view` (`EditorView` + scroll) · `input` (keyboard).

pub mod projection;

mod document;
pub use document::Document;

// `EditorElement` is the custom GPUI `Element`; constructed by `EditorView::render`.
mod element;
#[cfg(any(test, feature = "perf-probe"))]
pub use element::{lines_shaped, lines_shaped_reset};

mod view;
pub use view::{EditorView, ScrollState};

// Filled in by later tasks:
// mod input;     // task 7
// mod hud;       // task 11

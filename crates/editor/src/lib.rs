//! `lini-editor` — the GPU editor surface. See AGENTS.md for this crate's charter.
//!
//! Module map: `projection` (pure layout math, no gpui) · `document` (the `Document` state) ·
//! `element` (the custom GPUI `Element`) · `view` (`EditorView` + scroll) · `input` (keyboard).

pub mod projection;

mod document;
pub use document::Document;

// Filled in by later tasks:
// mod element;   // task 5
// mod view;      // task 6
// mod input;     // task 7
// mod hud;       // task 11

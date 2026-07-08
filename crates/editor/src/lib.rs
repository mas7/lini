//! `lini-editor` — the GPU editor surface. See AGENTS.md for this crate's charter.
//!
//! Module map: `projection` (pure layout math, no gpui) · `document` (the `Document` state) ·
//! `element` (the custom GPUI `Element`) · `view` (`EditorView` + scroll) · `input` (keyboard).

pub mod decoration_providers;
pub use decoration_providers::{
    hazard_decorations, link_decorations, occurrence_decorations, HAZARD_ID_BASE, HAZARD_ID_MAX,
    LINK_ID_BASE, LINK_ID_MAX, OCC_ID_BASE, OCC_ID_MAX,
};

pub mod diag;
pub mod projection;

mod gutter;
pub use gutter::{GutterLayout, LineNumberMode};

mod heights;
pub use heights::HeightMap;

mod viewmodel;
pub use viewmodel::{ViewModel, ViewPoint};

mod document;
pub use document::Document;

mod decorations;
pub use decorations::{
    decoration_spans_for_viewport, DecorationStyle, DecorationTable, ResolvedSpan,
};

mod syntax_state;
pub use syntax_state::{EditorSyntax, LineColorDigest};

// `EditorElement` is the custom GPUI `Element`; constructed by `EditorView::render`.
mod element;
#[cfg(any(test, feature = "perf-probe"))]
pub use element::{bytes_shaped, bytes_shaped_reset, lines_shaped, lines_shaped_reset};

mod view;
pub use view::{EditorView, ScrollState};

mod input;
pub use input::{
    bind_command, column_selection, copy_payload, cut, default_keymap, drag_text, jump_to_bracket,
    move_vertical, move_vertical_goal, paste, select_all, select_to_bracket, ClipboardPayload,
};

// Task 11: dev-only frame-time HUD. The module is always compiled (it contains the hud_label
// unit test, which is always available); the gpui element (`hud::hud`) is only compiled when
// `--features dev-hud` is active.
mod hud;

mod indent;
pub use indent::{active_indent_column, indent_columns};

mod whitespace;
pub use whitespace::WhitespaceMode;

mod overview;
pub use overview::OverviewRuler;

mod minimap;

mod wrap;
pub use wrap::wrap_breaks;

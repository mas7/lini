//! File-explorer tree for `lini-workbench` (Tasks 11–12, Phase 4).
//!
//! This module is the **rendering and view layer** of the explorer:
//!
//! - [`ExplorerElement`] — a virtualizing GPUI `Element` that draws only the rows inside the
//!   current viewport — O(visible) realization regardless of tree depth. The pure geometry lives
//!   in [`projection`].
//! - [`ExplorerView`] — the GPUI `Render` view that owns the [`lini_fs::Workspace`], drives
//!   keyboard navigation, maintains an optional live filter, and emits [`ExplorerEvent::OpenPath`].
//! - [`explorer_keymap`] — the hardcoded Phase-4 keymap for the `"Explorer"` key context.
//!
//! ## Public surface
//!
//! - [`ExplorerElement`] — the custom `Element` impl; construct via [`ExplorerElement::new`].
//! - [`ExplorerView`] — the GPUI view; construct via [`ExplorerView::new`].
//! - [`ExplorerEvent`] — events emitted by [`ExplorerView`].
//! - [`explorer_keymap`] — hardcoded Phase-4 keybindings for the explorer panel.
//! - [`projection`] — pure geometry (no GPUI); headlessly testable and proptested.
//! - `rows_realized()` / `rows_realized_reset()` — perf probe (gated by `#[cfg(any(test,
//!   feature = "perf-probe"))]`; not a release surface).

pub mod element;
pub mod projection;
// Private like the editor's `input` module: the `actions!`-generated unit structs are `pub` but
// must NOT enter the crate's public surface (they carry no docs the macro can emit). The view's
// documented public types are re-exported below.
mod view;

pub use element::ExplorerElement;
pub use projection::{
    indent_x, row_top, visible_rows, Viewport, VisibleRows, FONT_SIZE_PX, INDENT_PER_DEPTH_PX,
    ROW_HEIGHT_PX,
};
pub use view::{explorer_keymap, ExplorerEvent, ExplorerView};

#[cfg(any(test, feature = "perf-probe"))]
pub use element::{rows_realized, rows_realized_reset};

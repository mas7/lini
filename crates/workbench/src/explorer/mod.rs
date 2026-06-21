//! File-explorer tree for `lini-workbench` (Task 11, Phase 4).
//!
//! This module is the **rendering layer** of the explorer: a virtualizing GPUI `Element`
//! ([`ExplorerElement`]) that draws only the rows inside the current viewport — O(visible)
//! realization regardless of tree depth. The pure geometry lives in [`projection`].
//!
//! The view (Task 12) owns the [`lini_fs::Workspace`], calls `flatten()`, and hands the resulting
//! `Vec<lini_fs::VisibleRow>` into [`ExplorerElement`]. Keyboard nav, file opening, and tree
//! mutations arrive in Tasks 12–13 and are NOT part of this module.
//!
//! ## Public surface
//!
//! - [`ExplorerElement`] — the custom `Element` impl; construct via [`ExplorerElement::new`].
//! - [`projection`] — pure geometry (no GPUI); headlessly testable and proptested.
//! - `rows_realized()` / `rows_realized_reset()` — perf probe (gated by `#[cfg(any(test,
//!   feature = "perf-probe"))]`; not a release surface).

pub mod element;
pub mod projection;

pub use element::ExplorerElement;
pub use projection::{
    indent_x, row_top, visible_rows, Viewport, VisibleRows, FONT_SIZE_PX, INDENT_PER_DEPTH_PX,
    ROW_HEIGHT_PX,
};

#[cfg(any(test, feature = "perf-probe"))]
pub use element::{rows_realized, rows_realized_reset};

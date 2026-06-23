//! Content-search panel for `lini-workbench` (Task 13, Phase 5).
//!
//! This module is the **rendering and view layer** of the workspace-wide content search (spec
//! D10a). It mirrors the explorer's structure exactly:
//!
//! - [`SearchResultsElement`] — a virtualizing GPUI `Element` that draws only the result rows
//!   inside the current viewport — O(visible) realization regardless of total match count (D11).
//!   The pure geometry + row flattening lives in [`projection`].
//! - [`SearchPanel`] — the GPUI `Render` view that owns the [`lini_search::Query`]/[`SearchOpts`]
//!   and the streamed results model, drives the off-thread scan, and installs batches under the
//!   epoch guard (D3 streaming).
//!
//! ## Public surface
//!
//! - [`SearchResultsElement`] — the custom `Element` impl; construct via [`SearchResultsElement::new`].
//! - [`SearchPanel`] — the GPUI view; construct via [`SearchPanel::new`].
//! - [`projection`] — pure geometry + group flattening (no GPUI); headlessly unit-tested.
//! - `results_realized()` / `results_realized_reset()` — perf probe (gated by `#[cfg(any(test,
//!   feature = "perf-probe"))]`; not a release surface).
//!
//! [`SearchOpts`]: lini_search::SearchOpts

pub mod element;
pub mod panel;
pub mod projection;

pub use element::SearchResultsElement;
pub use panel::{SearchEvent, SearchPanel};
pub use projection::{
    flatten, highlight_span, row_top, visible_rows, FileGroup, ResultRow, Viewport, VisibleRows,
    FONT_SIZE_PX, ROW_HEIGHT_PX,
};

#[cfg(any(test, feature = "perf-probe"))]
pub use element::{results_realized, results_realized_reset};
#[cfg(any(test, feature = "perf-probe"))]
pub use panel::{group_materialized, group_materialized_reset};

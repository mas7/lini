//! `lini-workbench` — see AGENTS.md for this crate's charter.

pub mod a11y;
pub mod async_query;
pub mod buffer_store;
pub mod commands_setup;
pub mod explorer;
pub mod find;
pub mod keymap;
pub mod overlay;
pub mod pane;
pub mod panel;
pub mod search;
pub mod split;
pub mod status_bar;
pub(crate) mod virtualization;
pub mod workbench;

/// Phase-4 definition-of-done gate: the full open→split→edit→save flow through the
/// assembled [`Workbench`]. In-crate (not `tests/`) so it can assert internal state via the
/// crate's `#[cfg(test)]` accessors. See the module docs for the rationale.
#[cfg(test)]
mod integration;

/// Phase-5 definition-of-done gate (spec §7): the four customization/search flows — content
/// search parity/ranking, command-palette `when`-filtering, keymap rebinding, and live
/// theme/keymap reload — exercised end-to-end through the assembled [`Workbench`], asserting
/// internal state. In-crate (not `tests/`) for the same reason as [`integration`].
#[cfg(test)]
mod integration_phase5;

/// Phase-5.1 review-remediation definition-of-done gate (design §4 items 3,4,8; §6): the six
/// *headline* security/perf/correctness remediations exercised end-to-end through the assembled
/// [`Workbench`] (or the real cross-crate seam), asserting internal state via the crate's
/// `#[cfg(test)]` accessors. In-crate (not `tests/`) for the same reason as [`integration`] — and
/// so it runs in the NORMAL `cargo xtask check` (the perf probes are `cfg(any(test, perf-probe))`).
#[cfg(test)]
mod integration_phase5_1;

/// Phase-6 extension-host definition-of-done gate (design §4.6): the built-ins-as-contributions
/// no-drift acceptance proof, exercised end-to-end through the assembled [`Workbench`]
/// (registry-injected). In-crate (not `tests/`) for the same reason as [`integration`] — so it runs
/// in the NORMAL `cargo xtask check`.
#[cfg(test)]
mod integration_phase6;

pub use a11y::ChromeSurface;
pub use async_query::{DebounceToken, QueryEpoch};
pub use buffer_store::{BufferStore, WorkbenchError};
pub use commands_setup::{build_dispatch_table, build_registry, DispatchTable, PaletteAction};
pub use explorer::ExplorerElement;
pub use explorer::{
    explorer_keymap, indent_x, row_top, validate_name, visible_rows, ExplorerEvent,
    ExplorerOpError, ExplorerView, NameError, Viewport, VisibleRows, FONT_SIZE_PX,
    INDENT_PER_DEPTH_PX, MAX_NAME_LEN, ROW_HEIGHT_PX,
};
pub use find::{FindError, FindEvent, FindState, FindView};
pub use keymap::{default_keymap, default_keymap_with_user};
pub use overlay::palette::CommandPalette;
pub use overlay::quick_open::{
    collect_file_candidates, handle_activation, QuickOpen, QuickOpenKey,
};
pub use overlay::{FuzzyOverlay, PickerEvent, PickerItem};
pub use pane::{pane_keymap, Pane};
pub use search::{
    flatten as flatten_results, FileGroup, ResultRow, SearchEvent, SearchPanel,
    SearchResultsElement,
};
pub use split::{splits_keymap, Axis, PaneId, SplitView};
pub use status_bar::{
    StatusBarElement, StatusBarView, StatusItem, StatusModel, STATUS_BAR_HEIGHT_PX,
};
pub use workbench::Workbench;

#[cfg(any(test, feature = "perf-probe"))]
pub use explorer::{rows_realized, rows_realized_reset};
#[cfg(any(test, feature = "perf-probe"))]
pub use overlay::{
    corpus_materialized, corpus_materialized_reset, overlay_realized, overlay_realized_reset,
    picker_materialized, picker_materialized_reset,
};
#[cfg(any(test, feature = "perf-probe"))]
pub use search::{
    group_materialized, group_materialized_reset, results_realized, results_realized_reset,
};

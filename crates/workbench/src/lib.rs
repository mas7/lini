//! `lini-workbench` — see AGENTS.md for this crate's charter.

pub mod buffer_store;
pub mod explorer;
pub mod pane;
pub mod split;

pub use buffer_store::{BufferStore, WorkbenchError};
pub use explorer::ExplorerElement;
pub use explorer::{
    explorer_keymap, indent_x, row_top, validate_name, visible_rows, ExplorerEvent,
    ExplorerOpError, ExplorerView, NameError, Viewport, VisibleRows, FONT_SIZE_PX,
    INDENT_PER_DEPTH_PX, MAX_NAME_LEN, ROW_HEIGHT_PX,
};
pub use pane::{pane_keymap, Pane};
pub use split::{Axis, PaneId, SplitView};

#[cfg(any(test, feature = "perf-probe"))]
pub use explorer::{rows_realized, rows_realized_reset};

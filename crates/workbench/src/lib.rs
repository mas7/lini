//! `lini-workbench` — see AGENTS.md for this crate's charter.

pub mod buffer_store;
pub mod explorer;
pub mod keymap;
pub mod pane;
pub mod panel;
pub mod split;
pub mod workbench;

pub use buffer_store::{BufferStore, WorkbenchError};
pub use explorer::ExplorerElement;
pub use explorer::{
    explorer_keymap, indent_x, row_top, validate_name, visible_rows, ExplorerEvent,
    ExplorerOpError, ExplorerView, NameError, Viewport, VisibleRows, FONT_SIZE_PX,
    INDENT_PER_DEPTH_PX, MAX_NAME_LEN, ROW_HEIGHT_PX,
};
pub use keymap::default_keymap;
pub use pane::{pane_keymap, Pane};
pub use split::{Axis, PaneId, SplitView};
pub use workbench::Workbench;

#[cfg(any(test, feature = "perf-probe"))]
pub use explorer::{rows_realized, rows_realized_reset};

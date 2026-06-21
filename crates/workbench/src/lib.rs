//! `lini-workbench` — see AGENTS.md for this crate's charter.

pub mod buffer_store;
pub mod explorer;

pub use buffer_store::{BufferStore, WorkbenchError};
pub use explorer::ExplorerElement;
pub use explorer::{
    explorer_keymap, indent_x, row_top, visible_rows, ExplorerEvent, ExplorerView, Viewport,
    VisibleRows, FONT_SIZE_PX, INDENT_PER_DEPTH_PX, ROW_HEIGHT_PX,
};

#[cfg(any(test, feature = "perf-probe"))]
pub use explorer::{rows_realized, rows_realized_reset};

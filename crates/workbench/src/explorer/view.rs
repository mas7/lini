//! `ExplorerView` — the GPUI `Render` view for the file-explorer tree (Task 12, Phase 4).
//!
//! This view owns the [`lini_fs::Workspace`], drives keyboard navigation via action handlers,
//! maintains an optional `filter` for live substring search, and emits [`ExplorerEvent::OpenPath`]
//! when the user confirms a file selection. The rendered element ([`ExplorerElement`]) is
//! constructed from the pre-flattened, optionally filtered `rows_cache` — `flatten()` is NEVER
//! called inside `render`.
//!
//! ## Key design decisions
//!
//! - **Cache discipline**: `flatten()` is called only in `rebuild_rows`, which is called only when
//!   the tree structure or the filter changes. `render` clones the `Rc<Vec<VisibleRow>>` cheaply.
//! - **Handler split**: GPUI action handlers require `&mut Window` but rarely (never, in this view)
//!   need it. Each handler `on_x` delegates to a private `do_x(&mut self, cx)` that holds the real
//!   logic. Tests call `do_x` directly through `view.update(vcx, ...)`, avoiding fragile focus
//!   routing in headless contexts.
//! - **Filter**: when non-empty, case-insensitive substring match on the bare `name` field.
//!   `selected` is clamped to the first visible row after every filter change.
//! - **No `unwrap`/`expect` outside tests**: `FsError` results from `expand`/`toggle` are logged
//!   via [`lini_editor::diag::error`].

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, App, Context, FocusHandle, Focusable, IntoElement, KeyBinding,
    MouseButton, MouseDownEvent, Render, ScrollWheelEvent, Window,
};
use lini_fs::{FileKind, FsError, NodeId, VisibleRow, WatchEvent, Workspace};

use crate::async_query::QueryEpoch;
use crate::explorer::mutations::{validate_name, NameError};
use crate::explorer::ExplorerElement;

// ── Actions ────────────────────────────────────────────────────────────────────

actions!(
    explorer,
    [
        SelectUp,
        SelectDown,
        ExpandRow,
        CollapseRow,
        OpenSelected,
        Delete
    ]
);

/// Build the hardcoded Phase-4 keymap for the explorer panel.
///
/// Retained as the Task-17 migration snapshot oracle (the authoritative explorer binding set the
/// data-driven keymap must reproduce). Bindings are scoped to the `"Explorer"` key context so they
/// do not interfere with editor or global bindings. Production compiles the data-driven keymap via
/// [`bind_command`].
pub fn explorer_keymap() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("up", SelectUp, Some("Explorer")),
        KeyBinding::new("down", SelectDown, Some("Explorer")),
        KeyBinding::new("left", CollapseRow, Some("Explorer")),
        KeyBinding::new("right", ExpandRow, Some("Explorer")),
        KeyBinding::new("enter", OpenSelected, Some("Explorer")),
        KeyBinding::new("delete", Delete, Some("Explorer")),
        KeyBinding::new("backspace", Delete, Some("Explorer")),
    ]
}

/// Compile one data-driven binding for an `explorer.*` command into a gpui [`KeyBinding`].
///
/// Returns `None` for any id this surface does not own. `context` is the gpui key-context the
/// caller derived from the binding's `when`-clause (normally `Some("Explorer")`). This is the
/// explorer half of the Task-17 registration table; the `actions!` structs stay private to this
/// module.
pub fn bind_command(command: &str, keystroke: &str, context: Option<&str>) -> Option<KeyBinding> {
    Some(match command {
        "explorer.selectUp" => KeyBinding::new(keystroke, SelectUp, context),
        "explorer.selectDown" => KeyBinding::new(keystroke, SelectDown, context),
        "explorer.collapseRow" => KeyBinding::new(keystroke, CollapseRow, context),
        "explorer.expandRow" => KeyBinding::new(keystroke, ExpandRow, context),
        "explorer.openSelected" => KeyBinding::new(keystroke, OpenSelected, context),
        "explorer.delete" => KeyBinding::new(keystroke, Delete, context),
        _ => return None,
    })
}

// ── ExplorerOpError ───────────────────────────────────────────────────────────

/// An error arising from an explorer mutation (create, rename, delete, reveal).
///
/// Wraps both name-validation errors and filesystem errors so callers receive a
/// single `Result` type from the view-layer mutation methods.
#[derive(Debug, thiserror::Error)]
pub enum ExplorerOpError {
    /// The proposed name failed validation (empty, contains separator, etc.).
    #[error("invalid name: {0}")]
    InvalidName(#[from] NameError),
    /// The underlying filesystem operation failed.
    #[error("filesystem error: {0}")]
    Fs(#[from] FsError),
}

// ── ExplorerEvent ─────────────────────────────────────────────────────────────

/// Events emitted by [`ExplorerView`].
#[derive(Clone, Debug)]
pub enum ExplorerEvent {
    /// The user confirmed a file selection; the workbench should open this path.
    OpenPath(std::path::PathBuf),
    /// The user deleted this path (a file, or a directory and everything under it). The workbench
    /// must reconcile: close any tab showing it (or a descendant) and drop the matching open
    /// buffer, so a later save cannot resurrect the deleted file (CF1).
    Deleted(std::path::PathBuf),
}

// ── ExplorerView ──────────────────────────────────────────────────────────────

/// The GPUI view that owns the [`Workspace`], drives keyboard navigation, and renders
/// the file tree via [`ExplorerElement`].
///
/// Ephemeral view state lives here: selection, scroll offset, filter text, and the
/// pre-computed visible-row cache. Durable state (expanded dirs, node arena) lives in
/// the [`Workspace`] value, conforming to the State/View seam (spec §1).
pub struct ExplorerView {
    /// The file tree; owns the arena, expanded set, and filesystem provider.
    workspace: Workspace,
    /// The currently selected node, if any.
    selected: Option<NodeId>,
    /// Live substring filter (case-insensitive match on `name`). Empty = no filter.
    filter: String,
    /// Vertical scroll offset in fractional rows.
    scroll_top_rows: f32,
    /// Rows currently visible in the viewport; written by `ExplorerElement::prepaint`.
    /// Initialized to 1.0 so page-motion has a safe fallback before the first frame.
    viewport_rows: Rc<Cell<f32>>,
    /// The row area's absolute top `y` (logical px); written by `ExplorerElement::prepaint` and
    /// read by [`ExplorerView::on_mouse_down`] to map a click's window `y` to a row index.
    /// Initialized to 0.0 — correct for a root-level explorer before the first paint.
    content_top: Rc<Cell<f32>>,
    /// Pre-computed (and optionally filtered) flat row list. Shared with `ExplorerElement`
    /// via cheap `Rc` clone; never rebuilt inside `render`.
    rows_cache: Rc<Vec<VisibleRow>>,
    /// Keyboard focus handle (minted once in `new`; tracked in `render`).
    focus: FocusHandle,
    /// Monotonic epoch for off-thread directory reads (B5): each `expand_dir_async` dispatch
    /// advances it; the child install applies only when still current, so a superseded expand
    /// (a newer expand/collapse advanced the epoch) is dropped — exactly mirroring quick_open /
    /// the search panel's `install_if_current` guard.
    expand_epoch: QueryEpoch,
}

impl gpui::EventEmitter<ExplorerEvent> for ExplorerView {}

impl crate::panel::Panel for ExplorerView {
    /// The activity-bar / panel-header title for the file explorer.
    fn title(&self) -> &str {
        "Explorer"
    }
}

impl ExplorerView {
    /// Construct a new `ExplorerView` over `workspace`.
    ///
    /// The root directory is expanded immediately so the tree is non-empty on first
    /// render. `selected` is set to the first visible row (if any). `cx.focus_handle()`
    /// mints the keyboard focus handle.
    pub fn new(mut workspace: Workspace, cx: &mut Context<Self>) -> Self {
        // Expand the root so the tree has content on first render.
        if let Err(e) = workspace.expand(workspace.root_id()) {
            lini_editor::diag::error("explorer expand root on open", &e);
        }

        let rows = workspace.flatten();
        let first_id = rows.first().map(|r| r.id);

        let mut this = Self {
            workspace,
            selected: first_id,
            filter: String::new(),
            scroll_top_rows: 0.0,
            viewport_rows: Rc::new(Cell::new(1.0)),
            content_top: Rc::new(Cell::new(0.0)),
            rows_cache: Rc::new(rows),
            focus: cx.focus_handle(),
            expand_epoch: QueryEpoch::new(),
        };
        // Apply no-filter initial cache (already built above, but go through rebuild to
        // ensure filter logic is consistent from the start).
        this.rebuild_rows();
        this
    }

    // ── Cache ─────────────────────────────────────────────────────────────────

    /// Rebuild `rows_cache` from the current workspace state and active filter.
    ///
    /// When `filter` is non-empty, keeps only rows whose `name` contains the filter
    /// string (case-insensitive). After rebuild, if the previously selected node is no
    /// longer present in the cache, `selected` is reset to the first row.
    fn rebuild_rows(&mut self) {
        let all_rows = self.workspace.flatten();

        let filtered: Vec<VisibleRow> = if self.filter.is_empty() {
            all_rows
        } else {
            let needle = self.filter.to_lowercase();
            all_rows
                .into_iter()
                .filter(|r| r.name.to_lowercase().contains(&needle))
                .collect()
        };

        // Clamp selection to first row if no longer visible.
        let sel_present = self
            .selected
            .map(|sel| filtered.iter().any(|r| r.id == sel))
            .unwrap_or(false);
        if !sel_present {
            self.selected = filtered.first().map(|r| r.id);
        }

        self.rows_cache = Rc::new(filtered);
        // Re-clamp scroll: when the row list shrinks (filter / delete / collapse / watcher-remove)
        // below the current offset, `scroll_top_rows >= row_count` makes `visible_rows` yield an
        // empty window and the panel renders fully BLANK (M4). Pull the offset back into range.
        self.scroll_top_rows = self.clamp_scroll(self.scroll_top_rows);
    }

    // ── Filter ────────────────────────────────────────────────────────────────

    /// Set the live substring filter and rebuild the row cache.
    ///
    /// An empty string clears the filter, restoring the full tree.
    pub fn set_filter(&mut self, filter: impl Into<String>, cx: &mut Context<Self>) {
        self.filter = filter.into();
        self.rebuild_rows();
        cx.notify();
    }

    // ── Test accessors ────────────────────────────────────────────────────────

    /// The currently selected [`NodeId`], or `None` when nothing is selected.
    pub fn selected(&self) -> Option<NodeId> {
        self.selected
    }

    /// The current visible row cache (after filtering).
    pub fn rows(&self) -> &[VisibleRow] {
        &self.rows_cache
    }

    /// Read access to the underlying [`Workspace`].
    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// Advance the expand epoch and return the new value (test-only seam).
    ///
    /// The `expand_epoch` field is private; the superseded-expand-drop test advances it
    /// between an off-thread expand dispatch and the executor park to prove the
    /// `install_if_current` guard is CONSULTED — a stale (superseded) read must NOT
    /// install its children, mirroring quick_open's `quick_open_drops_superseded_candidate_build`.
    #[cfg(test)]
    fn advance_expand_epoch(&self) -> u64 {
        self.expand_epoch.advance()
    }

    // ── Containing-directory resolution ───────────────────────────────────────

    /// Resolve the "containing directory" to use as the parent for a new entry.
    ///
    /// Resolution rules (in priority order):
    /// 1. Selected node is a [`FileKind::Dir`] AND is currently expanded → use it.
    /// 2. Selected node is a file or unexpanded dir → use its parent node.
    /// 3. Nothing is selected → use the workspace root.
    fn parent_for_new_entry(&self) -> NodeId {
        match self.selected {
            None => self.workspace.root_id(),
            Some(sel) => {
                let node = match self.workspace.get(sel) {
                    Some(n) => n,
                    None => return self.workspace.root_id(),
                };
                if node.kind == FileKind::Dir && self.workspace.is_expanded(sel) {
                    sel
                } else {
                    node.parent.unwrap_or_else(|| self.workspace.root_id())
                }
            }
        }
    }

    // ── Filesystem mutation methods ────────────────────────────────────────────

    /// Create a file as a child of the selected node's containing directory.
    ///
    /// Validates `name`, calls [`Workspace::create_file`], selects the new node
    /// when the parent is already expanded (so the row is immediately visible),
    /// rebuilds the row cache, and calls `cx.notify()`.
    pub fn create_file(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), ExplorerOpError> {
        validate_name(name)?;
        let parent = self.parent_for_new_entry();
        let new_id = self.workspace.create_file(parent, name)?;
        if let Some(id) = new_id {
            self.selected = Some(id);
        }
        self.rebuild_rows();
        cx.notify();
        Ok(())
    }

    /// Create a directory as a child of the selected node's containing directory.
    ///
    /// Validates `name`, calls [`Workspace::create_dir`], selects the new node
    /// when the parent is already expanded, rebuilds the row cache, and calls
    /// `cx.notify()`.
    pub fn create_folder(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), ExplorerOpError> {
        validate_name(name)?;
        let parent = self.parent_for_new_entry();
        let new_id = self.workspace.create_dir(parent, name)?;
        if let Some(id) = new_id {
            self.selected = Some(id);
        }
        self.rebuild_rows();
        cx.notify();
        Ok(())
    }

    /// Rename the currently selected node to `new_name`.
    ///
    /// Validates `new_name`, calls [`Workspace::rename`], rebuilds the row
    /// cache, and calls `cx.notify()`.
    pub fn rename_selected(
        &mut self,
        new_name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), ExplorerOpError> {
        validate_name(new_name)?;
        let sel = self
            .selected
            .ok_or_else(|| FsError::NotFound(std::path::PathBuf::new()))?;
        self.workspace.rename(sel, new_name)?;
        self.rebuild_rows();
        cx.notify();
        Ok(())
    }

    /// Move the currently selected node to the OS trash (recoverable on macOS;
    /// no confirm dialog in v1 because [`lini_fs::LocalFs::remove`] moves the
    /// entry to the OS trash, making it recoverable from the user's Trash folder).
    ///
    /// Calls [`Workspace::remove`], rebuilds the row cache, and calls
    /// `cx.notify()`.
    pub fn delete_selected(&mut self, cx: &mut Context<Self>) -> Result<(), ExplorerOpError> {
        let sel = self
            .selected
            .ok_or_else(|| FsError::NotFound(std::path::PathBuf::new()))?;
        // Capture the path BEFORE removal so the workbench can reconcile open tabs / the
        // BufferStore (CF1): otherwise a deleted-but-still-open file's buffer survives and a
        // later Cmd-S writes it back, resurrecting the file on disk.
        let deleted_path = self.workspace.get(sel).map(|n| n.path.clone());
        self.workspace.remove(sel)?;
        self.rebuild_rows();
        cx.notify();
        if let Some(path) = deleted_path {
            cx.emit(ExplorerEvent::Deleted(path));
        }
        Ok(())
    }

    /// Apply a batch of [`WatchEvent`]s from the OS watcher, rebuild the row
    /// cache, and call `cx.notify()`.
    ///
    /// This is the **seam** the live watcher-event pump drives: the pump blocks for
    /// the next event on the background `WatchStream` thread, drains the rest of the
    /// burst into one batch (coalescing — see [`crate::Workbench::start_file_watcher`]),
    /// crosses to the UI thread, and calls this method ONCE per burst. It is also used
    /// in tests to inject synthetic events (external changes, echo verification).
    ///
    /// Explorer-initiated mutations (create/rename/delete) already route through
    /// [`Workspace::apply_events`] internally. The OS-watcher echo for those
    /// same paths is deduped by `apply_events` idempotency — no separate
    /// echo-suppression mechanism is needed or used.
    pub fn apply_watch_events(&mut self, events: &[WatchEvent], cx: &mut Context<Self>) {
        // Self-heal an empty explorer (m12). The root is never a selectable row, so
        // it can never be deliberately collapsed — an unexpanded root can only mean
        // the open-time `expand` failed (a transient read error, a permission since
        // granted). Without this retry the explorer would stay permanently empty,
        // because `apply_events` can't load children into a root it never expanded.
        // Any watcher activity now re-attempts the expand.
        let root = self.workspace.root_id();
        if !self.workspace.is_expanded(root) {
            if let Err(e) = self.workspace.expand(root) {
                lini_editor::diag::error("explorer root re-expand on watch event", &e);
            }
        }
        self.workspace.apply_events(events);
        self.rebuild_rows();
        cx.notify();
    }

    /// Expand every ancestor of `path` and select its node, making an
    /// off-screen or collapsed entry visible.
    ///
    /// Walks from root down through `path`'s ancestors, expanding each
    /// directory along the way so `node_at_path` can resolve the full path.
    /// After expansion, selects the node at `path` (if present in the tree),
    /// rebuilds the row cache, and calls `cx.notify()`.
    pub fn reveal(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let root_path = match self.workspace.get(self.workspace.root_id()) {
            Some(n) => n.path.clone(),
            None => return,
        };

        // Collect ancestors from root down to (but not including) `path` itself.
        // We do this by walking upward and reversing.
        let mut ancestors: Vec<std::path::PathBuf> = Vec::new();
        let mut current = path;
        loop {
            ancestors.push(current.to_path_buf());
            match current.parent() {
                Some(p) if p == root_path || p == std::path::Path::new("") => {
                    ancestors.push(p.to_path_buf());
                    break;
                }
                Some(p) => {
                    current = p;
                }
                None => break,
            }
        }
        ancestors.reverse();

        // Expand each ancestor directory (everything except the leaf itself).
        for ancestor in ancestors.iter().take(ancestors.len().saturating_sub(1)) {
            if let Some(id) = self.workspace.node_at_path(ancestor) {
                if let Err(e) = self.workspace.expand(id) {
                    lini_editor::diag::error(
                        &format!("explorer reveal expand (ancestor={ancestor:?})"),
                        &e,
                    );
                }
            }
        }

        // Select the target node.
        self.selected = self.workspace.node_at_path(path);
        self.rebuild_rows();
        cx.notify();
    }

    // ── Navigation helpers (Window-free inner logic) ──────────────────────────

    /// Move selection to the next row in `rows_cache`. Wraps to first if nothing selected.
    /// Does NOT rebuild the cache.
    fn do_select_down(&mut self, cx: &mut Context<Self>) {
        let rows = &*self.rows_cache;
        if rows.is_empty() {
            return;
        }
        let next = match self.selected {
            None => rows.first().map(|r| r.id),
            Some(sel) => {
                let pos = rows.iter().position(|r| r.id == sel);
                match pos {
                    Some(i) => rows.get(i + 1).map(|r| r.id),
                    None => rows.first().map(|r| r.id),
                }
            }
        };
        if next.is_some() {
            self.selected = next;
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    /// Move selection to the previous row in `rows_cache`. Wraps to first if nothing selected.
    /// Does NOT rebuild the cache.
    fn do_select_up(&mut self, cx: &mut Context<Self>) {
        let rows = &*self.rows_cache;
        if rows.is_empty() {
            return;
        }
        let prev = match self.selected {
            None => rows.first().map(|r| r.id),
            Some(sel) => {
                let pos = rows.iter().position(|r| r.id == sel);
                match pos {
                    Some(i) => rows.get(i.saturating_sub(1)).map(|r| r.id),
                    None => rows.first().map(|r| r.id),
                }
            }
        };
        if prev.is_some() {
            self.selected = prev;
            self.ensure_selected_visible();
            cx.notify();
        }
    }

    // ── Scrolling ───────────────────────────────────────────────────────────────

    /// Clamp a candidate scroll offset to `[0, max(0, rows - viewport_rows)]` so the view never
    /// scrolls above the first row or past the last.
    fn clamp_scroll(&self, top: f32) -> f32 {
        let rows = self.rows_cache.len() as f32;
        let view = self.viewport_rows.get().max(1.0);
        top.clamp(0.0, (rows - view).max(0.0))
    }

    /// Scroll the minimum amount so the selected row sits inside the visible window.
    fn ensure_selected_visible(&mut self) {
        let Some(sel) = self.selected else { return };
        let Some(idx) = self.rows_cache.iter().position(|r| r.id == sel) else {
            return;
        };
        let idx = idx as f32;
        let view = self.viewport_rows.get().max(1.0);
        if idx < self.scroll_top_rows {
            self.scroll_top_rows = idx;
        } else if idx > self.scroll_top_rows + view - 1.0 {
            self.scroll_top_rows = idx - view + 1.0;
        }
        self.scroll_top_rows = self.clamp_scroll(self.scroll_top_rows);
    }

    /// Mouse-wheel handler: scroll the tree vertically (one notch ≈ one row), clamped to the tree.
    fn on_scroll_wheel(
        &mut self,
        ev: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row_height = gpui::Pixels::from(crate::explorer::projection::ROW_HEIGHT_PX);
        // Negative y delta = scrolling down (content moves up → scroll_top increases).
        let dy = f32::from(ev.delta.pixel_delta(row_height).y);
        let delta_rows = -(dy / crate::explorer::projection::ROW_HEIGHT_PX);
        let next = self.clamp_scroll(self.scroll_top_rows + delta_rows);
        if (next - self.scroll_top_rows).abs() > f32::EPSILON {
            self.scroll_top_rows = next;
            cx.notify();
        }
    }

    /// Expand directory `id` OFF the UI thread (B5).
    ///
    /// The blocking `read_dir` is dispatched to `cx.background_executor()` (a slow/large/networked
    /// directory must never block a frame) and **returns the entries**. When the read completes the
    /// entries are brought back to the UI thread, and — only if this dispatch is still the current
    /// epoch — they are installed via the pure, in-memory [`Workspace::expand_with_entries`] (NO
    /// `read_dir`/`std::fs` runs on the UI thread; only the cheap tree mutation does) and the row
    /// cache is rebuilt. A superseded expand (a newer expand/collapse advanced the epoch since the
    /// spawn — e.g. the subtree was collapsed or another node expanded) is DROPPED via
    /// `install_if_current`, so a stale read can never clobber newer state.
    fn expand_dir_async(&mut self, id: NodeId, cx: &mut Context<Self>) {
        let epoch = self.expand_epoch.advance();
        let Some(dir_path) = self.workspace.get(id).map(|n| n.path.clone()) else {
            return;
        };
        let provider = self.workspace.provider();
        cx.spawn(async move |this, cx| {
            // Off-thread: the ONLY `read_dir` in the expand path; its entries come back to us.
            let read = cx
                .background_executor()
                .spawn(async move { provider.read_dir(&dir_path) })
                .await;
            this.update(cx, |view, cx| {
                // Epoch guard (D3): a superseded expand must never install over newer state.
                if !view.expand_epoch.install_if_current(epoch) {
                    return;
                }
                match read {
                    Ok(entries) => {
                        // Install the pre-read entries on the UI thread — pure tree mutation, no
                        // disk read (the read already ran off-thread above).
                        if let Err(e) = view.workspace.expand_with_entries(id, entries) {
                            lini_editor::diag::error("explorer expand", &e);
                            return;
                        }
                        view.rebuild_rows();
                        cx.notify();
                    }
                    Err(e) => {
                        lini_editor::diag::error("explorer read_dir", &e);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Right-arrow: no-op when filter is active (tree mutations require the full tree).
    ///
    /// Otherwise:
    /// - collapsed dir → expand (off-thread, B5) → rebuild
    /// - already-expanded dir → move to first child
    /// - file → no-op
    fn do_expand_row(&mut self, cx: &mut Context<Self>) {
        // Block tree mutations while filter is active.
        if !self.filter.is_empty() {
            return;
        }
        let sel = match self.selected {
            Some(s) => s,
            None => return,
        };
        match self.workspace.expand_target(sel) {
            Some(t) if t == sel => {
                // Collapsed dir: expand it OFF-THREAD (B5).
                self.expand_dir_async(sel, cx);
            }
            Some(child) => {
                // Already expanded: move to first child.
                self.selected = Some(child);
                self.ensure_selected_visible();
                cx.notify();
            }
            None => {
                // File or empty dir: no-op.
            }
        }
    }

    /// Left-arrow: no-op when filter is active.
    ///
    /// Otherwise:
    /// - expanded dir → collapse → rebuild
    /// - collapsed dir or file → move to parent (if visible)
    fn do_collapse_row(&mut self, cx: &mut Context<Self>) {
        if !self.filter.is_empty() {
            return;
        }
        let sel = match self.selected {
            Some(s) => s,
            None => return,
        };
        match self.workspace.collapse_target(sel) {
            Some(t) if t == sel => {
                // Expanded dir: collapse it.
                self.workspace.collapse(sel);
                self.rebuild_rows();
                cx.notify();
            }
            Some(parent) => {
                // Move to parent. Only update if parent is visible in the cache.
                let parent_visible = self.rows_cache.iter().any(|r| r.id == parent);
                if parent_visible {
                    self.selected = Some(parent);
                    self.ensure_selected_visible();
                    cx.notify();
                }
            }
            None => {}
        }
    }

    /// Enter: for a dir, toggle expanded/collapsed + rebuild; for a file, emit `OpenPath`.
    fn do_open_selected(&mut self, cx: &mut Context<Self>) {
        let sel = match self.selected {
            Some(s) => s,
            None => return,
        };
        // Clone the data we need before mutably borrowing workspace.
        let (kind, path) = match self.workspace.get(sel) {
            Some(node) => (node.kind, node.path.clone()),
            None => return,
        };

        match kind {
            FileKind::Dir => {
                if self.workspace.is_expanded(sel) {
                    // Collapse needs no read — keep it synchronous.
                    self.workspace.collapse(sel);
                    self.rebuild_rows();
                    cx.notify();
                } else {
                    // Expand reads the directory — do it OFF-THREAD (B5).
                    self.expand_dir_async(sel, cx);
                }
            }
            FileKind::File => {
                cx.emit(ExplorerEvent::OpenPath(path));
            }
        }
    }

    // ── GPUI action handlers (delegate to Window-free helpers) ─────────────────

    /// Action handler for [`SelectUp`].
    fn on_select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.do_select_up(cx);
    }

    /// Action handler for [`SelectDown`].
    fn on_select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.do_select_down(cx);
    }

    /// Action handler for [`ExpandRow`] (right arrow).
    fn on_expand_row(&mut self, _: &ExpandRow, _window: &mut Window, cx: &mut Context<Self>) {
        self.do_expand_row(cx);
    }

    /// Action handler for [`CollapseRow`] (left arrow).
    fn on_collapse_row(&mut self, _: &CollapseRow, _window: &mut Window, cx: &mut Context<Self>) {
        self.do_collapse_row(cx);
    }

    /// Action handler for [`OpenSelected`] (enter).
    fn on_open_selected(&mut self, _: &OpenSelected, _window: &mut Window, cx: &mut Context<Self>) {
        self.do_open_selected(cx);
    }

    /// Action handler for [`Delete`] (delete / backspace key).
    ///
    /// Delegates to [`delete_selected`]; logs any error via [`lini_editor::diag::error`].
    ///
    /// [`delete_selected`]: ExplorerView::delete_selected
    fn on_delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.delete_selected(cx) {
            lini_editor::diag::error("explorer delete_selected", &e);
        }
    }

    /// Left mouse-button click on a row: select it, give the explorer keyboard focus, then act —
    /// **Double-click semantics:** a single click selects the row (and toggles a directory); a file
    /// opens only on a double-click (`click_count >= 2`). Keyboard `Enter` still opens the selected
    /// file. A click always takes keyboard focus.
    ///
    /// The clicked row is derived from the click's window `y`: `(y - content_top) / ROW_HEIGHT +
    /// scroll_top_rows`, where `content_top` is the row area's absolute top written by the element's
    /// `prepaint`. Clicks below the last row (empty space) are ignored.
    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Always take keyboard focus on click so subsequent arrow/Enter keys reach the explorer.
        self.focus.focus(window, cx);

        let y = f32::from(ev.position.y) - self.content_top.get();
        if y < 0.0 {
            return;
        }
        let row = (y / crate::explorer::projection::ROW_HEIGHT_PX + self.scroll_top_rows) as usize;
        let Some(visible) = self.rows_cache.get(row) else {
            return; // click landed in the empty area below the last row
        };
        let id = visible.id;
        self.selected = Some(id);

        match self.workspace.get(id).map(|n| n.kind) {
            // A directory toggles on the FIRST press only; gating to click_count == 1 stops a
            // double-click from toggling twice (expand-then-collapse flicker, m10). Collapse needs
            // no disk read (synchronous); expand reads the directory OFF-THREAD (B5) — no
            // `read_dir` on the UI thread, mirroring `do_open_selected`.
            Some(FileKind::Dir) if ev.click_count == 1 => {
                if self.workspace.is_expanded(id) {
                    self.workspace.collapse(id);
                    self.rebuild_rows();
                } else {
                    self.expand_dir_async(id, cx);
                }
            }
            // A file opens only on a double-click; a single click just selects.
            Some(FileKind::File) if ev.click_count >= 2 => {
                if let Some(path) = self.workspace.get(id).map(|n| n.path.clone()) {
                    cx.emit(ExplorerEvent::OpenPath(path));
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Focusable for ExplorerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ExplorerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::a11y::ChromeSurface;
        div()
            // The tree container carries the AccessKit `Tree` role + "Explorer" label (spec §3.6
            // roster). `.id` makes the role/label builders attach (they live on
            // `StatefulInteractiveElement`); the inner `ExplorerElement` also reports `Tree` via
            // `a11y_role` (complementary).
            .id("explorer-tree")
            .role(ChromeSurface::ExplorerTree.role())
            .aria_label(ChromeSurface::ExplorerTree.label())
            .size_full()
            .track_focus(&self.focus)
            .key_context("Explorer")
            .on_action(cx.listener(Self::on_select_up))
            .on_action(cx.listener(Self::on_select_down))
            .on_action(cx.listener(Self::on_expand_row))
            .on_action(cx.listener(Self::on_collapse_row))
            .on_action(cx.listener(Self::on_open_selected))
            .on_action(cx.listener(Self::on_delete))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .child(ExplorerElement::new(
                self.rows_cache.clone(),
                self.scroll_top_rows,
                self.selected,
                self.viewport_rows.clone(),
                self.content_top.clone(),
            ))
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use lini_fs::{FileSystemProvider as _, InMemoryFs, NoIgnore};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    // ── Tree helper ───────────────────────────────────────────────────────────
    //
    // We call the Window-free `do_x` helpers directly rather than dispatching
    // keystrokes via `simulate_keystrokes`. Headless GPUI tests can create windows
    // but focus-routing in TestAppContext is fragile without a real compositor event
    // loop: `simulate_keystrokes` dispatches through the window's focus chain, which
    // requires the view to hold active focus, something tricky to guarantee in a
    // purely headless context. Calling `do_x` directly is equivalent — the handlers
    // only delegate to `do_x` — and produces deterministic results without flakiness.

    /// Seed:
    /// ```text
    /// /root/
    ///   a.rs      (file)
    ///   b.rs      (file)
    ///   c.rs      (file)
    ///   sub/      (dir)
    ///     d.rs    (file)
    /// ```
    fn make_workspace() -> Workspace {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.write(Path::new("/root/a.rs"), b"").unwrap();
        fs.write(Path::new("/root/b.rs"), b"").unwrap();
        fs.write(Path::new("/root/c.rs"), b"").unwrap();
        fs.create_dir(Path::new("/root/sub")).unwrap();
        fs.write(Path::new("/root/sub/d.rs"), b"").unwrap();
        Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore))
    }

    // ── Tests ─────────────────────────────────────────────────────────────────

    /// A left-click maps its window `y` to the right row and selects it. `content_top`
    /// defaults to 0 for a root-level view, so row `i` spans `y ∈ [i·ROW_HEIGHT, (i+1)·ROW_HEIGHT)`.
    #[gpui::test]
    fn click_selects_row_at_click_y(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};

        let ws = make_workspace();
        let (view, vcx) = cx.add_window_view(|_w, cx| ExplorerView::new(ws, cx));

        let ids: Vec<_> = view.read_with(vcx, |v, _| v.rows().iter().map(|r| r.id).collect());
        assert!(
            ids.len() >= 3,
            "fixture must have at least 3 rows, got {}",
            ids.len()
        );

        // Click in the middle of row 2.
        let row2_mid_y = crate::explorer::projection::ROW_HEIGHT_PX * 2.0 + 4.0;
        let ev = MouseDownEvent {
            position: point(px(8.0), px(row2_mid_y)),
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        view.update_in(vcx, |v, window, cx| v.on_mouse_down(&ev, window, cx));

        assert_eq!(
            view.read_with(vcx, |v, _| v.selected()),
            Some(ids[2]),
            "clicking row 2's y must select row 2"
        );
    }

    /// A single click on a file selects it but does NOT open; a double-click opens it.
    #[gpui::test]
    fn double_click_opens_file_single_does_not(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};
        use std::cell::RefCell;
        use std::rc::Rc;

        let ws = make_workspace();
        let (view, vcx) = cx.add_window_view(|_w, cx| ExplorerView::new(ws, cx));

        let opens = Rc::new(RefCell::new(0usize));
        {
            let opens = opens.clone();
            vcx.update(|_window, app| {
                // This test only drives clicks (which emit `OpenPath`, never `Deleted`), so every
                // event observed here is an open.
                app.subscribe(&view, move |_e, _ev: &ExplorerEvent, _app| {
                    *opens.borrow_mut() += 1;
                })
                .detach();
            });
        }

        // Row 1 is a file (`a.rs`); row 0 is the `sub` directory (dirs-first sort).
        let file_y = crate::explorer::projection::ROW_HEIGHT_PX + 4.0;
        let event = |clicks| MouseDownEvent {
            position: point(px(8.0), px(file_y)),
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: clicks,
            first_mouse: false,
        };

        view.update_in(vcx, |v, w, cx| v.on_mouse_down(&event(1), w, cx));
        vcx.run_until_parked();
        assert_eq!(
            *opens.borrow(),
            0,
            "single click selects but does not open a file"
        );

        view.update_in(vcx, |v, w, cx| v.on_mouse_down(&event(2), w, cx));
        vcx.run_until_parked();
        assert_eq!(*opens.borrow(), 1, "double click opens the file");
    }

    /// Navigating past the visible window scrolls so the selection stays visible.
    #[gpui::test]
    fn nav_scrolls_selection_into_view(cx: &mut gpui::TestAppContext) {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        for i in 0..20 {
            fs.write(Path::new(&format!("/root/f{i:02}.rs")), b"")
                .unwrap();
        }
        let ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        view.update(cx, |v, cx| {
            v.viewport_rows.set(5.0); // pretend the viewport shows 5 rows
            assert_eq!(v.scroll_top_rows, 0.0, "starts at the top");
            for _ in 0..10 {
                v.do_select_down(cx); // move selection to row 10, past the 5-row window
            }
        });

        let top = view.read_with(cx, |v, _| v.scroll_top_rows);
        assert!(
            top > 0.0,
            "scroll must follow the selection past the viewport, got {top}"
        );
    }

    /// Navigating down advances `selected()` by one row; navigating up returns it.
    #[gpui::test]
    fn nav_moves_selection(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // After construction: rows are a.rs, b.rs, c.rs, sub (dirs-first then alpha).
        // selected should be the first row.
        let (first_id, second_id) = view.read_with(cx, |v, _| {
            let rows = v.rows();
            assert!(!rows.is_empty(), "rows must be non-empty");
            (rows[0].id, rows[1].id)
        });

        assert_eq!(
            view.read_with(cx, |v, _| v.selected()),
            Some(first_id),
            "initial selection is first row"
        );

        // Down: first → second.
        view.update(cx, |v, cx| v.do_select_down(cx));
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(second_id));

        // Up: second → first.
        view.update(cx, |v, cx| v.do_select_up(cx));
        assert_eq!(view.read_with(cx, |v, _| v.selected()), Some(first_id));
    }

    /// Selecting the `sub` dir and pressing ExpandRow populates its children in `rows()`;
    /// then CollapseRow hides them again.
    #[gpui::test]
    fn expand_collapse_toggles_tree(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Find the `sub` dir's NodeId and select it.
        let sub_id = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "sub")
                .map(|r| r.id)
                .expect("sub dir must be in rows")
        });

        view.update(cx, |v, _cx| v.selected = Some(sub_id));

        let rows_before = view.read_with(cx, |v, _| v.rows().len());

        // Expand: sub's children should appear (async off-thread read — B5; drain on park).
        view.update(cx, |v, cx| v.do_expand_row(cx));
        cx.run_until_parked();

        let rows_after_expand = view.read_with(cx, |v, _| v.rows().len());
        assert!(
            rows_after_expand > rows_before,
            "expand must add rows: {rows_before} → {rows_after_expand}"
        );

        // The workspace expanded set must contain sub.
        let sub_expanded = view.read_with(cx, |v, _| v.workspace().is_expanded(sub_id));
        assert!(sub_expanded, "sub must be in expanded set after ExpandRow");

        // Collapse: children disappear.
        view.update(cx, |v, _cx| v.selected = Some(sub_id));
        view.update(cx, |v, cx| v.do_collapse_row(cx));

        let rows_after_collapse = view.read_with(cx, |v, _| v.rows().len());
        assert_eq!(
            rows_after_collapse, rows_before,
            "collapse must restore original row count"
        );
    }

    /// B5: expanding `sub` schedules the directory read off-thread; the children are NOT installed
    /// synchronously on the UI thread (the row count is unchanged immediately after the dispatch),
    /// and only after the executor parks do the children materialize.
    #[gpui::test]
    async fn expand_installs_children_off_thread(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let (view, vcx) = cx.add_window_view(|_w, cx| ExplorerView::new(ws, cx));
        let sub_id = view.read_with(vcx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "sub")
                .map(|r| r.id)
                .unwrap()
        });
        view.update(vcx, |v, _cx| v.selected = Some(sub_id));
        let before = view.read_with(vcx, |v, _| v.rows().len());
        view.update(vcx, |v, cx| v.do_expand_row(cx));
        // The expand must be DEFERRED to the background executor: nothing installs on the UI thread.
        let mid = view.read_with(vcx, |v, _| v.rows().len());
        assert_eq!(
            mid, before,
            "expand must NOT install children synchronously on the UI thread (B5)"
        );
        vcx.run_until_parked();
        let after = view.read_with(vcx, |v, _| v.rows().len());
        assert!(
            after > before,
            "children must install after the off-thread expand parks"
        );
        assert!(view.read_with(vcx, |v, _| v.workspace().is_expanded(sub_id)));
    }

    /// B5 epoch guard: an expand whose epoch is SUPERSEDED before its off-thread read parks must
    /// be DROPPED — its children never install — mirroring quick_open's
    /// `quick_open_drops_superseded_candidate_build`. We dispatch the off-thread expand of `sub`
    /// (advancing to epoch N), then advance the epoch again (simulating a newer expand/collapse/
    /// refresh that superseded it) BEFORE parking. When the stale epoch-N read completes on the UI
    /// thread, `install_if_current` returns false and `sub` is left un-expanded with no rows added.
    #[gpui::test]
    async fn superseded_expand_drops_its_children(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let (view, vcx) = cx.add_window_view(|_w, cx| ExplorerView::new(ws, cx));
        let sub_id = view.read_with(vcx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "sub")
                .map(|r| r.id)
                .unwrap()
        });
        view.update(vcx, |v, _cx| v.selected = Some(sub_id));
        let before = view.read_with(vcx, |v, _| v.rows().len());

        // Dispatch the off-thread expand (advances the epoch to N), then supersede it by advancing
        // the epoch AGAIN before the executor parks — as a newer expand/collapse/refresh would.
        view.update(vcx, |v, cx| v.do_expand_row(cx));
        view.update(vcx, |v, _cx| {
            v.advance_expand_epoch();
        });

        vcx.run_until_parked();

        // The stale (epoch-N) read completed but was superseded: no children installed, `sub`
        // is NOT in the expanded set.
        let after = view.read_with(vcx, |v, _| v.rows().len());
        assert_eq!(
            after, before,
            "a superseded expand must NOT install its children (epoch guard)"
        );
        assert!(
            !view.read_with(vcx, |v, _| v.workspace().is_expanded(sub_id)),
            "a superseded expand must NOT mark the dir expanded"
        );
    }

    /// B5: a single CLICK on a collapsed directory expands it OFF the UI thread too — nothing
    /// installs synchronously on the click; the children appear only after the executor parks.
    /// This proves the click gesture (not just keyboard/Enter) never runs `read_dir` on the UI
    /// thread.
    #[gpui::test]
    async fn click_expand_installs_children_off_thread(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};

        let ws = make_workspace();
        let (view, vcx) = cx.add_window_view(|_w, cx| ExplorerView::new(ws, cx));

        // `sub` is row 0 (dirs-first sort). Click its row with a single press.
        let sub_id = view.read_with(vcx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "sub")
                .map(|r| r.id)
                .unwrap()
        });
        assert_eq!(
            view.read_with(vcx, |v, _| v.rows().first().map(|r| r.id)),
            Some(sub_id)
        );

        let before = view.read_with(vcx, |v, _| v.rows().len());
        let ev = MouseDownEvent {
            position: point(px(8.0), px(4.0)), // row 0
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        };
        view.update_in(vcx, |v, window, cx| v.on_mouse_down(&ev, window, cx));

        // Nothing must install on the UI thread at click time (read is deferred).
        let mid = view.read_with(vcx, |v, _| v.rows().len());
        assert_eq!(
            mid, before,
            "a click-expand must NOT install children synchronously on the UI thread (B5)"
        );

        vcx.run_until_parked();
        let after = view.read_with(vcx, |v, _| v.rows().len());
        assert!(
            after > before,
            "children must install after the off-thread click-expand parks"
        );
        assert!(view.read_with(vcx, |v, _| v.workspace().is_expanded(sub_id)));
    }

    /// `set_filter("a")` narrows to rows whose names contain "a"; clearing restores the full set.
    #[gpui::test]
    fn filter_narrows_rows(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        let full_count = view.read_with(cx, |v, _| v.rows().len());
        assert!(full_count > 0, "full tree must have rows");

        view.update(cx, |v, cx| v.set_filter("a", cx));

        let filtered_count = view.read_with(cx, |v, _| v.rows().len());
        assert!(
            filtered_count < full_count,
            "filter 'a' must narrow rows: {full_count} → {filtered_count}"
        );

        // Every visible row must contain "a" (case-insensitive).
        view.read_with(cx, |v, _| {
            for row in v.rows() {
                assert!(
                    row.name.to_lowercase().contains('a'),
                    "row {:?} does not match filter 'a'",
                    row.name
                );
            }
        });

        // Clear filter: full count restored.
        view.update(cx, |v, cx| v.set_filter("", cx));
        let restored_count = view.read_with(cx, |v, _| v.rows().len());
        assert_eq!(
            restored_count, full_count,
            "clearing filter must restore full row count"
        );
    }

    /// Selecting a file row and dispatching `OpenSelected` emits exactly one `OpenPath` event
    /// with the file's absolute path.
    #[gpui::test]
    fn enter_on_file_emits_open_path(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Collect emitted events.
        // `App::subscribe` (not `TestAppContext::subscribe`) provides a subscription from outside
        // an entity context. The handler receives `(Entity<V>, &Event, &mut App)`.
        let received: std::rc::Rc<std::cell::RefCell<Vec<ExplorerEvent>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let received_clone = received.clone();
        cx.update(|app| {
            app.subscribe(&view, move |_entity, ev: &ExplorerEvent, _app| {
                received_clone.borrow_mut().push(ev.clone());
            })
            .detach();
        });

        // Select the first file row (a.rs at index 0 in dirs-first, then alpha sort).
        let (file_id, file_path) = view.read_with(cx, |v, _| {
            let file_row = v
                .rows()
                .iter()
                .find(|r| r.kind == FileKind::File)
                .expect("must have at least one file row");
            let path = v
                .workspace()
                .get(file_row.id)
                .expect("node must exist")
                .path
                .clone();
            (file_row.id, path)
        });

        view.update(cx, |v, _cx| v.selected = Some(file_id));

        // Open the selected file.
        view.update(cx, |v, cx| v.do_open_selected(cx));

        cx.run_until_parked();

        let events = received.borrow();
        assert_eq!(events.len(), 1, "exactly one OpenPath event expected");
        match &events[0] {
            ExplorerEvent::OpenPath(path) => {
                assert_eq!(path, &file_path, "emitted path must match the file's path");
            }
            other => panic!("expected OpenPath, got {other:?}"),
        }
    }

    /// Selecting the collapsed `sub` dir and dispatching `OpenSelected` expands it (toggle);
    /// a second dispatch collapses it. No `OpenPath` event is emitted.
    #[gpui::test]
    fn enter_on_dir_toggles(cx: &mut gpui::TestAppContext) {
        let ws = make_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Collect events to verify no OpenPath is emitted.
        let received: std::rc::Rc<std::cell::RefCell<Vec<ExplorerEvent>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let received_clone = received.clone();
        cx.update(|app| {
            app.subscribe(&view, move |_entity, ev: &ExplorerEvent, _app| {
                received_clone.borrow_mut().push(ev.clone());
            })
            .detach();
        });

        let sub_id = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "sub")
                .map(|r| r.id)
                .expect("sub dir must be in rows")
        });

        let rows_before = view.read_with(cx, |v, _| v.rows().len());

        // First open: expand (async off-thread read — B5; drain on park).
        view.update(cx, |v, _cx| v.selected = Some(sub_id));
        view.update(cx, |v, cx| v.do_open_selected(cx));
        cx.run_until_parked();

        let rows_expanded = view.read_with(cx, |v, _| v.rows().len());
        assert!(
            rows_expanded > rows_before,
            "first Enter on dir must expand it"
        );

        // Second open: collapse.
        view.update(cx, |v, _cx| v.selected = Some(sub_id));
        view.update(cx, |v, cx| v.do_open_selected(cx));

        let rows_collapsed = view.read_with(cx, |v, _| v.rows().len());
        assert_eq!(
            rows_collapsed, rows_before,
            "second Enter on dir must collapse it"
        );

        cx.run_until_parked();

        // No OpenPath events.
        assert!(
            received.borrow().is_empty(),
            "no OpenPath events should be emitted for dir toggle"
        );
    }

    // ── Mutation + dedup tests ─────────────────────────────────────────────────

    use lini_fs::{WatchEvent, WatchKind};

    /// Workspace for mutation tests: root/src (dir) + root/a.rs + root/b.rs.
    fn mutation_workspace() -> Workspace {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.create_dir(Path::new("/root/src")).unwrap();
        fs.write(Path::new("/root/a.rs"), b"").unwrap();
        fs.write(Path::new("/root/b.rs"), b"").unwrap();
        Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore))
    }

    /// `create_file` on an expanded dir adds a row and selects the new node.
    #[gpui::test]
    fn create_file_adds_row_and_selects(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Select and expand the `src` dir.
        let src_id = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "src")
                .map(|r| r.id)
                .unwrap()
        });
        view.update(cx, |v, _cx| v.selected = Some(src_id));
        view.update(cx, |v, cx| v.do_expand_row(cx));
        cx.run_until_parked(); // async off-thread expand (B5) installs children on park

        let rows_before = view.read_with(cx, |v, _| v.rows().len());

        view.update(cx, |v, cx| v.create_file("lib.rs", cx).unwrap());

        let rows_after = view.read_with(cx, |v, _| v.rows().len());
        assert!(rows_after > rows_before, "create_file must add a row");

        let found = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "lib.rs"));
        assert!(found, "lib.rs must appear in rows");

        let sel_name = view.read_with(cx, |v, _| {
            v.selected()
                .and_then(|id| v.workspace().get(id))
                .map(|n| n.name.clone())
        });
        assert_eq!(
            sel_name.as_deref(),
            Some("lib.rs"),
            "new node must be selected"
        );
    }

    /// `create_file` with a file selected uses the file's parent as the target directory.
    #[gpui::test]
    fn create_file_uses_parent_when_file_selected(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Select a.rs (a file at root level).
        let a_id = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "a.rs")
                .map(|r| r.id)
                .unwrap()
        });
        view.update(cx, |v, _cx| v.selected = Some(a_id));

        view.update(cx, |v, cx| v.create_file("new.rs", cx).unwrap());

        let found = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "new.rs"));
        assert!(found, "new.rs must appear at root level (sibling of a.rs)");
    }

    /// `create_folder` on an expanded dir adds a directory row and selects it.
    #[gpui::test]
    fn create_folder_adds_row_and_selects(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        let rows_before = view.read_with(cx, |v, _| v.rows().len());

        // Nothing selected → parent defaults to root.
        view.update(cx, |v, _cx| v.selected = None);
        view.update(cx, |v, cx| v.create_folder("tests", cx).unwrap());

        let rows_after = view.read_with(cx, |v, _| v.rows().len());
        assert!(rows_after > rows_before, "create_folder must add a row");

        let found = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .any(|r| r.name == "tests" && r.kind == FileKind::Dir)
        });
        assert!(found, "tests dir must appear in rows");
    }

    /// `rename_selected` changes the selected node's name in the row cache.
    #[gpui::test]
    fn rename_selected_changes_name(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        let a_id = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "a.rs")
                .map(|r| r.id)
                .unwrap()
        });
        view.update(cx, |v, _cx| v.selected = Some(a_id));

        view.update(cx, |v, cx| v.rename_selected("alpha.rs", cx).unwrap());

        let found_old = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "a.rs"));
        let found_new = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "alpha.rs"));
        assert!(!found_old, "old name a.rs must be gone");
        assert!(found_new, "new name alpha.rs must appear");
    }

    /// `delete_selected` removes the node from the row cache.
    #[gpui::test]
    fn delete_selected_removes_row(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        let a_id = view.read_with(cx, |v, _| {
            v.rows()
                .iter()
                .find(|r| r.name == "a.rs")
                .map(|r| r.id)
                .unwrap()
        });
        view.update(cx, |v, _cx| v.selected = Some(a_id));

        view.update(cx, |v, cx| v.delete_selected(cx).unwrap());

        let still_there = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "a.rs"));
        assert!(!still_there, "a.rs must be gone after delete");
    }

    /// After `create_file`, feeding the OS-watcher echo via `apply_watch_events`
    /// leaves exactly one row — proving the dedup at the view layer.
    #[gpui::test]
    fn create_file_single_row_after_echo(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        view.update(cx, |v, cx| v.create_file("z.rs", cx).unwrap());

        // Simulate the OS-watcher echo via the public seam.
        view.update(cx, |v, cx| {
            v.apply_watch_events(
                &[WatchEvent {
                    path: std::path::PathBuf::from("/root/z.rs"),
                    kind: WatchKind::Created,
                }],
                cx,
            );
        });

        let count = view.read_with(cx, |v, _| {
            v.rows().iter().filter(|r| r.name == "z.rs").count()
        });
        assert_eq!(count, 1, "exactly one z.rs row after echo");
    }

    /// m12: when the open-time root expand fails (here `/root` doesn't exist yet),
    /// the explorer starts empty but must self-heal — once the directory becomes
    /// readable and any watch event arrives, the retry in `apply_watch_events`
    /// re-expands the root and the tree populates instead of staying empty forever.
    #[gpui::test]
    fn empty_root_self_heals_on_watch_event(cx: &mut gpui::TestAppContext) {
        let fs = InMemoryFs::new();
        let fs_clone = fs.clone();
        // `/root` deliberately does not exist yet → the initial expand fails.
        let ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        assert_eq!(
            view.read_with(cx, |v, _| v.rows().len()),
            0,
            "explorer must start empty when the open-time expand fails"
        );

        // The directory becomes readable and a file appears.
        fs_clone.create_dir(Path::new("/root")).unwrap();
        fs_clone.write(Path::new("/root/a.rs"), b"").unwrap();

        view.update(cx, |v, cx| {
            v.apply_watch_events(
                &[WatchEvent {
                    path: std::path::PathBuf::from("/root/a.rs"),
                    kind: WatchKind::Created,
                }],
                cx,
            );
        });

        assert!(
            view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "a.rs")),
            "explorer must self-heal and show a.rs after the watch event"
        );
    }

    /// An external event (path not created by any op) merges into the tree.
    #[gpui::test]
    fn external_event_merges_into_view(cx: &mut gpui::TestAppContext) {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.write(Path::new("/root/a.rs"), b"").unwrap();
        let fs_clone = fs.clone();
        let ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Seed the external file into the underlying provider so metadata() resolves.
        fs_clone.write(Path::new("/root/external.rs"), b"").unwrap();

        view.update(cx, |v, cx| {
            v.apply_watch_events(
                &[WatchEvent {
                    path: std::path::PathBuf::from("/root/external.rs"),
                    kind: WatchKind::Created,
                }],
                cx,
            );
        });

        let found = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "external.rs"));
        assert!(
            found,
            "external.rs must appear after external Created event"
        );
    }

    /// m13: the watcher pump coalesces a burst into a single `apply_watch_events` call carrying many
    /// events. This guards that batch contract: several Created events applied in ONE call all land.
    #[gpui::test]
    fn coalesced_burst_applies_every_event(cx: &mut gpui::TestAppContext) {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        let fs_clone = fs.clone();
        let ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // A bulk change (e.g. a branch switch) writes several files; the provider sees them all.
        for name in ["x.rs", "y.rs", "z.rs"] {
            fs_clone
                .write(Path::new(&format!("/root/{name}")), b"")
                .unwrap();
        }

        // The pump would deliver these as ONE coalesced batch — apply them in a single call.
        view.update(cx, |v, cx| {
            v.apply_watch_events(
                &[
                    WatchEvent {
                        path: std::path::PathBuf::from("/root/x.rs"),
                        kind: WatchKind::Created,
                    },
                    WatchEvent {
                        path: std::path::PathBuf::from("/root/y.rs"),
                        kind: WatchKind::Created,
                    },
                    WatchEvent {
                        path: std::path::PathBuf::from("/root/z.rs"),
                        kind: WatchKind::Created,
                    },
                ],
                cx,
            );
        });

        let names: Vec<String> =
            view.read_with(cx, |v, _| v.rows().iter().map(|r| r.name.clone()).collect());
        for name in ["x.rs", "y.rs", "z.rs"] {
            assert!(
                names.iter().any(|n| n == name),
                "{name} must appear after the coalesced burst; got {names:?}"
            );
        }
    }

    /// `reveal` on a direct root child (depth 1) requires NO sub-dir expansion — just
    /// selects the node.  Verifies the ancestor-walk works at the minimum nesting depth.
    #[gpui::test]
    fn reveal_direct_root_child_selects_it(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace(); // /root, /root/src (dir), /root/a.rs, /root/b.rs
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // a.rs is a direct child of /root — no ancestor expansion needed.
        view.update(cx, |v, cx| {
            v.reveal(Path::new("/root/a.rs"), cx);
        });

        let selected_name = view.read_with(cx, |v, _| {
            v.selected()
                .and_then(|id| v.workspace().get(id))
                .map(|n| n.name.clone())
        });
        assert_eq!(
            selected_name.as_deref(),
            Some("a.rs"),
            "reveal on a direct root child must select it"
        );
        // a.rs must be visible in the row cache.
        let visible = view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "a.rs"));
        assert!(visible, "a.rs must appear in rows after reveal");
    }

    /// `reveal` on a path that is NOT under the workspace root is a structural no-op:
    /// `node_at_path` returns `None`, `selected` is set to `None` inside `reveal`, and
    /// `rebuild_rows` then resets it to the first visible row (since `None` is never
    /// `sel_present`).  The row cache must be unchanged (same rows, non-empty).
    #[gpui::test]
    fn reveal_path_not_under_root_is_noop(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Capture the first row id and the full row list before reveal.
        let (first_row_id, rows_before) = view.read_with(cx, |v, _| {
            let rows = v.rows();
            let first = rows.first().map(|r| r.id);
            let names: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
            (first, names)
        });

        // Reveal a path outside /root — workspace root is /root, so /elsewhere/… is foreign.
        view.update(cx, |v, cx| {
            v.reveal(Path::new("/elsewhere/some/file.txt"), cx);
        });

        let sel_after = view.read_with(cx, |v, _| v.selected());

        // The real contract: `node_at_path` returns None → `rebuild_rows` clamps `selected`
        // to the first visible row (not None, not some arbitrary other node).
        assert_eq!(
            sel_after, first_row_id,
            "after revealing an off-root path, selection must be reset to the first row \
             (rebuild_rows clamps None → first visible row)"
        );

        // Row list must be structurally unchanged.
        let rows_after: Vec<String> =
            view.read_with(cx, |v, _| v.rows().iter().map(|r| r.name.clone()).collect());
        assert_eq!(
            rows_after, rows_before,
            "row cache must be identical after a no-op reveal (no tree mutations)"
        );
    }

    /// `clamp_scroll` keeps `scroll_top_rows` in `[0, max(0, rows − viewport)]`.
    /// Exercised by directly writing `scroll_top_rows` to an out-of-range value
    /// and triggering `rebuild_rows` (which always re-clamps the offset). The final
    /// clamped value is read back through the public `scroll_top_rows` field.
    #[gpui::test]
    fn clamp_scroll_bounds_to_valid_window(cx: &mut gpui::TestAppContext) {
        // 10 files so max_scroll = 10 − 4 = 6 when viewport = 4 rows.
        let fs = lini_fs::InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        for i in 0..10usize {
            fs.write(Path::new(&format!("/root/f{i:02}.rs")), b"")
                .unwrap();
        }
        let ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Set viewport to 4 rows so max_scroll = 10 − 4 = 6.
        view.update(cx, |v, _cx| v.viewport_rows.set(4.0));

        // Manually set scroll_top_rows above the maximum and trigger rebuild_rows via
        // set_filter("", cx) which rebuilds without changing the row count.

        // ── clamp high ───────────────────────────────────────────────────
        view.update(cx, |v, cx| {
            v.scroll_top_rows = 100.0; // way out of range
            v.set_filter("", cx); // rebuild_rows → clamp_scroll runs
        });
        let top_clamped_high = view.read_with(cx, |v, _| v.scroll_top_rows);
        assert_eq!(
            top_clamped_high, 6.0,
            "scroll must clamp to rows − viewport = 6 (got {top_clamped_high})"
        );

        // ── clamp low ────────────────────────────────────────────────────
        view.update(cx, |v, cx| {
            v.scroll_top_rows = -5.0; // below 0
            v.set_filter("", cx);
        });
        let top_clamped_low = view.read_with(cx, |v, _| v.scroll_top_rows);
        assert_eq!(
            top_clamped_low, 0.0,
            "scroll must clamp to 0 when negative (got {top_clamped_low})"
        );

        // ── in-range value is untouched ───────────────────────────────────
        view.update(cx, |v, cx| {
            v.scroll_top_rows = 3.0; // within [0, 6]
            v.set_filter("", cx);
        });
        let top_in_range = view.read_with(cx, |v, _| v.scroll_top_rows);
        assert_eq!(
            top_in_range, 3.0,
            "an in-range scroll offset must not be altered (got {top_in_range})"
        );
    }

    /// `reveal` expands ancestors and selects the target node.
    #[gpui::test]
    fn reveal_expands_ancestors_and_selects(cx: &mut gpui::TestAppContext) {
        let ws = mutation_workspace();
        let view = cx.new(|cx| ExplorerView::new(ws, cx));

        // Expand src and create a nested file.
        let src_id = view.read_with(cx, |v, _| {
            v.workspace().node_at_path(Path::new("/root/src")).unwrap()
        });
        view.update(cx, |v, _cx| v.selected = Some(src_id));
        view.update(cx, |v, cx| v.do_expand_row(cx));
        cx.run_until_parked(); // async off-thread expand (B5) installs children on park
        view.update(cx, |v, cx| v.create_file("nested.rs", cx).unwrap());

        // Collapse src so nested.rs becomes hidden.
        view.update(cx, |v, _cx| v.selected = Some(src_id));
        view.update(cx, |v, cx| v.do_collapse_row(cx));

        let visible_before =
            view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "nested.rs"));
        assert!(
            !visible_before,
            "nested.rs must not be visible before reveal"
        );

        // Reveal the nested file.
        view.update(cx, |v, cx| {
            v.reveal(Path::new("/root/src/nested.rs"), cx);
        });

        let selected_name = view.read_with(cx, |v, _| {
            v.selected()
                .and_then(|id| v.workspace().get(id))
                .map(|n| n.name.clone())
        });
        assert_eq!(
            selected_name.as_deref(),
            Some("nested.rs"),
            "reveal must select nested.rs"
        );

        let visible_after =
            view.read_with(cx, |v, _| v.rows().iter().any(|r| r.name == "nested.rs"));
        assert!(visible_after, "nested.rs must be visible after reveal");
    }
}

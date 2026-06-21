//! `ExplorerView` — the GPUI `Render` view for the file-explorer tree (Task 12, Phase 4).
// The `actions!` macro generates public unit structs without doc comments. We suppress
// `missing_docs` here rather than writing trivial `/// Action.` comments for every action.
#![allow(missing_docs)]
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
//!   via `eprintln!`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    actions, div, prelude::*, App, Context, FocusHandle, Focusable, IntoElement, KeyBinding,
    Render, Window,
};
use lini_fs::{FileKind, NodeId, VisibleRow, Workspace};

use crate::explorer::ExplorerElement;

// ── Actions ────────────────────────────────────────────────────────────────────

actions!(
    explorer,
    [SelectUp, SelectDown, ExpandRow, CollapseRow, OpenSelected]
);

/// Build the hardcoded Phase-4 keymap for the explorer panel.
///
/// Bindings are scoped to the `"Explorer"` key context so they do not interfere
/// with editor or global bindings.
pub fn explorer_keymap() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("up", SelectUp, Some("Explorer")),
        KeyBinding::new("down", SelectDown, Some("Explorer")),
        KeyBinding::new("left", CollapseRow, Some("Explorer")),
        KeyBinding::new("right", ExpandRow, Some("Explorer")),
        KeyBinding::new("enter", OpenSelected, Some("Explorer")),
    ]
}

// ── ExplorerEvent ─────────────────────────────────────────────────────────────

/// Events emitted by [`ExplorerView`].
#[derive(Clone, Debug)]
pub enum ExplorerEvent {
    /// The user confirmed a file selection; the workbench should open this path.
    OpenPath(std::path::PathBuf),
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
    /// Pre-computed (and optionally filtered) flat row list. Shared with `ExplorerElement`
    /// via cheap `Rc` clone; never rebuilt inside `render`.
    rows_cache: Rc<Vec<VisibleRow>>,
    /// Keyboard focus handle (minted once in `new`; tracked in `render`).
    focus: FocusHandle,
}

impl gpui::EventEmitter<ExplorerEvent> for ExplorerView {}

impl ExplorerView {
    /// Construct a new `ExplorerView` over `workspace`.
    ///
    /// The root directory is expanded immediately so the tree is non-empty on first
    /// render. `selected` is set to the first visible row (if any). `cx.focus_handle()`
    /// mints the keyboard focus handle.
    pub fn new(mut workspace: Workspace, cx: &mut Context<Self>) -> Self {
        // Expand the root so the tree has content on first render.
        if let Err(e) = workspace.expand(workspace.root_id()) {
            eprintln!("explorer: failed to expand root on open: {e}");
        }

        let rows = workspace.flatten();
        let first_id = rows.first().map(|r| r.id);

        let mut this = Self {
            workspace,
            selected: first_id,
            filter: String::new(),
            scroll_top_rows: 0.0,
            viewport_rows: Rc::new(Cell::new(1.0)),
            rows_cache: Rc::new(rows),
            focus: cx.focus_handle(),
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
            cx.notify();
        }
    }

    /// Right-arrow: no-op when filter is active (tree mutations require the full tree).
    ///
    /// Otherwise:
    /// - collapsed dir → expand → rebuild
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
                // Collapsed dir: expand it.
                if let Err(e) = self.workspace.expand(sel) {
                    eprintln!("explorer: expand failed: {e}");
                    return;
                }
                self.rebuild_rows();
                cx.notify();
            }
            Some(child) => {
                // Already expanded: move to first child.
                self.selected = Some(child);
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
                if let Err(e) = self.workspace.toggle(sel) {
                    eprintln!("explorer: toggle failed: {e}");
                    return;
                }
                self.rebuild_rows();
                cx.notify();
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
}

impl Focusable for ExplorerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ExplorerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Explorer")
            .on_action(cx.listener(Self::on_select_up))
            .on_action(cx.listener(Self::on_select_down))
            .on_action(cx.listener(Self::on_expand_row))
            .on_action(cx.listener(Self::on_collapse_row))
            .on_action(cx.listener(Self::on_open_selected))
            .child(ExplorerElement::new(
                self.rows_cache.clone(),
                self.scroll_top_rows,
                self.selected,
                self.viewport_rows.clone(),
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
        Workspace::open(PathBuf::from("/root"), Box::new(fs), Box::new(NoIgnore))
    }

    // ── Tests ─────────────────────────────────────────────────────────────────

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

        // Expand: sub's children should appear.
        view.update(cx, |v, cx| v.do_expand_row(cx));

        let rows_after_expand = view.read_with(cx, |v, _| v.rows().len());
        assert!(
            rows_after_expand > rows_before,
            "expand must add rows: {rows_before} → {rows_after_expand}"
        );

        // The workspace expanded set must contain sub.
        let sub_expanded = view.read_with(cx, |v, _| v.workspace().expanded.contains(&sub_id));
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

        // First open: expand.
        view.update(cx, |v, _cx| v.selected = Some(sub_id));
        view.update(cx, |v, cx| v.do_open_selected(cx));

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
}

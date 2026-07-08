//! Recursive split-pane layout: pure `Splits`/`SplitTree` model + the gpui `SplitView` shell.
//!
//! # Architecture (mirrors the `projection`/`element` seam in `lini-editor`)
//!
//! The file is divided into two clearly-separated zones:
//!
//! ```text
//! ┌─────────────────────────────────────────────────────────────┐
//! │  PURE ZONE  (no `gpui` import, headlessly proptestable)     │
//! │  PaneId · Axis · SplitTree · Splits                         │
//! └─────────────────────────────────────────────────────────────┘
//! ┌─────────────────────────────────────────────────────────────┐
//! │  GPUI ZONE  (render edge only)                              │
//! │  SplitView — maps PaneId → Entity<Pane>, renders flex tree  │
//! └─────────────────────────────────────────────────────────────┘
//! ```
//!
//! The pure zone holds **no** `use gpui` statement.  All geometry/structure logic lives there,
//! deterministic and testable on any CI runner that cannot open a GPU window.  The `SplitView`
//! translates the abstract `PaneId` leaves into live `Entity<Pane>` handles and recursively
//! renders them as nested flexbox.
//!
//! ## "Two views, one buffer" invariant
//!
//! When the user splits a pane showing file X, the new pane opens the **same `Entity<Document>`**
//! (deduplication is enforced by `BufferStore::open`).  An edit in either view mutates the shared
//! entity; every `Entity<Pane>` observing that entity re-renders automatically via `cx.observe`.

// ═══════════════════════════════════════════════════════════════════════════════
// PURE ZONE — zero gpui imports; compiles + proptests headlessly.
// ═══════════════════════════════════════════════════════════════════════════════

/// Stable identifier for a pane leaf in the split tree.
///
/// Minted by [`Splits`]; the gpui [`SplitView`] maps each `PaneId` to an
/// `Entity<Pane>`.  Ids are never reused within the lifetime of a `Splits`
/// instance: a monotonically incrementing `u32` counter guarantees uniqueness.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct PaneId(pub u32);

/// Split orientation.
///
/// - `Horizontal` — the two child panes are arranged left↔right (side by side).
/// - `Vertical`   — the two child panes are arranged top↔bottom (stacked).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    /// Panes placed side by side (left pane | right pane).
    Horizontal,
    /// Panes stacked (top pane / bottom pane).
    Vertical,
}

/// A binary split tree.
///
/// Each interior node splits two subtrees along an [`Axis`].  Leaf nodes hold a
/// single [`PaneId`].  The tree is always non-empty — [`Splits`] never removes
/// the last leaf.
///
/// `SplitTree` is intentionally private; callers interact exclusively through
/// [`Splits`].
enum SplitTree {
    /// A single pane leaf.
    Leaf(PaneId),
    /// An interior split node: two subtrees along `axis`.
    Split {
        /// The orientation of this split.
        axis: Axis,
        /// The first (left or top) subtree.
        first: Box<SplitTree>,
        /// The second (right or bottom) subtree.
        second: Box<SplitTree>,
    },
}

impl SplitTree {
    /// Collect all leaf `PaneId`s in left-to-right (depth-first pre-order) rendering order.
    fn leaves(&self, out: &mut Vec<PaneId>) {
        match self {
            SplitTree::Leaf(id) => out.push(*id),
            SplitTree::Split { first, second, .. } => {
                first.leaves(out);
                second.leaves(out);
            }
        }
    }

    /// Return `true` if `id` is a leaf anywhere in this subtree.
    fn contains(&self, id: PaneId) -> bool {
        match self {
            SplitTree::Leaf(leaf) => *leaf == id,
            SplitTree::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    /// Replace the leaf `target` with `replacement`, consuming `self`.
    ///
    /// Returns `Some(new_tree)` if the replacement was made, `None` if `target`
    /// was not found.
    fn replace_leaf(self, target: PaneId, replacement: SplitTree) -> Option<SplitTree> {
        match self {
            SplitTree::Leaf(id) if id == target => Some(replacement),
            SplitTree::Leaf(_) => None,
            SplitTree::Split {
                axis,
                first,
                second,
            } => {
                // Try first subtree.
                if first.contains(target) {
                    let new_first = first.replace_leaf(target, replacement)?;
                    Some(SplitTree::Split {
                        axis,
                        first: Box::new(new_first),
                        second,
                    })
                } else {
                    let new_second = second.replace_leaf(target, replacement)?;
                    Some(SplitTree::Split {
                        axis,
                        first,
                        second: Box::new(new_second),
                    })
                }
            }
        }
    }

    /// Remove the leaf `target` and collapse the parent into the sibling subtree.
    ///
    /// Returns `(new_tree, leftmost_of_sibling)` on success, where
    /// `leftmost_of_sibling` is the leftmost leaf of the collapsed-in sibling
    /// subtree (used as the new focus).  Returns `None` if `target` was not
    /// found or this node *is* the target (single-leaf tree — caller guards).
    fn remove_leaf(self, target: PaneId) -> Option<(SplitTree, PaneId)> {
        match self {
            // The root is the target itself — caller must guard: never remove the last pane.
            SplitTree::Leaf(_) => None,
            SplitTree::Split {
                axis,
                first,
                second,
            } => {
                if first.contains(target) {
                    // Target is somewhere in `first`.
                    if let SplitTree::Leaf(_) = *first {
                        // `first` IS the target leaf — collapse to `second`.
                        let focus = second.leftmost();
                        Some((*second, focus))
                    } else {
                        // Target is deeper inside `first` — recurse.
                        let (new_first, focus) = first.remove_leaf(target)?;
                        Some((
                            SplitTree::Split {
                                axis,
                                first: Box::new(new_first),
                                second,
                            },
                            focus,
                        ))
                    }
                } else if second.contains(target) {
                    // Target is somewhere in `second`.
                    if let SplitTree::Leaf(_) = *second {
                        // `second` IS the target leaf — collapse to `first`.
                        let focus = first.leftmost();
                        Some((*first, focus))
                    } else {
                        let (new_second, focus) = second.remove_leaf(target)?;
                        Some((
                            SplitTree::Split {
                                axis,
                                first,
                                second: Box::new(new_second),
                            },
                            focus,
                        ))
                    }
                } else {
                    None
                }
            }
        }
    }

    /// Return the leftmost (first in rendering order) leaf `PaneId` in this subtree.
    fn leftmost(&self) -> PaneId {
        match self {
            SplitTree::Leaf(id) => *id,
            SplitTree::Split { first, .. } => first.leftmost(),
        }
    }
}

/// The split layout: a binary tree of pane leaves plus focus tracking and an id counter.
///
/// All operations are pure (no I/O, no GPUI) and total: they never panic in
/// well-typed use.  The only operation that can be a no-op is [`Splits::close_focused`]
/// when the tree has exactly one leaf (never close the last pane).
pub struct Splits {
    /// The root of the binary split tree.
    root: SplitTree,
    /// The currently focused pane.
    focused: PaneId,
    /// Monotonic counter for minting new `PaneId`s; starts at 1 (id 0 is the initial pane).
    next_id: u32,
}

impl Splits {
    /// Create a new `Splits` with a single focused pane.
    ///
    /// The caller supplies the initial [`PaneId`]; by convention this is `PaneId(0)`.
    /// The counter is set to `1` so the next [`split`](Self::split) call mints `PaneId(1)`.
    pub fn new(first: PaneId) -> Self {
        Self {
            root: SplitTree::Leaf(first),
            focused: first,
            next_id: 1,
        }
    }

    /// Split the focused pane along `axis`, creating a new pane to the right/below.
    ///
    /// The focused `Leaf` is replaced with:
    /// ```text
    /// Split { axis, first: Leaf(focused), second: Leaf(new) }
    /// ```
    /// Focus moves to the newly minted pane.  Returns the new [`PaneId`].
    pub fn split(&mut self, axis: Axis) -> PaneId {
        // The whole design rests on `focused` always being a present leaf. If a future
        // change ever violates that, `replace_leaf` below returns `None` and the tree
        // would silently collapse to a single leaf — so make the violation loud in dev.
        debug_assert!(
            self.root.contains(self.focused),
            "focus invariant violated entering split: {:?} not in tree",
            self.focused
        );
        let new_id = PaneId(self.next_id);
        // Monotonic and never reset, so a freshly minted id can never collide with a
        // present one (every present id is < next_id). 2^32 splits in one interactive
        // session is unreachable, so the `checked_add` failure is a documented invariant:
        // we panic loudly rather than silently wrapping `next_id` back onto a live id.
        #[allow(clippy::expect_used)]
        let next = self.next_id.checked_add(1).expect("PaneId space exhausted");
        self.next_id = next;

        let focused = self.focused;
        let replacement = SplitTree::Split {
            axis,
            first: Box::new(SplitTree::Leaf(focused)),
            second: Box::new(SplitTree::Leaf(new_id)),
        };

        // SAFETY: `focused` is always a present leaf (invariant), so replace_leaf succeeds.
        if let Some(new_root) = std::mem::replace(&mut self.root, SplitTree::Leaf(focused))
            .replace_leaf(focused, replacement)
        {
            self.root = new_root;
        }

        self.focused = new_id;
        new_id
    }

    /// Close the focused pane and collapse its parent split into the sibling subtree.
    ///
    /// The survivor focus rule: **leftmost leaf of the collapsed-in sibling subtree**.
    /// When the focused pane is the left child of a split, the sibling is `second`
    /// (right/below) and the leftmost leaf of that subtree becomes the new focus.
    /// When the focused pane is the right child, the sibling is `first` (left/above)
    /// and again the leftmost leaf is chosen.  This is deterministic and O(depth).
    ///
    /// Returns `Some(new_focused_id)` on success, `None` when the tree has exactly
    /// one leaf — the last pane is never closed.
    pub fn close_focused(&mut self) -> Option<PaneId> {
        debug_assert!(
            self.root.contains(self.focused),
            "focus invariant violated entering close_focused: {:?} not in tree",
            self.focused
        );
        // Guard: never close the last pane.
        let panes = self.panes();
        if panes.len() <= 1 {
            return None;
        }

        let focused = self.focused;
        // Take ownership of the root, leaving a temporary placeholder.
        let root = std::mem::replace(&mut self.root, SplitTree::Leaf(focused));

        match root.remove_leaf(focused) {
            Some((new_root, new_focus)) => {
                self.root = new_root;
                self.focused = new_focus;
                Some(new_focus)
            }
            None => {
                // Should not happen given invariants, but restore the root safely.
                self.root = SplitTree::Leaf(focused);
                None
            }
        }
    }

    /// Focus the pane identified by `id`.
    ///
    /// Returns `true` if `id` is a present leaf and focus changed (or was already
    /// on `id`), `false` if `id` is not in the tree.
    pub fn focus(&mut self, id: PaneId) -> bool {
        if self.root.contains(id) {
            self.focused = id;
            true
        } else {
            false
        }
    }

    /// Return the currently focused [`PaneId`].
    pub fn focused(&self) -> PaneId {
        self.focused
    }

    /// Return all pane ids in left-to-right rendering order (depth-first, first-before-second).
    pub fn panes(&self) -> Vec<PaneId> {
        let mut out = Vec::new();
        self.root.leaves(&mut out);
        out
    }

    /// Return `true` if `id` is a present leaf in the tree.
    pub fn contains(&self, id: PaneId) -> bool {
        self.root.contains(id)
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// GPUI ZONE — render edge; maps PaneId → Entity<Pane> and renders nested flex.
// ═══════════════════════════════════════════════════════════════════════════════

use std::collections::HashMap;

use gpui::{
    div, prelude::*, AnyElement, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render,
    Window,
};

use crate::buffer_store::{BufferStore, WorkbenchError};
use crate::pane::Pane;

// Private module: the `actions!`-generated unit structs stay off the crate's public surface.
mod actions {
    gpui::actions!(splits, [SplitRight, SplitDown, ClosePane]);
}
use actions::{ClosePane, SplitDown, SplitRight};

/// The split-pane keymap (bound in the `"Splits"` key context). Without these bindings the split
/// feature is unreachable in the binary — a real user could never create a second pane (M6).
///
/// Retained as the Task-17 migration snapshot oracle. Production compiles the data-driven keymap
/// via [`bind_command`].
pub fn splits_keymap() -> Vec<gpui::KeyBinding> {
    use gpui::KeyBinding;
    vec![
        KeyBinding::new("cmd-\\", SplitRight, Some("Splits")),
        KeyBinding::new("cmd-shift-\\", SplitDown, Some("Splits")),
        KeyBinding::new("cmd-alt-w", ClosePane, Some("Splits")),
    ]
}

/// Compile one data-driven binding for a `splits.*` command into a gpui [`KeyBinding`].
///
/// Returns `None` for any id this surface does not own. `context` is the gpui key-context the
/// caller derived from the binding's `when`-clause (normally `Some("Splits")`). The splits half of
/// the Task-17 registration table; the `actions!` structs stay private to this module.
pub fn bind_command(
    command: &str,
    keystroke: &str,
    context: Option<&str>,
) -> Option<gpui::KeyBinding> {
    use gpui::KeyBinding;
    Some(match command {
        "splits.splitRight" => KeyBinding::new(keystroke, SplitRight, context),
        "splits.splitDown" => KeyBinding::new(keystroke, SplitDown, context),
        "splits.closePane" => KeyBinding::new(keystroke, ClosePane, context),
        _ => return None,
    })
}

/// The gpui render shell for a recursive split-pane layout.
///
/// `SplitView` owns the abstract [`Splits`] tree and a `HashMap<PaneId, Entity<Pane>>`
/// that maps each leaf identifier to a live GPUI pane.  The render step walks the
/// `Splits` tree and emits nested `div().flex()` elements that mirror the tree shape.
///
/// ## "Two views, one buffer"
///
/// When [`split_focused`](SplitView::split_focused) is called, the new pane opens the
/// same file as the previously-focused pane.  Because [`BufferStore::open`] deduplicates
/// by canonical path, both panes receive the **same `Entity<Document>`** — edits in one
/// view are immediately visible in the other (GPUI entity model; `cx.observe` already
/// wires up per-pane re-renders in `Pane::open`).
pub struct SplitView {
    /// The abstract split tree (pure; no GPUI).
    splits: Splits,
    /// Live pane entities, keyed by their tree id.
    panes: HashMap<PaneId, Entity<Pane>>,
    /// The shared document registry, forwarded to every new `Pane`.
    store: Entity<BufferStore>,
    /// Focus handle for the `SplitView` container element.
    focus: FocusHandle,
}

impl SplitView {
    /// Create a `SplitView` with a single empty pane.
    ///
    /// Mints `PaneId(0)`, creates one `Entity<Pane>` over `store`, initializes
    /// the [`Splits`] tree, and inserts the mapping.
    pub fn new(store: Entity<BufferStore>, cx: &mut Context<Self>) -> Self {
        let initial_id = PaneId(0);
        let pane = cx.new(|cx| Pane::new(store.clone(), cx));

        let mut panes = HashMap::new();
        panes.insert(initial_id, pane);

        Self {
            splits: Splits::new(initial_id),
            panes,
            store,
            focus: cx.focus_handle(),
        }
    }

    /// Split the currently-focused pane along `axis`.
    ///
    /// A new `Entity<Pane>` is created and, if the focused pane has an active
    /// file, that file is opened in the new pane.  Because `BufferStore::open`
    /// deduplicates by canonical path, both panes share **one** `Entity<Document>`.
    ///
    /// `window` is required to forward to `Pane::open` (GPUI keyboard focus routing).
    pub fn split_focused(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        // Snapshot the old focused id BEFORE the split mutates it.
        let old_focused_id = self.splits.focused();

        // Read the active path from the old focused pane while we still have it in scope.
        let active_path: Option<std::path::PathBuf> = self
            .panes
            .get(&old_focused_id)
            .and_then(|pane_entity| pane_entity.read(cx).active_path().map(|p| p.to_path_buf()));

        // Perform the pure split — also focuses the new id.
        let new_id = self.splits.split(axis);

        // Create the new pane entity.
        let new_pane = cx.new(|cx| Pane::new(self.store.clone(), cx));

        // If the old focused pane had an active file, open it in the new pane so
        // both panes show the same file (the "two views, one buffer" invariant).
        if let Some(path) = active_path {
            if let Err(err) = new_pane.update(cx, |pane, cx| pane.open(&path, window, cx)) {
                // Log the error but do not abort the split — the new pane just starts empty.
                log_workbench_error("split_focused: failed to open active file in new pane", err);
            }
        }

        self.panes.insert(new_id, new_pane);
        cx.notify();
    }

    /// Close the currently-focused pane.
    ///
    /// If only one pane remains, this is a no-op (the last pane is never closed).
    /// The closed pane's `Entity<Pane>` is removed from the map (dropping the strong
    /// handle); its `Entity<Document>` handles inside the pane's tabs are released.
    pub fn close_focused(&mut self, cx: &mut Context<Self>) {
        // Capture the id that will be closed BEFORE the tree mutates it.
        let closing_id = self.splits.focused();

        if self.splits.close_focused().is_some() {
            // The close succeeded — remove the entity from the map.
            self.panes.remove(&closing_id);
            cx.notify();
        }
        // If None: single-leaf tree, no-op (tree and map are unchanged).
    }

    /// Return the path of the active file in the focused pane, or `None` when the
    /// focused pane has no active tab.
    ///
    /// The `Workbench` uses this to resolve the target path before calling
    /// [`BufferStore::save`] on Cmd-S.
    pub fn focused_active_path(&self, cx: &App) -> Option<std::path::PathBuf> {
        let id = self.splits.focused();
        self.panes
            .get(&id)
            .and_then(|pane| pane.read(cx).active_path().map(|p| p.to_path_buf()))
    }

    /// Open `path` in the currently-focused pane.
    ///
    /// Looks up the focused [`PaneId`] in the pane map; if the pane is not found
    /// (should not occur in normal use), returns `Ok(())` as a safe guard rather
    /// than panicking.  Errors from [`Pane::open`] (e.g. file not found) are
    /// propagated to the caller.
    pub fn open_in_focused(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), WorkbenchError> {
        let id = self.splits.focused();
        let pane = match self.panes.get(&id).cloned() {
            Some(p) => p,
            None => return Ok(()),
        };
        pane.update(cx, |p, cx| p.open(path, window, cx))
    }

    /// Close every tab showing `path` (or a descendant) across ALL panes. Returns `true` if any
    /// tab was closed. The workbench calls this when the explorer deletes a path (CF1) so the
    /// deleted file's buffer is released everywhere — not just in the focused pane — which frees the
    /// shared document and prevents a later save from resurrecting it.
    pub fn close_path(&mut self, path: &std::path::Path, cx: &mut Context<Self>) -> bool {
        let panes: Vec<Entity<Pane>> = self.panes.values().cloned().collect();
        let mut closed = false;
        for pane in panes {
            closed |= pane.update(cx, |p, cx| p.close_path(path, cx));
        }
        if closed {
            cx.notify();
        }
        closed
    }

    /// Give keyboard focus to the focused pane's active editor (a no-op if there is none).
    ///
    /// Called after opening a file so the editor — not the explorer — receives keystrokes.
    pub fn focus_active_editor(&self, window: &mut Window, cx: &mut App) {
        if let Some(pane) = self.panes.get(&self.splits.focused()).cloned() {
            pane.update(cx, |p, pcx| p.focus_active_editor(window, pcx));
        }
    }

    /// Focus the pane identified by `id`.
    ///
    /// Delegates to [`Splits::focus`]; calls `cx.notify()` unconditionally so
    /// the render can update focus styling.
    pub fn focus_pane(&mut self, id: PaneId, cx: &mut Context<Self>) {
        self.splits.focus(id);
        cx.notify();
    }

    // ── Action handlers (M6: split is reachable; bound in `splits_keymap`) ──────

    /// Split the focused pane left↔right (the new pane opens the same file).
    fn on_split_right(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        self.split_focused(Axis::Horizontal, window, cx);
    }

    /// Split the focused pane top↔bottom.
    fn on_split_down(&mut self, _: &SplitDown, window: &mut Window, cx: &mut Context<Self>) {
        self.split_focused(Axis::Vertical, window, cx);
    }

    /// Close the focused pane (no-op when it is the only one).
    fn on_close_pane(&mut self, _: &ClosePane, _window: &mut Window, cx: &mut Context<Self>) {
        self.close_focused(cx);
    }

    // ── Test/inspection accessors ─────────────────────────────────────────────

    /// Return all pane ids in left-to-right rendering order.
    pub fn pane_ids(&self) -> Vec<PaneId> {
        self.splits.panes()
    }

    /// Return the id of the currently focused pane.
    pub fn focused_id(&self) -> PaneId {
        self.splits.focused()
    }

    /// Close the active tab in the focused pane (no-op when the pane has no open tabs).
    ///
    /// Called by the command palette when the user activates `pane.closeActiveTab`.
    pub fn close_active_tab_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| {
                if let Some(i) = pane.active {
                    pane.close(i, cx);
                }
            });
        }
    }

    /// Open the buffer-local find bar (⌘F) over the focused pane's active editor.
    ///
    /// A no-op when the focused pane has no open tab. Used by the command-palette dispatch path
    /// (`pane.openFind`); the keystroke path dispatches the `OpenFind` action on the [`Pane`] view
    /// directly.
    pub fn open_find_in_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.open_find(window, cx));
        }
    }

    /// Advance the focused pane's find bar to the next match (`pane.findNext`). A no-op when no
    /// pane is focused.
    pub fn find_next_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.go_next(cx));
        }
    }

    /// Move the focused pane's find bar to the previous match (`pane.findPrev`). A no-op when no
    /// pane is focused.
    pub fn find_prev_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.go_prev(cx));
        }
    }

    /// Dismiss the focused pane's find bar (`pane.findDismiss`). A no-op when no pane is focused.
    pub fn find_dismiss_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.find_dismiss(cx));
        }
    }

    /// Replace the active find match in the focused pane (`pane.replace`).
    pub fn find_replace_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.find_replace_active(cx));
        }
    }

    /// Replace all find matches in the focused pane (`pane.replaceAll`).
    pub fn find_replace_all_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.find_replace_all(cx));
        }
    }

    /// Toggle the replace row in the focused pane's find bar (`pane.toggleReplace`).
    pub fn find_toggle_replace_in_focused(&mut self, cx: &mut Context<Self>) {
        let id = self.splits.focused();
        if let Some(pane_entity) = self.panes.get(&id).cloned() {
            pane_entity.update(cx, |pane, cx| pane.find_toggle_replace(cx));
        }
    }

    /// Return a reference to the `Entity<Pane>` for `id`, or `None` if not present.
    ///
    /// Available for test-only inspection (e.g. asserting `active_doc_id` equality).
    #[cfg(test)]
    pub fn pane(&self, id: PaneId) -> Option<&Entity<Pane>> {
        self.panes.get(&id)
    }

    /// Collect every open [`Entity<EditorView>`] across ALL panes and ALL their tabs.
    ///
    /// Used by [`crate::Workbench::reconcile_config`] to push a new theme into every open
    /// editor without needing to know the pane topology.  The order is left-to-right pane order
    /// (matching [`SplitView::pane_ids`]), tab-order within each pane — deterministic for tests.
    pub fn all_editor_views(&self, cx: &App) -> Vec<Entity<lini_editor::EditorView>> {
        let mut out = Vec::new();
        for id in self.splits.panes() {
            if let Some(pane_entity) = self.panes.get(&id) {
                let pane = pane_entity.read(cx);
                for tab in &pane.tabs {
                    out.push(tab.editor.clone());
                }
            }
        }
        out
    }

    // ── Render helpers ────────────────────────────────────────────────────────

    /// Recursively render a `SplitTree` node into a GPUI element.
    ///
    /// - `Leaf(id)` → a flex-1 div wrapping the `Entity<Pane>`.  If the map
    ///   lookup misses (should not happen in normal use), an empty placeholder
    ///   div is rendered instead of panicking.
    /// - `Split { Horizontal, .. }` → a row flex div containing two flex-1 children.
    /// - `Split { Vertical, .. }` → a column flex div containing two flex-1 children.
    fn render_node(&self, node: &SplitTree, cx: &mut Context<Self>) -> AnyElement {
        match node {
            SplitTree::Leaf(id) => {
                let id = *id;
                if let Some(pane_entity) = self.panes.get(&id) {
                    div()
                        .flex_1()
                        // A leaf must carry an explicit height (`h_full`) so the pane it wraps —
                        // which sizes via `size_full` (height:100%) — resolves against a *definite*
                        // parent height. `flex_1` alone only distributes the main axis; a block
                        // child's height would otherwise collapse to content (0 rows → blank editor).
                        .h_full()
                        // M7: a mouse-down anywhere in the pane syncs the ABSTRACT focused pane with
                        // the clicked GPUI pane, so Cmd-S / explorer-open target the right pane. The
                        // inner editor/tab handlers still run (the event also bubbles to them).
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |sv, _ev, _window, cx| sv.focus_pane(id, cx)),
                        )
                        .child(pane_entity.clone())
                        .into_any_element()
                } else {
                    // Defensive: pane missing from map — render an empty placeholder.
                    div().flex_1().into_any_element()
                }
            }
            SplitTree::Split {
                axis,
                first,
                second,
            } => {
                let first_el = self.render_node(first, cx);
                let second_el = self.render_node(second, cx);
                match axis {
                    // `h_full` on the container gives the split subtree a definite height to divide
                    // (without it the whole subtree collapses to content height — 0 — like a bare
                    // pane does). Horizontal children each take full height side-by-side (`h_full`);
                    // vertical children share the height via `flex_1`.
                    Axis::Horizontal => div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .h_full()
                        .child(div().flex_1().h_full().child(first_el))
                        .child(div().flex_1().h_full().child(second_el))
                        .into_any_element(),
                    Axis::Vertical => div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .h_full()
                        .child(div().flex_1().child(first_el))
                        .child(div().flex_1().child(second_el))
                        .into_any_element(),
                }
            }
        }
    }
}

impl Focusable for SplitView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SplitView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_node(&self.splits.root, cx);

        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .key_context("Splits")
            .on_action(cx.listener(Self::on_split_right))
            .on_action(cx.listener(Self::on_split_down))
            .on_action(cx.listener(Self::on_close_pane))
            .child(div().flex_1().h_full().child(content))
    }
}

// ── Logging helper ────────────────────────────────────────────────────────────

/// Log a non-fatal `WorkbenchError` from within `SplitView` methods.
///
/// This avoids silently discarding errors while keeping the call sites readable.
fn log_workbench_error(context: &str, err: WorkbenchError) {
    lini_editor::diag::error(context, &err);
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;

    use super::*;

    // ── Pure Splits unit tests ─────────────────────────────────────────────────

    /// A single-leaf tree cannot close its last pane.
    #[test]
    fn single_leaf_close_is_noop() {
        let mut s = Splits::new(PaneId(0));
        assert_eq!(s.panes(), vec![PaneId(0)]);
        assert_eq!(s.close_focused(), None);
        // Tree unchanged.
        assert_eq!(s.panes(), vec![PaneId(0)]);
        assert_eq!(s.focused(), PaneId(0));
    }

    /// Splitting horizontally and then splitting one child vertically nests correctly.
    ///
    /// Initial:          PaneId(0)
    /// After H split:    Split[H]( 0, 1 )     — focus on 1
    /// Focus 0; V split: Split[H]( Split[V](0,2), 1 )  — focus on 2
    #[test]
    fn split_h_then_v_nests_correctly() {
        let mut s = Splits::new(PaneId(0));

        // First split: horizontal.
        let id1 = s.split(Axis::Horizontal);
        assert_eq!(id1, PaneId(1));
        assert_eq!(s.focused(), PaneId(1));
        assert_eq!(s.panes(), vec![PaneId(0), PaneId(1)]);

        // Focus the left pane, then split vertically.
        assert!(s.focus(PaneId(0)));
        let id2 = s.split(Axis::Vertical);
        assert_eq!(id2, PaneId(2));
        assert_eq!(s.focused(), PaneId(2));
        // Rendering order: 0 (first/top of left split), 2 (second/bottom), 1 (right).
        assert_eq!(s.panes(), vec![PaneId(0), PaneId(2), PaneId(1)]);
    }

    /// Closing a deep leaf collapses exactly one level.
    ///
    /// Tree before: Split[H]( Split[V](0,2), 1 )  — focused on 2
    /// Close 2 → collapses Split[V] to its sibling (0) → Split[H](0, 1)
    /// New focus: leftmost of sibling(0) = 0.
    #[test]
    fn close_deep_leaf_collapses_one_level() {
        let mut s = Splits::new(PaneId(0));
        s.split(Axis::Horizontal); // id=1, focus=1
        s.focus(PaneId(0));
        s.split(Axis::Vertical); // id=2, focus=2

        // Close 2 (focused) — collapses Split[V](0,2) to 0.
        let new_focus = s.close_focused();
        assert_eq!(new_focus, Some(PaneId(0)));
        assert_eq!(s.focused(), PaneId(0));
        assert_eq!(s.panes(), vec![PaneId(0), PaneId(1)]);
    }

    /// Closing the right child of a split collapses to the left.
    #[test]
    fn close_right_collapses_to_left() {
        let mut s = Splits::new(PaneId(0));
        let id1 = s.split(Axis::Horizontal); // id=1, focus=1

        // id1 is the right child; close it.
        let new_focus = s.close_focused();
        assert_eq!(new_focus, Some(PaneId(0)));
        assert_eq!(s.focused(), PaneId(0));
        assert_eq!(s.panes(), vec![PaneId(0)]);
        let _ = id1; // suppress unused warning
    }

    /// `focus` returns `false` for unknown ids and `true` for present ones.
    #[test]
    fn focus_returns_validity() {
        let mut s = Splits::new(PaneId(0));
        assert!(s.focus(PaneId(0)));
        assert!(!s.focus(PaneId(99)));
    }

    /// `contains` correctly identifies present and absent ids.
    #[test]
    fn contains_tracks_presence() {
        let mut s = Splits::new(PaneId(0));
        assert!(s.contains(PaneId(0)));
        assert!(!s.contains(PaneId(1)));

        let id = s.split(Axis::Horizontal);
        assert!(s.contains(id));
        s.close_focused(); // closes id (the new right leaf)
        assert!(!s.contains(id));
    }

    // ── Proptest: random op sequences against Splits invariants ───────────────

    /// The three operations we drive in proptest sequences.
    #[derive(Debug, Clone)]
    enum Op {
        /// Split the focused pane along the given axis.
        Split(Axis),
        /// Close the focused pane (no-op if last).
        CloseFocused,
        /// Focus an ARBITRARY raw id — may or may not be present. A non-present id
        /// must be rejected by `focus()`'s `contains` guard, leaving the prior focus
        /// intact; this is what exercises the stale-focus path.
        Focus(u32),
    }

    fn arb_axis() -> impl Strategy<Value = Axis> {
        prop_oneof![Just(Axis::Horizontal), Just(Axis::Vertical)]
    }

    fn arb_op() -> impl Strategy<Value = Op> {
        prop_oneof![
            arb_axis().prop_map(Op::Split),
            Just(Op::CloseFocused),
            // Small ids usually hit a present pane (real focus change); arbitrary ids
            // usually miss (exercise the reject-non-present guard). Both must keep the
            // focus-is-present invariant.
            (0u32..16).prop_map(Op::Focus),
            any::<u32>().prop_map(Op::Focus),
        ]
    }

    proptest! {
        /// Apply a random sequence of ops and assert structural invariants after each op:
        ///
        /// 1. **Focus is always a present leaf:** `panes().contains(&focused())`.
        /// 2. **Panes are unique:** no duplicate `PaneId` in `panes()`.
        /// 3. **Never empty:** `panes()` is non-empty.
        /// 4. **Count arithmetic:** split increases count by 1; close decreases by 1.
        #[test]
        fn invariants_hold_through_random_ops(ops in prop::collection::vec(arb_op(), 1..50)) {
            let mut s = Splits::new(PaneId(0));

            for op in ops {
                let count_before = s.panes().len();

                match op {
                    Op::Split(axis) => {
                        s.split(axis);
                        // Count must have increased by exactly 1.
                        prop_assert_eq!(s.panes().len(), count_before + 1);
                    }
                    Op::CloseFocused => {
                        if count_before > 1 {
                            s.close_focused();
                            // Count must have decreased by exactly 1.
                            prop_assert_eq!(s.panes().len(), count_before - 1);
                        } else {
                            // Single leaf: must be a no-op.
                            s.close_focused();
                            prop_assert_eq!(s.panes().len(), 1);
                        }
                    }
                    Op::Focus(raw) => {
                        // May target a non-present id; focus() must reject it (guard)
                        // and leave the prior valid focus intact. Either way the
                        // focus-is-present invariant below must hold.
                        let present_before = s.contains(PaneId(raw));
                        let focused_before = s.focused();
                        let changed = s.focus(PaneId(raw));
                        prop_assert_eq!(
                            changed, present_before,
                            "focus() must return whether the id was present"
                        );
                        if !present_before {
                            prop_assert_eq!(
                                s.focused(), focused_before,
                                "rejecting a non-present focus must leave focus unchanged"
                            );
                        }
                    }
                }

                // Invariant 1: focus is a present leaf.
                let panes = s.panes();
                prop_assert!(panes.contains(&s.focused()), "focus {:?} not in panes {:?}", s.focused(), panes);

                // Invariant 2: panes are unique.
                let mut seen = std::collections::HashSet::new();
                for id in &panes {
                    prop_assert!(seen.insert(id), "duplicate pane id {:?}", id);
                }

                // Invariant 3: never empty.
                prop_assert!(!panes.is_empty());
            }
        }

        /// Split-then-close-focused is an identity: the pane set and focus are restored.
        ///
        /// Concretely: for any reachable `Splits` state, performing
        /// `split(axis)` then `close_focused()` must:
        /// - restore `panes()` to the pre-split set (same elements, same order), AND
        /// - restore `focused()` to the pre-split focus.
        #[test]
        fn split_then_close_is_identity(
            // Build a reachable state by applying 0..10 splits first.
            prefix_splits in prop::collection::vec(arb_axis(), 0..10),
            // Re-focus to an arbitrary present pane so identity is tested from a
            // general focus state, not just the most-recently-split leaf.
            focus_pick in any::<usize>(),
            split_axis in arb_axis(),
        ) {
            let mut s = Splits::new(PaneId(0));
            for axis in prefix_splits {
                s.split(axis);
            }

            let panes_before = s.panes();
            let target = panes_before[focus_pick % panes_before.len()];
            s.focus(target);
            let focused_before = s.focused();

            s.split(split_axis);
            // Immediately close the new pane (which is now focused).
            s.close_focused();

            prop_assert_eq!(
                s.panes(),
                panes_before,
                "panes() must be identical after split-then-close"
            );
            prop_assert_eq!(
                s.focused(),
                focused_before,
                "focused() must be restored after split-then-close"
            );
        }
    }

    // ── gpui SplitView integration tests ─────────────────────────────────────

    use lini_fs::{FileSystemProvider as _, InMemoryFs};
    use std::path::Path;
    use std::sync::Arc;

    fn seed_fs() -> Arc<InMemoryFs> {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/a.rs"), b"fn a() {}").unwrap();
        fs
    }

    fn make_store(fs: Arc<InMemoryFs>, cx: &mut gpui::TestAppContext) -> Entity<BufferStore> {
        let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
        cx.new(|_| BufferStore::new(provider))
    }

    /// Two panes after a split hold the SAME `Entity<Document>` (shared buffer gate).
    ///
    /// Steps:
    /// 1. Open `/r/a.rs` in the initial pane.
    /// 2. Split horizontally → 2 panes.
    /// 3. Assert both panes' `active_doc_id()` are `Some` and **equal**.
    /// 4. Apply an edit through the shared document; assert both panes report `is_dirty`.
    #[gpui::test]
    fn two_views_one_buffer(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};

        let fs = seed_fs();
        let store = make_store(fs, cx);

        let (split_view, vcx) = cx.add_window_view(|window, cx| {
            let mut sv = SplitView::new(store.clone(), cx);
            // Open /r/a.rs in the initial pane.
            let focused_id = sv.splits.focused();
            sv.panes
                .get(&focused_id)
                .unwrap()
                .clone()
                .update(cx, |pane, cx| {
                    pane.open(Path::new("/r/a.rs"), window, cx).unwrap();
                });
            // Split horizontally (copies the active file to the new pane).
            sv.split_focused(Axis::Horizontal, window, cx);
            sv
        });

        // Assert 2 panes.
        let ids = split_view.read_with(vcx, |sv, _| sv.pane_ids());
        assert_eq!(ids.len(), 2, "must have 2 panes after one split");

        // Both panes must have the same active doc entity id.
        let doc_id_0 =
            split_view.read_with(vcx, |sv, cx| sv.panes[&ids[0]].read(cx).active_doc_id());
        let doc_id_1 =
            split_view.read_with(vcx, |sv, cx| sv.panes[&ids[1]].read(cx).active_doc_id());

        assert!(doc_id_0.is_some(), "first pane must have an active doc");
        assert!(doc_id_1.is_some(), "second pane must have an active doc");
        assert_eq!(
            doc_id_0, doc_id_1,
            "both panes must reference the SAME Entity<Document>"
        );

        // Apply an edit through the shared document.
        let doc_entity = store.update(vcx, |s, cx| s.open(Path::new("/r/a.rs"), cx).unwrap());
        doc_entity.update(vcx, |d, _| {
            let len = d.snapshot().len_bytes();
            let tx = Transaction::edit(len, len..len, "// shared", Origin::Type).unwrap();
            d.apply(tx).unwrap();
        });

        // Both panes must report the document as dirty (shared buffer → shared dirty state).
        let dirty_0 =
            split_view.read_with(vcx, |sv, cx| sv.panes[&ids[0]].read(cx).tab_is_dirty(0, cx));
        let dirty_1 =
            split_view.read_with(vcx, |sv, cx| sv.panes[&ids[1]].read(cx).tab_is_dirty(0, cx));
        assert!(
            dirty_0,
            "pane 0 must report dirty after edit on the shared document"
        );
        assert!(
            dirty_1,
            "pane 1 must report dirty after edit on the shared document"
        );
    }

    /// Regression (live-observed): a file opened in a pane must actually SHAPE rows when drawn
    /// through the real `SplitView → Pane → EditorView` flex layout. A missing `h_full` on the split
    /// wrappers collapsed the editor to height 0 (width stayed intact — `bounds=960x0`), so
    /// `visible_rows` was empty and the pane painted blank even though the buffer had loaded. The
    /// editor's own O(visible) gate draws the element with a FORCED size, bypassing this chain — so
    /// ONLY a draw through `SplitView` catches the collapse. Drawing with a definite 800×600 viewport
    /// and asserting `lines_shaped() > 0` locks the height chain end-to-end.
    #[gpui::test]
    fn file_shapes_rows_through_split_layout(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs(); // /r/a.rs = "fn a() {}"
        let store = make_store(fs, cx);
        let (split_view, vcx) = cx.add_window_view(|window, cx| {
            let sv = SplitView::new(store.clone(), cx);
            let id = sv.splits.focused();
            sv.panes.get(&id).unwrap().clone().update(cx, |pane, cx| {
                pane.open(Path::new("/r/a.rs"), window, cx).unwrap();
            });
            sv
        });
        vcx.run_until_parked();

        // Draw the SplitView through the REAL flex layout with a definite viewport, so the editor's
        // height is computed by the Pane/Split chain (NOT forced onto the element like the gate test).
        let space = gpui::size(
            gpui::AvailableSpace::Definite(gpui::px(800.0)),
            gpui::AvailableSpace::Definite(gpui::px(600.0)),
        );
        lini_editor::lines_shaped_reset();
        vcx.draw(
            gpui::point(gpui::px(0.0), gpui::px(0.0)),
            space,
            |_window, _cx| gpui::IntoElement::into_any_element(split_view.clone()),
        );
        assert!(
            lini_editor::lines_shaped() > 0,
            "editor must shape > 0 rows through the SplitView→Pane layout; a height-collapse \
             (missing h_full on the split wrappers) shapes 0 rows and paints a blank editor"
        );
    }

    /// `close_focused` removes the pane from the map and returns to 1 pane.
    #[gpui::test]
    fn close_focused_removes_pane(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let store = make_store(fs, cx);

        let (split_view, vcx) = cx.add_window_view(|_window, cx| SplitView::new(store.clone(), cx));

        // Split to get 2 panes.
        split_view.update(vcx, |sv, cx| {
            let id1 = sv.splits.split(Axis::Horizontal);
            let new_pane = cx.new(|cx| Pane::new(sv.store.clone(), cx));
            sv.panes.insert(id1, new_pane);
            cx.notify();
        });

        assert_eq!(split_view.read_with(vcx, |sv, _| sv.pane_ids().len()), 2);

        let closed_id = split_view.read_with(vcx, |sv, _| sv.focused_id());

        // Close the focused pane.
        split_view.update(vcx, |sv, cx| sv.close_focused(cx));

        let ids = split_view.read_with(vcx, |sv, _| sv.pane_ids());
        assert_eq!(ids.len(), 1, "must have 1 pane after close");
        assert!(
            !ids.contains(&closed_id),
            "the closed pane id must not be in the tree"
        );
        assert!(
            split_view.read_with(vcx, |sv, _| sv.pane(closed_id).is_none()),
            "the closed pane entity must have been removed from the map"
        );
    }
}

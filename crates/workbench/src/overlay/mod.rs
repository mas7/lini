//! Reusable fuzzy-overlay picker (spec D10b, Task 15, Phase 5).
//!
//! This module provides ONE reusable picker that both Quick-Open (⌘P, Task 16)
//! and the command palette (⌘K, Task 18) share — so those hosts never duplicate
//! the filtering/selection/activation logic.
//!
//! ## Architecture
//!
//! - [`PickerItem<K>`] — a host-supplied row: `label` (matched by the fuzzy
//!   engine), optional `detail` (right-aligned; Task 18 puts the resolved binding
//!   here, Task 16 puts the dir/kind), and an opaque `key: K` the host maps to a
//!   file path, symbol, or `CommandId`.
//! - [`FuzzyOverlay<K>`] — a GPUI view generic over the host's key type `K`.
//!   Owns the query, candidate list, current `Vec<Scored>` filter result, and
//!   selected index. Exposes `set_query`, `select_up`, `select_down`, and
//!   `activate`. Emits [`PickerEvent<K>::Activate(key)`] on activation.
//! - [`OverlayElement<K>`] (from [`element`]) — the virtualizing element that
//!   shapes only the visible scored rows (O(visible), D11).
//! - [`projection`] — pure, framework-free layout math (no GPUI import);
//!   headlessly unit-testable.
//!
//! ## Off-thread filtering (D3)
//!
//! When the candidate set is non-trivial the matcher run is dispatched to
//! `cx.background_executor()` so keystrokes over a 10k-candidate list never
//! block the UI thread.  Every dispatch increments [`QueryEpoch`]; the result
//! installs on the UI thread only when the epoch is still current (the
//! `install_if_current` guard), so a superseded filter run is silently discarded.
//!
//! ## Perf probe
//!
//! `overlay_realized()` / `overlay_realized_reset()` (gated by
//! `#[cfg(any(test, feature = "perf-probe"))]`) count shaped rows per frame —
//! the CI O(visible) assertion (D11), mirroring `rows_realized` and
//! `results_realized`. `picker_materialized()` /
//! `picker_materialized_reset()` count owned-label materializations, asserting
//! the picker borrows the corpus and clones a `SharedString` only for the
//! visible window (the HIGH-2 O(visible) gate).

pub mod element;
pub mod palette;
pub mod projection;
pub mod quick_open;

pub use element::OverlayElement;
#[cfg(any(test, feature = "perf-probe"))]
pub use element::{
    overlay_realized, overlay_realized_reset, picker_materialized, picker_materialized_reset,
};
// corpus_materialized / corpus_materialized_reset are defined in this module (below) and
// re-exported by lib.rs via `pub use overlay::{corpus_materialized, corpus_materialized_reset, …}`.
pub use projection::{
    floor_char_boundary, row_top, visible_rows, Viewport, VisibleRows, FONT_SIZE_PX, ROW_HEIGHT_PX,
};

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{Context, EventEmitter, IntoElement, Render, Window};
use lini_search::{Candidate, FuzzyMatcher, Scored};

// ── perf-probe: corpus_materialized counter (R2) ──────────────────────────
//
// Incremented once per FULL `Vec<Candidate>` corpus rebuild (only in `set_items`). A
// per-keystroke `dispatch_filter` must NOT increment it — it only bumps an `Arc<[Candidate]>`
// refcount. The gate asserts O(1) per keystroke (the overlay/mod.rs:236 MEDIUM fix).
// Compiled out of release.
#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static CORPUS_MATERIALIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the corpus-materialization probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn corpus_materialized_reset() {
    CORPUS_MATERIALIZED.with(|c| c.set(0));
}

/// Read the corpus-materialization probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn corpus_materialized() -> usize {
    CORPUS_MATERIALIZED.with(std::cell::Cell::get)
}

/// Increment the corpus-materialization probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_corpus_materialized() {
    CORPUS_MATERIALIZED.with(|c| c.set(c.get() + 1));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_corpus_materialized() {}

use crate::async_query::QueryEpoch;

// ── PickerItem<K> ──────────────────────────────────────────────────────────

/// A single host-supplied row for the fuzzy-overlay picker.
///
/// `K` is an OPAQUE key the host maps to its domain object:
/// - Task 16 (Quick-Open) uses `PathBuf` or `(PathBuf, u32)` as the key.
/// - Task 18 (command palette) uses `CommandId`.
///
/// The overlay never inspects `key`; it only emits it on activation.
pub struct PickerItem<K> {
    /// The string the fuzzy engine matches against (shown left-aligned).
    pub label: String,
    /// Optional right-aligned annotation. Task 18 puts the resolved keybinding
    /// here; Task 16 puts the relative directory or symbol kind.
    pub detail: Option<String>,
    /// Opaque host-domain identifier.
    pub key: K,
}

// ── PickerEvent<K> ─────────────────────────────────────────────────────────

/// Events emitted by [`FuzzyOverlay<K>`].
pub enum PickerEvent<K> {
    /// The user activated the selected row (Enter or click). The host uses
    /// the key to open a file / run a command.
    Activate(K),
}

// ── FuzzyOverlay<K> ───────────────────────────────────────────────────────

/// The reusable fuzzy-overlay picker view (spec D10b).
///
/// Generic over `K: Clone + 'static` — the opaque host key type. Hosts
/// construct a `FuzzyOverlay<K>` via `cx.new(|cx| FuzzyOverlay::new(cx))`,
/// set the candidate list once (or when the corpus changes), and drive the
/// overlay with [`set_query`](FuzzyOverlay::set_query),
/// [`select_up`](FuzzyOverlay::select_up),
/// [`select_down`](FuzzyOverlay::select_down), and
/// [`activate`](FuzzyOverlay::activate).
///
/// The view emits [`PickerEvent::Activate(key)`] when the user confirms a
/// selection; the host subscribes and acts on it.
pub struct FuzzyOverlay<K: Clone + 'static> {
    /// The current query string (user's typing).
    query: String,

    /// The full candidate list set by the host. `candidate_id` in a `Scored`
    /// entry maps back to the index into this slice. Stored as a shared
    /// `Rc<[PickerItem<K>]>` so `render` hands the element a borrowable handle
    /// (cheap pointer clone) rather than cloning the corpus every frame (HIGH-2).
    items: Rc<[PickerItem<K>]>,

    /// The parallel `Candidate` list derived from `items` (one per item, in
    /// the same order). Pre-built so `set_query` doesn't rebuild it on every
    /// keystroke — only `set_items` triggers a rebuild. Stored as `Arc<[Candidate]>`
    /// so `dispatch_filter` pays only an O(1) refcount bump, never a deep clone.
    candidates: Arc<[Candidate]>,

    /// The current filtered + ranked result, produced by `FuzzyMatcher`. An
    /// empty query yields all items in input order (matcher contract). Each
    /// `Scored.candidate_id` is the index of the corresponding `PickerItem`.
    scored: Vec<Scored>,

    /// Index into `scored` of the currently highlighted row. Always
    /// `< scored.len()` when `scored` is non-empty; 0 when empty.
    selected: usize,

    /// Monotonic epoch counter: incremented on every `set_query` / `set_items`
    /// call. The background filter task carries the epoch at dispatch and
    /// installs its result only when `install_if_current(epoch)` returns true.
    query_epoch: QueryEpoch,

    /// Shared cell: the element's `prepaint` writes the row area's absolute
    /// top `y` (logical px) here so the click handler can map a window `y`
    /// back to a row index.
    content_top: Rc<Cell<f32>>,

    /// The current scroll offset in fractional rows.
    ///
    /// **Deferred (Task 16):** overlay scroll-following is not yet wired.  In production this field
    /// is always `0.0` — `set_scroll_top_rows` is never called by the live `Render` path (which
    /// passes a hardcoded `0.0` to `OverlayElement::new`).  `click_at_y`'s scroll term is therefore
    /// currently always `0`, and clicks map correctly at scroll=0.
    ///
    /// `set_scroll_top_rows` is the seam the future scroll-event wiring (Task 16) will use; it is
    /// validated today by `click_at_y_honors_nonzero_scroll_offset` so the formula is correct and
    /// the accessor is demonstrably not dead scaffolding.
    scroll_top_rows: f32,
}

impl<K: Clone + 'static> FuzzyOverlay<K> {
    /// Construct an empty overlay with `cx.new(|cx| FuzzyOverlay::new(cx))`.
    /// Call [`set_items`](FuzzyOverlay::set_items) to populate it before first
    /// display.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            query: String::new(),
            items: Rc::from(Vec::new()),
            candidates: Arc::from(Vec::new()),
            scored: Vec::new(),
            selected: 0,
            query_epoch: QueryEpoch::new(),
            content_top: Rc::new(Cell::new(0.0)),
            scroll_top_rows: 0.0,
        }
    }

    /// Replace the candidate corpus. Rebuilds the internal `Candidate` list
    /// and re-runs the current query so the display stays consistent.
    ///
    /// Called by the host when the file list / symbol list / command list
    /// changes. For large corpora the filter re-run is dispatched off-thread.
    pub fn set_items(&mut self, items: Vec<PickerItem<K>>, cx: &mut Context<Self>) {
        let candidates: Vec<Candidate> = items
            .iter()
            .enumerate()
            .map(|(i, it)| Candidate {
                id: i as u32,
                text: it.label.clone(),
            })
            .collect();
        note_corpus_materialized();
        self.candidates = candidates.into(); // Vec<Candidate> → Arc<[Candidate]>, built once
        self.items = Rc::from(items);
        self.selected = 0;
        // Re-run the current query against the new corpus.
        self.dispatch_filter(cx);
    }

    /// Update the query string and re-run the filter.
    ///
    /// An empty or whitespace-only query returns ALL candidates in input order
    /// (the matcher's documented contract). For large candidate sets the
    /// matcher runs on the background executor and installs under the epoch
    /// guard (D3); for the common small-set case the inline path still
    /// supersedes stale background results.
    pub fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.query = query.to_owned();
        self.selected = 0;
        self.dispatch_filter(cx);
    }

    /// Move the selected index one row UP (toward index 0), clamping at 0.
    pub fn select_up(&mut self, cx: &mut Context<Self>) {
        self.selected = self.selected.saturating_sub(1);
        cx.notify();
    }

    /// Move the selected index one row DOWN (toward `scored.len() - 1`),
    /// clamping at the last valid index. No-op when the list is empty.
    pub fn select_down(&mut self, cx: &mut Context<Self>) {
        if !self.scored.is_empty() {
            self.selected = (self.selected + 1).min(self.scored.len() - 1);
        }
        cx.notify();
    }

    /// Emit [`PickerEvent::Activate`] for the key of the currently selected
    /// row. No-op when the filtered list is empty.
    pub fn activate(&mut self, cx: &mut Context<Self>) {
        let Some(scored) = self.scored.get(self.selected) else {
            return;
        };
        let idx = scored.candidate_id as usize;
        let Some(item) = self.items.get(idx) else {
            return;
        };
        cx.emit(PickerEvent::Activate(item.key.clone()));
    }

    /// Activate the row at the given click `y` position (logical px, absolute
    /// window coordinates). Returns `true` when the click landed on a valid row.
    ///
    /// The host wires this to `on_mouse_down` so a click directly activates the
    /// picked row (see D10b, Task 15 click→row spec).
    ///
    /// The row index accounts for the current `scroll_top_rows` offset: a click
    /// at viewport row 0 maps to item `floor(scroll_top_rows)`, not always item 0.
    pub fn click_at_y(&mut self, y: f32, cx: &mut Context<Self>) -> bool {
        let top = self.content_top.get();
        let rel = y - top;
        if rel < 0.0 {
            return false;
        }
        // Add scroll_top_rows so a click at the SAME physical y maps to the
        // correct item when the list has been scrolled down.
        let row_idx = (rel / projection::ROW_HEIGHT_PX + self.scroll_top_rows) as usize;
        if row_idx >= self.scored.len() {
            return false;
        }
        self.selected = row_idx;
        self.activate(cx);
        true
    }

    // ── Internal helpers ───────────────────────────────────────────────────

    /// Dispatch a filter run off-thread (D3). A stale result from a superseded
    /// epoch is discarded at install time.
    fn dispatch_filter(&mut self, cx: &mut Context<Self>) {
        let epoch = self.query_epoch.advance();
        let token = self.query_epoch.debounce_token();
        let candidates = Arc::clone(&self.candidates); // O(1) refcount bump — never a deep clone
        let query = self.query.clone();

        cx.spawn(async move |this, cx| {
            // Run the pure matcher on the background executor so a 10k-candidate
            // corpus never stalls the UI thread (D3, off-thread invariant).
            let result = cx
                .background_executor()
                .spawn(async move {
                    if token.is_cancelled() {
                        return None;
                    }
                    let mut fm = FuzzyMatcher::new();
                    // Spec contract: empty/whitespace pattern → all in input order.
                    let scored = fm.match_candidates(&candidates, query.trim());
                    if token.is_cancelled() {
                        None
                    } else {
                        Some(scored)
                    }
                })
                .await;

            // Install on the UI thread — epoch guard prevents stale installs (D3).
            this.update(cx, |view, cx| {
                if !view.query_epoch.install_if_current(epoch) {
                    return;
                }
                if let Some(scored) = result {
                    view.scored = scored;
                    // Clamp the selection within the new result set.
                    if !view.scored.is_empty() {
                        view.selected = view.selected.min(view.scored.len() - 1);
                    } else {
                        view.selected = 0;
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ── Read-only accessors (for tests and the host) ───────────────────────

    /// The currently active query string.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The current filtered + ranked result set.
    pub fn scored(&self) -> &[Scored] {
        &self.scored
    }

    /// The currently selected row index within `scored()`.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// A shared cell written by `OverlayElement::prepaint` with the absolute
    /// top `y` of the row area — used by click-handling to map a mouse `y`
    /// back to a row index.
    pub fn content_top_cell(&self) -> Rc<Cell<f32>> {
        Rc::clone(&self.content_top)
    }

    /// Set the scroll offset (fractional rows) so that `click_at_y` maps click
    /// positions correctly when the picker list has been scrolled.
    pub fn set_scroll_top_rows(&mut self, rows: f32) {
        self.scroll_top_rows = rows;
    }

    /// The current scroll offset in fractional rows (read-only access for tests).
    pub fn scroll_top_rows(&self) -> f32 {
        self.scroll_top_rows
    }

    /// The shared corpus + scored display order the element borrows from.
    ///
    /// Returns a cheap `Rc` clone of the candidate corpus and a freshly built
    /// `Rc<[u32]>` of `candidate_id`s in `scored` order. The element indexes
    /// `order[row]` → `items[id]` and materializes a `SharedString` only for
    /// the VISIBLE window — so no owned label clone of the whole corpus happens
    /// per frame (HIGH-2 fix). Building the order is `O(scored)` (just `u32`
    /// indices), not `O(corpus * label_len)`; the per-frame materialization is
    /// `O(visible)` and lives in the element's `shape_row`.
    pub fn display(&self) -> (Rc<[PickerItem<K>]>, Rc<[u32]>) {
        let order: Rc<[u32]> = self.scored.iter().map(|s| s.candidate_id).collect();
        (Rc::clone(&self.items), order)
    }

    /// Materialize the displayed `(label, detail)` rows in scored order — for
    /// TEST inspection only. The production paint path NEVER calls this; it uses
    /// the borrowing [`display`](Self::display) handle instead.
    #[cfg(test)]
    pub fn display_rows(&self) -> Vec<(String, Option<String>)> {
        self.scored
            .iter()
            .filter_map(|s| {
                self.items
                    .get(s.candidate_id as usize)
                    .map(|it| (it.label.clone(), it.detail.clone()))
            })
            .collect()
    }
}

impl<K: Clone + 'static> EventEmitter<PickerEvent<K>> for FuzzyOverlay<K> {}

impl<K: Clone + 'static> Render for FuzzyOverlay<K> {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        use crate::a11y::ChromeSurface;
        use gpui::{InteractiveElement as _, ParentElement, StatefulInteractiveElement as _};
        // The element is wrapped in a `div` host so the host can embed the picker
        // inside a modal or panel. `OverlayElement` does the actual drawing.
        //
        // Pass the SHARED corpus handle + the scored order (two cheap `Rc`
        // clones), NOT a freshly-built `Vec` of owned label strings — the
        // element borrows labels and materializes only the visible window
        // (HIGH-2 fix).
        let (items, order) = self.display();
        let content_top = Rc::clone(&self.content_top);
        let selected = self.selected;
        // The container carries the AccessKit `ListBox` role + "Results" label (spec §3.6 roster).
        // Rows are virtualized inside the custom `OverlayElement`, which itself reports
        // `a11y_role() = ListBox` (complementary). The container `.id` makes the role/label
        // builders attach (they live on `StatefulInteractiveElement`).
        gpui::div()
            .id("palette-results")
            .role(ChromeSurface::PaletteListbox.role())
            .aria_label(ChromeSurface::PaletteListbox.label())
            .child(OverlayElement::<K>::new(
                items,
                order,
                // Hardcoded 0.0: overlay scroll-following is deferred (Task 16). When Task 16
                // wires the scroll-event handler, it will call `set_scroll_top_rows` and thread
                // `self.scroll_top_rows` here instead.
                0.0,
                selected,
                content_top,
            ))
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use gpui::{AppContext, TestAppContext};

    // Helper: construct items from (&str, Option<&str>, K) triples.
    fn items<K: Clone + 'static>(triples: &[(&str, Option<&str>, K)]) -> Vec<PickerItem<K>> {
        triples
            .iter()
            .map(|(label, detail, key)| PickerItem {
                label: label.to_string(),
                detail: detail.map(|d| d.to_string()),
                key: key.clone(),
            })
            .collect()
    }

    // Helper: candidate_ids of scored results in order.
    fn scored_ids(overlay: &FuzzyOverlay<u32>) -> Vec<u32> {
        overlay.scored().iter().map(|s| s.candidate_id).collect()
    }

    // ── empty query → all candidates in input order ─────────────────────

    /// An empty query must list ALL candidates in their input order (spec §5 /
    /// matcher contract: empty pattern → all in input order).
    #[gpui::test]
    async fn empty_query_lists_all_in_input_order(cx: &mut TestAppContext) {
        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(
                items(&[("zebra", None, 2), ("apple", None, 0), ("mango", None, 1)]),
                cx,
            );
            o
        });

        cx.run_until_parked();

        overlay.read_with(cx, |o, _cx| {
            // query is "" → all three items in input order (candidate_id 0, 1, 2).
            let ids = scored_ids(o);
            assert_eq!(ids, vec![0, 1, 2], "empty query must preserve input order");
        });
    }

    // ── set_query filters candidates ──────────────────────────────────────

    /// Typing a query must filter the result set to only matching candidates,
    /// ranked by the matcher's score order.
    #[gpui::test]
    async fn set_query_filters_to_scored_order(cx: &mut TestAppContext) {
        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(
                items(&[
                    ("foobar", None, 10), // prefix match → higher score
                    ("fqoqo", None, 11),  // subsequence match → lower score
                    ("xyz", None, 12),    // no match
                ]),
                cx,
            );
            o
        });

        cx.run_until_parked();

        overlay.update(cx, |o, cx| o.set_query("foo", cx));
        cx.run_until_parked();

        overlay.read_with(cx, |o, _cx| {
            // "xyz" must be absent; "foobar" must outrank "fqoqo".
            let ids = scored_ids(o);
            assert_eq!(ids.len(), 2, "only two candidates match 'foo'");
            assert_eq!(ids[0], 0, "foobar (id 0) must rank first (prefix match)");
            assert_eq!(ids[1], 1, "fqoqo (id 1) must rank second (subsequence)");
        });
    }

    // ── select_up / select_down stay within bounds ────────────────────────

    /// `select_down` must not move the index past `scored.len() - 1`.
    #[gpui::test]
    async fn select_down_clamps_at_last_row(cx: &mut TestAppContext) {
        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(items(&[("a", None, 0), ("b", None, 1), ("c", None, 2)]), cx);
            o
        });
        cx.run_until_parked();

        // Drive down past the end of the list (3 items → last valid index = 2).
        overlay.update(cx, |o, cx| {
            o.select_down(cx);
            o.select_down(cx);
            o.select_down(cx); // should clamp
            o.select_down(cx); // still at 2
        });
        cx.run_until_parked();

        overlay.read_with(cx, |o, _cx| {
            assert_eq!(
                o.selected(),
                2,
                "select_down must clamp at last valid index"
            );
        });
    }

    /// `select_up` must not underflow past 0.
    #[gpui::test]
    async fn select_up_clamps_at_zero(cx: &mut TestAppContext) {
        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(items(&[("a", None, 0), ("b", None, 1)]), cx);
            o
        });
        cx.run_until_parked();

        overlay.update(cx, |o, cx| {
            o.select_up(cx); // already at 0
            o.select_up(cx); // still at 0
        });
        cx.run_until_parked();

        overlay.read_with(cx, |o, _cx| {
            assert_eq!(o.selected(), 0, "select_up must clamp at 0");
        });
    }

    #[gpui::test]
    async fn select_down_on_empty_list_is_noop(cx: &mut TestAppContext) {
        let overlay = cx.new(FuzzyOverlay::<u32>::new);
        cx.run_until_parked();

        overlay.update(cx, |o, cx| o.select_down(cx));
        cx.run_until_parked();

        overlay.read_with(cx, |o, _cx| {
            assert_eq!(o.selected(), 0, "select_down on empty list must stay at 0");
        });
    }

    // ── activate emits PickerEvent::Activate with the selected key ────────

    /// `activate` must emit `PickerEvent::Activate(key)` where `key` is the
    /// key of the SELECTED row (not just the first row).
    #[gpui::test]
    async fn activate_emits_selected_key(cx: &mut TestAppContext) {
        let events: std::rc::Rc<std::cell::RefCell<Vec<u32>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));

        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(
                items(&[("alpha", None, 42), ("beta", None, 99), ("gamma", None, 7)]),
                cx,
            );
            o
        });
        cx.run_until_parked();

        // Capture events from the overlay using App::subscribe (not entity ctx).
        let events_clone = std::rc::Rc::clone(&events);
        let overlay_for_sub = overlay.clone();
        cx.update(|app| {
            app.subscribe(&overlay_for_sub, move |_, ev, _app| {
                let PickerEvent::Activate(k) = ev;
                events_clone.borrow_mut().push(*k);
            })
            .detach();
        });

        // Select the second row (index 1 = key 99) then activate.
        overlay.update(cx, |o, cx| {
            o.select_down(cx);
            o.activate(cx);
        });
        cx.run_until_parked();

        let ev = events.borrow();
        assert_eq!(ev.len(), 1, "exactly one event must be emitted");
        assert_eq!(ev[0], 99, "must emit the key of the SELECTED row (index 1)");
    }

    // ── superseded epoch is dropped ───────────────────────────────────────

    /// A second `set_query` call before the first background task completes
    /// must supersede the first: only the second result installs. We model this
    /// by verifying the epoch counter advances and `install_if_current` rejects
    /// stale epochs — a unit test of the supersession path (D3).
    #[test]
    fn superseded_epoch_is_rejected() {
        // This test is pure (no GPUI) — it directly exercises the QueryEpoch
        // supersession logic that `dispatch_filter` relies on.
        let qe = crate::async_query::QueryEpoch::new();
        let stale = qe.advance(); // epoch 1 — first query
        let current = qe.advance(); // epoch 2 — second query supersedes

        assert!(
            !qe.install_if_current(stale),
            "a superseded epoch (1) must not install when current is 2"
        );
        assert!(
            qe.install_if_current(current),
            "the current epoch (2) must install"
        );
    }

    // ── click_at_y maps y → row and activates ─────────────────────────────

    /// A click at a known `y` offset must select the expected scored row and
    /// emit `PickerEvent::Activate` with that row's key.
    #[gpui::test]
    async fn click_at_y_maps_to_correct_row(cx: &mut TestAppContext) {
        let events: std::rc::Rc<std::cell::RefCell<Vec<u32>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));

        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(
                items(&[("first", None, 1), ("second", None, 2), ("third", None, 3)]),
                cx,
            );
            // Seed content_top at 0.0 so click-y arithmetic is predictable.
            o.content_top_cell().set(0.0);
            o
        });
        cx.run_until_parked();

        let events_clone = std::rc::Rc::clone(&events);
        let overlay_for_sub = overlay.clone();
        cx.update(|app| {
            app.subscribe(&overlay_for_sub, move |_, ev, _app| {
                let PickerEvent::Activate(k) = ev;
                events_clone.borrow_mut().push(*k);
            })
            .detach();
        });

        // ROW_HEIGHT_PX = 22.0. A click at y = 22.5 → row index 1 → key 2.
        overlay.update(cx, |o, cx| {
            let activated = o.click_at_y(22.5, cx);
            assert!(activated, "click within the list must return true");
        });
        cx.run_until_parked();

        let ev = events.borrow();
        assert_eq!(ev.len(), 1, "exactly one activate event");
        assert_eq!(ev[0], 2, "y=22.5 must map to the SECOND row (key 2)");
    }

    // ── click_at_y honors non-zero scroll offset ─────────────────────────

    /// A click at the same physical `y` must map to a different row when the
    /// picker has been scrolled. With `content_top = 100.0` and
    /// `scroll_top_rows = 2`, a click at `y = 100.0 + 0.5 * ROW_HEIGHT_PX`
    /// lands at viewport-row 0.5 → absolute row `floor(0.5 + 2.0)` = 2.
    #[gpui::test]
    async fn click_at_y_honors_nonzero_scroll_offset(cx: &mut TestAppContext) {
        let events: std::rc::Rc<std::cell::RefCell<Vec<u32>>> =
            std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));

        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            o.set_items(
                items(&[
                    ("item0", None, 0),
                    ("item1", None, 1),
                    ("item2", None, 2),
                    ("item3", None, 3),
                ]),
                cx,
            );
            // Simulate the list having been scrolled down 2 rows.
            o.set_scroll_top_rows(2.0);
            // Simulate the element having been painted at y=100 (non-zero).
            o.content_top_cell().set(100.0);
            o
        });
        cx.run_until_parked();

        let events_clone = std::rc::Rc::clone(&events);
        let overlay_for_sub = overlay.clone();
        cx.update(|app| {
            app.subscribe(&overlay_for_sub, move |_, ev, _app| {
                let PickerEvent::Activate(k) = ev;
                events_clone.borrow_mut().push(*k);
            })
            .detach();
        });

        // Click at y = 100.0 + 0.5 * ROW_HEIGHT_PX:
        //   rel = 0.5 * ROW_HEIGHT_PX
        //   row_idx = floor(rel / ROW_HEIGHT_PX + scroll_top_rows) = floor(0.5 + 2.0) = 2
        //   → activates item at scored index 2, which is key 2.
        let y = 100.0 + 0.5 * projection::ROW_HEIGHT_PX;
        overlay.update(cx, |o, cx| {
            let activated = o.click_at_y(y, cx);
            assert!(activated, "click within the list must return true");
        });
        cx.run_until_parked();

        let ev = events.borrow();
        assert_eq!(ev.len(), 1, "exactly one activate event");
        assert_eq!(
            ev[0], 2,
            "click with non-zero scroll must map to item 2 (scroll_top_rows=2)"
        );

        // A click above content_top (y < 100) must return false.
        overlay.update(cx, |o, cx| {
            let activated = o.click_at_y(99.0, cx);
            assert!(!activated, "click above content_top must return false");
        });
    }

    // ── C4: corpus-materialization probe (Arc<[Candidate]> gate) ─────────

    /// `set_items` converts the candidate list into an `Arc<[Candidate]>`, so
    /// `dispatch_filter` can clone the handle in O(1) without copying the corpus.
    /// The corpus-materialization probe counts `set_items` calls, not Arc clones —
    /// this test verifies the count stays zero across keystrokes (no re-materialization
    /// on each query change).  The type (`Arc<[Candidate]>`) itself prevents a Vec
    /// deep-clone; the probe asserts the probe-count invariant is respected.
    #[gpui::test]
    async fn keystrokes_do_not_materialize_the_corpus(cx: &mut TestAppContext) {
        use crate::overlay::{corpus_materialized, corpus_materialized_reset};

        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            let big: Vec<(&str, Option<&str>, u32)> =
                (0..5000).map(|i| ("candidate", None, i as u32)).collect();
            o.set_items(items(&big), cx);
            o
        });
        cx.run_until_parked();

        corpus_materialized_reset();
        for q in ["c", "ca", "can", "cand"] {
            overlay.update(cx, |o, cx| o.set_query(q, cx));
            cx.run_until_parked();
        }
        // Four keystrokes over a 5000-item corpus → zero full-corpus clones (Arc bumps only).
        assert_eq!(
            corpus_materialized(),
            0,
            "per-keystroke dispatch must not deep-clone the 5000-item corpus"
        );
    }

    // ── O(visible) gate: 20 visible rows from 5000 candidates ────────────

    /// The overlay-realized gate (D11): shaping 20 visible rows over 5000 scored
    /// candidates must realize the SAME bounded row count as over 50 candidates.
    /// This is the overlay analogue of `prepaint_realizes_only_visible_rows`.
    ///
    /// We drive this through the GPUI draw path so the test exercises the real
    /// `request_layout → prepaint → paint` cycle.
    #[gpui::test]
    fn overlay_realized_gate_is_independent_of_candidate_count(cx: &mut TestAppContext) {
        use crate::overlay::element::{overlay_realized, overlay_realized_reset};
        use gpui::{px, size, AvailableSpace};

        fn realized_for_n(cx: &mut TestAppContext, n: usize) -> usize {
            let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
            let items: Rc<[PickerItem<u32>]> = (0..n)
                .map(|i| PickerItem {
                    label: format!("item-{i}"),
                    detail: None,
                    key: i as u32,
                })
                .collect();
            let order: Rc<[u32]> = (0..n as u32).collect();
            // Viewport: 440px / 22px = 20 visible rows.
            let space = size(
                AvailableSpace::Definite(px(400.0)),
                AvailableSpace::Definite(px(440.0)),
            );
            overlay_realized_reset();
            let ct = Rc::new(Cell::new(0.0_f32));
            vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _cx| {
                OverlayElement::<u32>::new(items.clone(), order.clone(), 0.0, 0, ct.clone())
            });
            overlay_realized()
        }

        let small = realized_for_n(cx, 50);
        let huge = realized_for_n(cx, 5000);

        assert_eq!(
            small, huge,
            "overlay_realized must be independent of total candidate count \
             (small={small}, huge={huge})"
        );
        assert!(huge >= 1, "a non-empty list must realize at least one row");
        // 20 visible rows + a small margin for partial edge rows.
        assert!(
            huge <= 22,
            "realized {huge} rows — virtualization broken (5000-item list)"
        );
    }
}

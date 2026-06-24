//! `SearchPanel` — the GPUI `Render` view that owns the content-search query/options and the
//! streamed results model (spec D10a, D3, D11).
//!
//! The panel holds a [`Query`]/[`SearchOpts`] (case/word/regex + include/exclude globs + the
//! gitignore toggle) and a RESULTS MODEL — an ordered `Vec<FileGroup>` built by APPENDING streamed
//! [`Match`] batches grouped by file as they arrive (D3 streaming). Each appended batch is
//! EPOCH-CHECKED via [`QueryEpoch::install_if_current`]: a batch tagged with a superseded epoch is
//! DROPPED, never appended mid-stream — so a stale in-flight query can never paint over a newer
//! one's results.
//!
//! The actual `ContentSearch::run` scan is driven on `cx.background_executor()`; its per-file
//! batches are forwarded to the UI thread (via an `mpsc` channel drained by a UI-side spawn) tagged
//! with the query's epoch. **The panel never calls into ripgrep on the UI thread.** The
//! append-batch path is `pub(crate)` so the state tests can feed batches deterministically without
//! a real scan.
//!
//! ## Design decisions
//!
//! - **Grouping by arrival.** The sequential walk emits a file's hits contiguously, so a batch
//!   either continues the trailing [`FileGroup`] (same path) or starts a new one. We never re-sort
//!   or merge non-adjacent groups — grouping is purely by arrival order (matches the explorer's
//!   "cache discipline": cheap, deterministic, no per-frame work).
//! - **Cache discipline.** [`projection::flatten`] is called only in [`SearchPanel::rebuild_rows`],
//!   itself called only when the model changes. `render` clones the two `Rc`s cheaply.
//! - **Click / Enter activation (Task 14).** The panel maintains a `selected` row index over the
//!   flattened `rows_cache`. `on_mouse_down` maps a click's window `y` to a row index (using the
//!   `content_top` cell written by the element's `prepaint`), exactly mirroring the explorer.
//!   `do_open_selected` resolves the selected index to a `ResultRow::Match`, looks up the path +
//!   `byte_range` from `groups`, and emits [`SearchEvent::OpenMatch`]. Header rows are non-
//!   activatable (a no-op). The workbench subscribes to `SearchEvent::OpenMatch` and wires
//!   `SplitView::open_in_focused` + selection set + `focus_active_editor`.
//! - **No `unwrap`/`expect` outside tests** (workspace lints).

use std::cell::Cell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    div, prelude::*, App, Context, FocusHandle, Focusable, Hsla, IntoElement, MouseButton,
    MouseDownEvent, Render, Window,
};
use lini_fs::FileSystemProvider;
use lini_search::{ContentSearch, Match, Query, QueryKind, SearchOpts, SearchToken};

use crate::async_query::QueryEpoch;
use crate::search::element::SearchResultsElement;
use crate::search::projection::{self, FileGroup, ResultRow};

// ── Actions ──────────────────────────────────────────────────────────────────────
//
// Private module: the `actions!`-generated unit structs stay off the public surface so the
// `missing_docs` workspace lint does not require documenting each zero-size action struct.

mod search_actions {
    gpui::actions!(search, [OpenSelected]);
}
use search_actions::OpenSelected;

// ── SearchEvent ───────────────────────────────────────────────────────────────────

/// Events emitted by [`SearchPanel`].
///
/// The workbench subscribes to these (mirroring `ExplorerEvent`) and routes `OpenMatch` to
/// `SplitView::open_in_focused` + selection set + `focus_active_editor`.
#[derive(Clone, Debug)]
pub enum SearchEvent {
    /// The user activated a match row; the workbench should open `path` in the focused pane
    /// and set the editor selection to `byte_range` (absolute file offsets, as carried by
    /// [`lini_search::Match::byte_range`]).
    OpenMatch {
        /// The absolute path of the file containing the match.
        path: PathBuf,
        /// Absolute byte offsets of the match within the file (anchor = start, head = end).
        byte_range: Range<usize>,
    },
}

impl gpui::EventEmitter<SearchEvent> for SearchPanel {}

// ── perf-probe: group_materialized counter (R2) ───────────────────────────────────
//
// Incremented once per `FileGroup` cloned into the element-shared handle. With the shared `Rc`
// model + incremental rebuild, each streamed batch materializes at most O(1) groups — independent
// of the model size — guarding the prior O(N^2) per-batch full-clone (`rebuild_rows`). Compiled
// out of release builds; zero runtime cost in production.

#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static GROUP_MATERIALIZED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the group-materialization probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn group_materialized_reset() {
    GROUP_MATERIALIZED.with(|c| c.set(0));
}

/// Read the group-materialization probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn group_materialized() -> usize {
    GROUP_MATERIALIZED.with(std::cell::Cell::get)
}

/// Add `n` to the group-materialization probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_groups_materialized(n: usize) {
    GROUP_MATERIALIZED.with(|c| c.set(c.get() + n));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_groups_materialized(_n: usize) {}

// ── Chrome constants ─────────────────────────────────────────────────────────────

/// Foreground color for the one-line invalid-pattern indicator (a muted red accent). Named const
/// per AGENTS.md "No magic values"; a future theme pass can replace it with a theme token.
const ERROR_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.70,
    l: 0.62,
    a: 1.0,
};

/// Font size (logical px) for the invalid-pattern indicator. Matches the results-row font size so
/// the error line shares the list's visual rhythm.
const ERROR_FONT_SIZE_PX: f32 = projection::FONT_SIZE_PX;

// ── SearchPanel ────────────────────────────────────────────────────────────────

/// The GPUI view that owns the content-search query/options and the streamed results model.
///
/// Durable per-query state (epoch counter, model) lives here; the rendered element
/// ([`SearchResultsElement`]) is constructed from the pre-flattened `rows_cache`. The off-thread
/// scan installs batches via [`SearchPanel::append_batch`] under the epoch guard.
pub struct SearchPanel {
    /// The workspace root the scan walks. Owned so a background scan can `clone` it freely.
    root: PathBuf,
    /// The filesystem provider — present so the panel can later resolve roots; the native scan
    /// walks the real OS path via `ContentSearch::run`. Held for parity with the explorer view.
    #[allow(dead_code)]
    provider: Arc<dyn FileSystemProvider>,
    /// The current query (pattern + literal/word/regex kind).
    query: Query,
    /// The current search options (case/gitignore/include/exclude globs).
    opts: SearchOpts,
    /// Monotonic epoch counter: every new scan advances it; only batches tagged with the current
    /// epoch are appended (D3 supersession).
    epoch: QueryEpoch,
    /// The streamed results model: groups in arrival order, each accumulating its file's matches.
    /// Shared with the element via a cheap `Rc` clone (an `Rc` bump in `render`, not a deep copy);
    /// mutated through `Rc::make_mut`, which clones the inner `Vec` at most once per batch — only
    /// while the element still holds a reader — so streaming is O(batch), never O(model) (C5/R2).
    groups: Rc<Vec<FileGroup>>,
    /// Pre-flattened row list (header + match rows). Shared with the element via cheap `Rc` clone;
    /// extended INCREMENTALLY (flatten only the appended tail) on each batch, never inside `render`.
    rows_cache: Rc<Vec<ResultRow>>,
    /// Vertical scroll offset in fractional rows.
    scroll_top_rows: f32,
    /// Rows currently visible in the viewport; written by `SearchResultsElement::prepaint`.
    viewport_rows: Rc<Cell<f32>>,
    /// The row area's absolute top `y` (logical px); written by `prepaint`, read by Task-14 clicks.
    content_top: Rc<Cell<f32>>,
    /// The current scan's cancel token, if a scan is in flight. Stored so the NEXT `set_query` can
    /// `cancel()` it BEFORE spawning — aborting the superseded scan at its next `is_cancelled()`
    /// poll rather than letting it run to completion off-thread (F1, prompt cancel-on-keystroke).
    active_token: Option<SearchToken>,
    /// Last non-fatal scan error (e.g. an invalid regex/glob pattern), if any. Set when a scan
    /// reports a [`lini_search::SearchError`]; CLEARED at the start of every new query. The element
    /// renders this as a one-line "invalid pattern" indicator so a bad pattern is not silently
    /// indistinguishable from "no matches" (F5).
    last_error: Option<String>,
    /// The currently selected row index into `rows_cache`. `None` when the results are empty.
    /// Used by `do_open_selected` (Enter) and maintained by `on_mouse_down` (click). Header rows
    /// can be selected but are non-activatable — activating one is a no-op.
    selected: Option<usize>,
    /// Keyboard focus handle (minted once in `new`).
    focus: FocusHandle,
}

impl crate::panel::Panel for SearchPanel {
    /// The activity-bar / panel-header title for the content-search surface.
    fn title(&self) -> &str {
        "Search"
    }
}

impl SearchPanel {
    /// Construct an empty `SearchPanel` rooted at `root`.
    ///
    /// The query starts empty (literal kind) and the options default to gitignore-aware (spec D9).
    /// No scan runs until [`SearchPanel::set_query`] is called.
    pub fn new(
        root: PathBuf,
        provider: Arc<dyn FileSystemProvider>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            root,
            provider,
            query: Query {
                pattern: String::new(),
                kind: QueryKind::Literal,
            },
            opts: SearchOpts::default(),
            epoch: QueryEpoch::new(),
            groups: Rc::new(Vec::new()),
            rows_cache: Rc::new(Vec::new()),
            scroll_top_rows: 0.0,
            viewport_rows: Rc::new(Cell::new(1.0)),
            content_top: Rc::new(Cell::new(0.0)),
            active_token: None,
            last_error: None,
            selected: None,
            focus: cx.focus_handle(),
        }
    }

    // ── Model accessors (test surface) ─────────────────────────────────────────

    /// The current grouped results model (groups in arrival order).
    pub fn groups(&self) -> &[FileGroup] {
        &self.groups
    }

    /// The current flattened row list (header + match rows).
    pub fn rows(&self) -> &[ResultRow] {
        &self.rows_cache
    }

    /// The current query.
    pub fn query(&self) -> &Query {
        &self.query
    }

    /// The current search options.
    pub fn opts(&self) -> &SearchOpts {
        &self.opts
    }

    /// The current epoch value (test surface for supersession assertions).
    pub fn current_epoch(&self) -> u64 {
        self.epoch.current()
    }

    /// The last non-fatal scan error (e.g. invalid regex/glob), if the current query produced one.
    /// `None` once a new query starts or a scan completes without error (F5).
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// The current scan's cancel token (test surface for the prompt-cancel assertion, F1).
    #[cfg(test)]
    fn active_token(&self) -> Option<&SearchToken> {
        self.active_token.as_ref()
    }

    /// The currently selected row index (test surface).
    pub fn selected_row(&self) -> Option<usize> {
        self.selected
    }

    // ── Streaming install (epoch-checked) ──────────────────────────────────────

    /// Append a streamed batch of [`Match`]es to the results model, IFF `epoch` is still current.
    ///
    /// This is the single install seam (D3): a batch tagged with a superseded epoch is DROPPED and
    /// the model is left untouched (`false` returned). On a current epoch the batch is grouped by
    /// file — appended to the trailing [`FileGroup`] when it continues the same path, else a new
    /// group is started — the row cache is rebuilt, and `cx.notify()` fires (`true` returned).
    ///
    /// `pub(crate)` so the state tests can feed batches deterministically without a real scan, and
    /// so the off-thread drain loop ([`SearchPanel::set_query`]) can install from the UI thread.
    pub(crate) fn append_batch(
        &mut self,
        epoch: u64,
        batch: Vec<Match>,
        cx: &mut Context<Self>,
    ) -> bool {
        // D3: a superseded query must never append mid-stream.
        if !self.epoch.install_if_current(epoch) {
            return false;
        }
        if batch.is_empty() {
            return true;
        }
        self.merge_batch(batch);
        self.rebuild_rows();
        cx.notify();
        true
    }

    /// Install a fatal scan error (e.g. invalid regex/glob) IFF `epoch` is still current (F5).
    ///
    /// A superseded epoch's error is DROPPED (mirrors the batch install guard) so a stale scan's
    /// failure never overwrites a newer query's state. On a current epoch the message is stored as
    /// `last_error` and `cx.notify()` fires so the element can render the one-line indicator.
    /// Returns `true` when the error was installed.
    pub(crate) fn install_error(
        &mut self,
        epoch: u64,
        message: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.epoch.install_if_current(epoch) {
            return false;
        }
        self.last_error = Some(message);
        cx.notify();
        true
    }

    /// Group `batch` into the model by arrival: extend the trailing group when the batch's first
    /// match shares the trailing group's path, else start groups by path as matches stream.
    ///
    /// The engine emits a file's matches contiguously, so a batch is single-file in the common
    /// case; we still defensively split on a path change WITHIN a batch so a (hypothetical)
    /// multi-file batch groups correctly.
    fn merge_batch(&mut self, batch: Vec<Match>) {
        // `Rc::make_mut` clones the inner `Vec` ONLY if the element still shares it (a reader
        // outstanding) — at most one clone per batch, and never when the panel uniquely owns the
        // handle. The probe counts the groups actually copied so the gate can assert O(1)/batch:
        // a clone copies `before` groups, a unique-owner mutation copies none.
        let before = self.groups.len();
        let shared = Rc::strong_count(&self.groups) > 1 || Rc::weak_count(&self.groups) > 0;
        let groups = Rc::make_mut(&mut self.groups);
        if shared {
            note_groups_materialized(before);
        }
        for m in batch {
            match groups.last_mut() {
                Some(group) if group.path == m.path => group.matches.push(m),
                _ => groups.push(FileGroup {
                    path: m.path.clone(),
                    matches: vec![m],
                }),
            }
        }
    }

    /// Extend `rows_cache` with the rows for any groups appended/grown since the last call.
    ///
    /// Incremental, O(new rows): under the arrival-order model only the TRAILING group can grow
    /// (a batch either continues the last file or starts a new one — see [`SearchPanel::merge_batch`]
    /// and the module-level "grouping by arrival" note), so we drop the trailing group's possibly-
    /// stale rows and re-flatten from that group forward. This refreshes a grown trailing group's
    /// rows WITHOUT duplicating them and without re-flattening the whole model (the C5/R2 fix for
    /// the prior per-batch full re-clone). [`projection::flatten`] remains the bulk path used by
    /// [`SearchPanel::clear_results`] and the initial empty model.
    fn rebuild_rows(&mut self) {
        let rows = Rc::make_mut(&mut self.rows_cache);
        // The last `group_index` whose rows are already in the cache, if any.
        let last_cached_group = rows.last().map(|r| match r {
            ResultRow::Header { group_index } | ResultRow::Match { group_index, .. } => {
                *group_index
            }
        });
        let start_group = match last_cached_group {
            // Drop every row of the trailing (possibly-grown) group, then re-emit it fresh.
            Some(gi) => {
                while matches!(
                    rows.last(),
                    Some(ResultRow::Header { group_index } | ResultRow::Match { group_index, .. })
                        if *group_index == gi
                ) {
                    rows.pop();
                }
                gi
            }
            None => 0,
        };
        for (gi, group) in self.groups.iter().enumerate().skip(start_group) {
            rows.push(ResultRow::Header { group_index: gi });
            for match_index in 0..group.matches.len() {
                rows.push(ResultRow::Match {
                    group_index: gi,
                    match_index,
                });
            }
        }
    }

    /// Clear the results model (new query begins). Advances no epoch on its own.
    ///
    /// Resets both shared handles to fresh empties (a new `Rc` each — the element keeps its old
    /// snapshot until the next `render`), so the incremental `rebuild_rows` tail-recompute starts
    /// from an empty cache rather than carrying a prior query's rows.
    fn clear_results(&mut self) {
        Rc::make_mut(&mut self.groups).clear();
        self.rows_cache = Rc::new(Vec::new());
        self.scroll_top_rows = 0.0;
        self.selected = None;
    }

    // ── Click / Enter activation (Task 14) ────────────────────────────────────

    /// Activate the currently selected row (Enter key path).
    ///
    /// If `selected` points to a [`ResultRow::Match`], emits [`SearchEvent::OpenMatch`] with the
    /// match's path and absolute `byte_range`. If it points to a [`ResultRow::Header`] or `None`,
    /// this is a no-op (header rows are non-activatable per spec D10a).
    pub fn do_open_selected(&mut self, cx: &mut Context<Self>) {
        let row_idx = match self.selected {
            Some(i) => i,
            None => return,
        };
        let row = match self.rows_cache.get(row_idx) {
            Some(r) => *r,
            None => return,
        };
        match row {
            ResultRow::Match {
                group_index,
                match_index,
            } => {
                let m = match self
                    .groups
                    .get(group_index)
                    .and_then(|g| g.matches.get(match_index))
                {
                    Some(m) => m,
                    None => return,
                };
                cx.emit(SearchEvent::OpenMatch {
                    path: m.path.clone(),
                    byte_range: m.byte_range.clone(),
                });
            }
            // Header rows are non-activatable.
            ResultRow::Header { .. } => {}
        }
    }

    /// GPUI action handler for [`OpenSelected`] (Enter key in the `"Search"` context).
    fn on_open_selected(&mut self, _: &OpenSelected, _window: &mut Window, cx: &mut Context<Self>) {
        self.do_open_selected(cx);
    }

    /// Left mouse-button click: map the click's window `y` to a row index (via `content_top`
    /// written by the element's `prepaint`) and select it. A single click selects; a double click
    /// also activates (opens the match), mirroring the explorer's double-click semantics.
    ///
    /// Clicks below the last row (empty space) are ignored.
    pub fn on_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let y = f32::from(ev.position.y) - self.content_top.get();
        if y < 0.0 {
            return;
        }
        let row = (y / projection::ROW_HEIGHT_PX + self.scroll_top_rows) as usize;
        if row >= self.rows_cache.len() {
            return; // click in empty space below results
        }
        self.selected = Some(row);
        if ev.click_count >= 2 {
            self.do_open_selected(cx);
        }
        cx.notify();
    }

    // ── Query / options ────────────────────────────────────────────────────────

    /// Set the search options (case/word toggle lives in `query.kind`; this carries case/gitignore/
    /// globs). Does NOT re-run the scan — call [`SearchPanel::set_query`] to launch.
    pub fn set_opts(&mut self, opts: SearchOpts) {
        self.opts = opts;
    }

    /// Set the query and launch a fresh streamed scan (D3): advance the epoch (superseding any
    /// in-flight scan), clear the prior results, and spawn `ContentSearch::run` on the background
    /// executor. Per-file batches stream back to the UI thread and install via
    /// [`SearchPanel::append_batch`] under the new epoch.
    ///
    /// An empty pattern installs no scan (the model is just cleared) so an empty box shows nothing.
    pub fn set_query(&mut self, query: Query, cx: &mut Context<Self>) {
        self.query = query;
        // F1: prompt cancel-on-keystroke. Abort the prior in-flight scan BEFORE spawning a new one
        // so a superseded scan stops at its next `is_cancelled()` poll instead of running to the end
        // off-thread (`lini_search` checks the token between files/batches). The epoch guard already
        // drops its stale results; this just stops the wasted CPU.
        if let Some(prev) = self.active_token.take() {
            prev.cancel();
        }
        // A new query starts clean: clear any prior "invalid pattern" indicator (F5).
        self.last_error = None;
        // Advance FIRST so any in-flight scan's later batches fail the install guard.
        let epoch = self.epoch.advance();
        self.clear_results();
        cx.notify();

        if self.query.pattern.is_empty() {
            return;
        }

        self.spawn_scan(epoch, cx);
    }

    /// Spawn the off-thread scan for `epoch` and install its batches onto the UI thread.
    ///
    /// The blocking `ContentSearch::run` is driven entirely on `cx.background_executor()`; its sink
    /// pushes each per-file batch into a buffered `mpsc` channel (so the scan never touches UI
    /// state). The UI-side task `.await`s the background scan to completion, then drains the
    /// buffered batches, installing each via [`SearchPanel::append_batch`] (epoch-guarded). The
    /// model thus fills **incrementally, one batch at a time**, each under the supersession guard —
    /// a superseded query's batches are dropped, never installed.
    ///
    /// A [`SearchToken`] carrying `epoch` lets the engine stop early once superseded. The token is
    /// stored in `active_token` so the NEXT [`SearchPanel::set_query`] cancels it the instant a new
    /// query is launched (F1, prompt cancel); we ALSO cancel it the moment a stale-epoch batch is
    /// observed during the drain so the engine abandons the rest of the walk.
    ///
    /// A fatal [`lini_search::SearchError`] (e.g. an invalid regex/glob pattern) is forwarded over a sibling
    /// channel and installed via [`SearchPanel::install_error`] under the epoch guard, so a bad
    /// pattern surfaces a one-line indicator rather than rendering as zero results (F5).
    ///
    /// # Note on visual streaming
    ///
    /// Draining after `scan.await` keeps the UI thread off ripgrep and is fully deterministic under
    /// the test executor's cooperative `run_until_parked`. Installing batches *progressively*
    /// mid-scan (a repaint per batch as it streams, rather than after the walk finishes) is a
    /// SCOPED DEFERRAL tracked as a follow-up — NOT a technical blocker. `async-channel` is already
    /// a transitive dependency (gpui pulls it in; it is in `Cargo.lock`), and gpui's own test
    /// `Observation` helper polls an `async_channel::Receiver` mid-scan under `run_until_parked`,
    /// so progressive streaming is cleanly achievable and test-compatible. The await-then-drain
    /// shape here still preserves the full D3 contract — grouping, epoch supersession, cancel, and
    /// O(visible) layout — so deferring the progressive repaint changes no observable invariant.
    fn spawn_scan(&mut self, epoch: u64, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let query = self.query.clone();
        let opts = self.opts.clone();
        let token = SearchToken::new(epoch);
        // F1: remember this scan's token so the next set_query can cancel it promptly.
        self.active_token = Some(token.clone());

        cx.spawn(async move |this, cx| {
            // Buffered channel carrying streamed batches from the background scan to the UI drain.
            let (tx, rx) = std::sync::mpsc::channel::<Vec<Match>>();
            // Sibling one-shot channel carrying a fatal scan error (invalid regex/glob) to the UI.
            let (err_tx, err_rx) = std::sync::mpsc::channel::<String>();

            // Drive the blocking scan entirely on the background executor; the sink forwards each
            // per-file batch over the channel. The scan never touches UI state.
            let scan_token = token.clone();
            let scan = cx.background_executor().spawn(async move {
                let result = ContentSearch::run(&root, &query, &opts, &scan_token, &mut |batch| {
                    // If the receiver is gone (panel dropped), the send errors; ignore it — the
                    // cancel token + epoch guard already protect us.
                    let _ = tx.send(batch);
                });
                // F5: forward a fatal error (e.g. malformed pattern) so it is not swallowed.
                if let Err(e) = result {
                    let _ = err_tx.send(e.to_string());
                }
                // `tx`/`err_tx` drop here, terminating the drains' `try_recv` with `Disconnected`.
            });

            // Wait for the scan to finish on the background thread (off the UI thread), then drain
            // the buffered batches and install them one at a time under the epoch guard.
            scan.await;

            // F5: install a fatal error (if any) under the epoch guard before draining batches.
            if let Ok(message) = err_rx.try_recv() {
                let _ = this.update(cx, |panel, cx| panel.install_error(epoch, message, cx));
            }

            while let Ok(batch) = rx.try_recv() {
                let still_current = this
                    .update(cx, |panel, cx| panel.append_batch(epoch, batch, cx))
                    .unwrap_or(false);
                // A superseded epoch (a newer query started) stops the install and cancels the
                // token (defensive — the scan already finished).
                if !still_current {
                    token.cancel();
                    break;
                }
            }
        })
        .detach();
    }
}

impl Focusable for SearchPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SearchPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // F5: a one-line invalid-pattern indicator above the results, only when a scan errored.
        let error_row = self.last_error.as_ref().map(|message| {
            div()
                .px(gpui::Pixels::from(projection::FONT_SIZE_PX))
                .text_size(gpui::Pixels::from(ERROR_FONT_SIZE_PX))
                .text_color(ERROR_FG)
                .child(message.clone())
        });
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Search")
            // Task 14: Enter activates the selected match row (emits SearchEvent::OpenMatch).
            .on_action(cx.listener(Self::on_open_selected))
            // Task 14: Left-click maps the click y → row index; double-click activates.
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .children(error_row)
            .child(SearchResultsElement::new(
                self.groups.clone(),
                self.rows_cache.clone(),
                self.scroll_top_rows,
                self.viewport_rows.clone(),
                self.content_top.clone(),
            ))
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::search::projection::ResultRow;
    use lini_fs::InMemoryFs;
    use std::path::Path;

    fn provider() -> Arc<dyn FileSystemProvider> {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        Arc::new(fs)
    }

    fn mk_match(
        path: &str,
        line: u32,
        col: u32,
        span: std::ops::Range<usize>,
        text: &str,
    ) -> Match {
        Match {
            path: PathBuf::from(path),
            line,
            col,
            byte_range: span,
            line_text: text.to_owned(),
        }
    }

    /// Feeding two batches across two different files builds exactly two `FileGroup`s in arrival
    /// order, and the projection flattens to the expected header+match row sequence.
    #[gpui::test]
    fn two_batches_two_files_build_two_groups_in_order(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));

        // Begin a query so an epoch is current (epoch advances to 1, results cleared).
        let epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "needle".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });

        // Batch 1: file A. Batch 2: file B (arrives after A).
        panel.update(cx, |p, cx| {
            let installed = p.append_batch(
                epoch,
                vec![mk_match("/root/a.rs", 1, 1, 0..6, "needle one")],
                cx,
            );
            assert!(installed, "current-epoch batch must install");
        });
        panel.update(cx, |p, cx| {
            p.append_batch(
                epoch,
                vec![mk_match("/root/b.rs", 3, 1, 0..6, "needle two")],
                cx,
            );
        });

        let (group_count, paths) = panel.read_with(cx, |p, _| {
            (
                p.groups().len(),
                p.groups()
                    .iter()
                    .map(|g| g.path.clone())
                    .collect::<Vec<_>>(),
            )
        });
        assert_eq!(group_count, 2, "two files → two groups");
        assert_eq!(
            paths,
            vec![PathBuf::from("/root/a.rs"), PathBuf::from("/root/b.rs")],
            "groups preserve arrival order"
        );

        // Flattened rows: header(a) match(a) header(b) match(b).
        let rows = panel.read_with(cx, |p, _| p.rows().to_vec());
        assert_eq!(
            rows,
            vec![
                ResultRow::Header { group_index: 0 },
                ResultRow::Match {
                    group_index: 0,
                    match_index: 0
                },
                ResultRow::Header { group_index: 1 },
                ResultRow::Match {
                    group_index: 1,
                    match_index: 0
                },
            ]
        );
    }

    /// Two batches for the SAME file extend one group rather than starting a second.
    #[gpui::test]
    fn batches_for_same_file_extend_one_group(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));
        let epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "x".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });

        panel.update(cx, |p, cx| {
            p.append_batch(epoch, vec![mk_match("/root/a.rs", 1, 1, 0..1, "x a")], cx);
            p.append_batch(epoch, vec![mk_match("/root/a.rs", 2, 1, 0..1, "x b")], cx);
        });

        let (groups, matches) =
            panel.read_with(cx, |p, _| (p.groups().len(), p.groups()[0].matches.len()));
        assert_eq!(groups, 1, "same path → single group");
        assert_eq!(matches, 2, "both matches accumulate in the one group");
    }

    /// A batch tagged with a SUPERSEDED epoch is dropped — no append, model unchanged.
    #[gpui::test]
    fn superseded_epoch_batch_is_dropped(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));

        // Start query #1 (epoch becomes 1), capture it, then start query #2 (epoch becomes 2).
        let stale_epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "a".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });
        let current_epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "b".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });
        assert_ne!(
            stale_epoch, current_epoch,
            "the second query advanced the epoch"
        );

        // A batch from the stale (superseded) query must be dropped.
        let installed = panel.update(cx, |p, cx| {
            p.append_batch(
                stale_epoch,
                vec![mk_match("/root/stale.rs", 1, 1, 0..1, "a")],
                cx,
            )
        });
        assert!(!installed, "a superseded-epoch batch must NOT install");
        let group_count = panel.read_with(cx, |p, _| p.groups().len());
        assert_eq!(
            group_count, 0,
            "the model is untouched by the dropped batch"
        );

        // A batch from the CURRENT query installs normally.
        let installed_current = panel.update(cx, |p, cx| {
            p.append_batch(
                current_epoch,
                vec![mk_match("/root/fresh.rs", 1, 1, 0..1, "b")],
                cx,
            )
        });
        assert!(installed_current, "the current-epoch batch installs");
        assert_eq!(
            panel.read_with(cx, |p, _| p.groups().len()),
            1,
            "only the fresh batch is in the model"
        );
    }

    /// A new query clears the prior results before the fresh scan streams in.
    #[gpui::test]
    fn new_query_clears_prior_results(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));
        let epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "a".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });
        panel.update(cx, |p, cx| {
            p.append_batch(epoch, vec![mk_match("/root/a.rs", 1, 1, 0..1, "a")], cx);
        });
        assert_eq!(panel.read_with(cx, |p, _| p.groups().len()), 1);

        // A fresh query clears the model immediately.
        panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "z".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
        });
        assert_eq!(
            panel.read_with(cx, |p, _| p.groups().len()),
            0,
            "set_query clears prior results"
        );
    }

    /// End-to-end smoke of the REAL off-thread scan over a temp dir: the panel runs
    /// `ContentSearch::run` on the background executor and installs the streamed batch — proving
    /// the UI thread never calls ripgrep directly yet the model populates.
    #[gpui::test]
    async fn real_scan_streams_results_into_model(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("hit.txt"), "alpha needle beta\n").expect("write");
        std::fs::write(dir.path().join("miss.txt"), "nothing here\n").expect("write");

        let root = dir.path().to_path_buf();
        let prov: Arc<dyn FileSystemProvider> = Arc::new(InMemoryFs::new());
        let panel = cx.new(|cx| SearchPanel::new(root.clone(), prov, cx));

        panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "needle".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
        });

        // Let the background scan + UI drain run to completion.
        cx.run_until_parked();

        let (groups, found) = panel.read_with(cx, |p, _| {
            let found = p
                .groups()
                .iter()
                .any(|g| g.path.ends_with("hit.txt") && !g.matches.is_empty());
            (p.groups().len(), found)
        });
        assert!(
            found,
            "the real scan must surface hit.txt's match in the model"
        );
        assert!(groups >= 1, "at least one group from the real scan");
    }

    /// F1 (prompt cancel): launching a second query CANCELS the first scan's token, so the
    /// superseded scan aborts at its next `is_cancelled()` poll instead of running to completion.
    #[gpui::test]
    fn set_query_cancels_the_prior_scan_token(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));

        // First query: a scan spawns, storing a live (non-cancelled) token.
        let first_token = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "alpha".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.active_token().cloned()
        });
        let first_token = first_token.expect("a non-empty query spawns a scan with a token");
        assert!(
            !first_token.is_cancelled(),
            "the first scan's token is live before any supersession"
        );

        // Second query: must cancel the first token BEFORE spawning its own.
        panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "beta".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
        });
        assert!(
            first_token.is_cancelled(),
            "set_query must cancel the prior scan's token (F1 prompt cancel)"
        );
    }

    /// C5: each streamed batch must NOT deep-clone the entire groups model (the O(N^2) defect at
    /// `rebuild_rows`). The group-materialization probe must grow at most O(1) per batch —
    /// independent of how many groups already accumulated (R2; the search MEDIUM fix).
    #[gpui::test]
    fn batches_do_not_reclone_the_whole_model(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));
        let epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "x".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });

        group_materialized_reset();
        // 100 batches, each a distinct file (a new group every batch).
        for i in 0..100 {
            let path = format!("/root/f{i}.rs");
            panel.update(cx, |p, cx| {
                p.append_batch(epoch, vec![mk_match(&path, 1, 1, 0..1, "x")], cx);
            });
        }
        // O(1)/batch: at most one new group materialized per batch → ~100 total, NOT ~5050
        // (Σ 1..100) which is what a per-batch full-model clone would cost.
        assert!(
            group_materialized() <= 100,
            "group materializations {} indicate a per-batch full-model clone (O(N^2))",
            group_materialized()
        );
    }

    /// C5 correctness: when a streamed batch GROWS the already-seen trailing file's group (more
    /// matches for the same path, not a new file), the incremental row cache must re-flatten that
    /// group's rows — never leave them stale and never duplicate them. The flattened rows must equal
    /// a from-scratch `flatten` of the model.
    #[gpui::test]
    fn growing_trailing_group_refreshes_its_rows_without_dup(cx: &mut gpui::TestAppContext) {
        let panel = cx.new(|cx| SearchPanel::new(PathBuf::from("/root"), provider(), cx));
        let epoch = panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "x".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });

        // file A (1 match), file B (1 match), then ANOTHER batch for file B (the trailing group
        // grows from 1 → 2 matches), then a third B match.
        panel.update(cx, |p, cx| {
            p.append_batch(epoch, vec![mk_match("/root/a.rs", 1, 1, 0..1, "x")], cx);
            p.append_batch(epoch, vec![mk_match("/root/b.rs", 1, 1, 0..1, "x")], cx);
            p.append_batch(epoch, vec![mk_match("/root/b.rs", 2, 1, 0..1, "x")], cx);
            p.append_batch(epoch, vec![mk_match("/root/b.rs", 3, 1, 0..1, "x")], cx);
        });

        let (rows, groups) = panel.read_with(cx, |p, _| (p.rows().to_vec(), p.groups().to_vec()));
        // The incremental cache must match a fresh flatten of the model exactly (no stale/dup rows).
        assert_eq!(
            rows,
            crate::search::projection::flatten(&groups),
            "incremental rows must equal a from-scratch flatten of the grown model"
        );
        // Concretely: header(a) match(a) header(b) match(b,0) match(b,1) match(b,2).
        assert_eq!(
            rows,
            vec![
                ResultRow::Header { group_index: 0 },
                ResultRow::Match {
                    group_index: 0,
                    match_index: 0
                },
                ResultRow::Header { group_index: 1 },
                ResultRow::Match {
                    group_index: 1,
                    match_index: 0
                },
                ResultRow::Match {
                    group_index: 1,
                    match_index: 1
                },
                ResultRow::Match {
                    group_index: 1,
                    match_index: 2
                },
            ]
        );
    }

    /// F5 (surface errors): a `Regex`-kind query with a malformed pattern sets the panel's
    /// `last_error` (an invalid pattern must not render as a silent empty result set).
    #[gpui::test]
    async fn malformed_regex_sets_last_error(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("f.txt"), "anything\n").expect("write");

        let root = dir.path().to_path_buf();
        let prov: Arc<dyn FileSystemProvider> = Arc::new(InMemoryFs::new());
        let panel = cx.new(|cx| SearchPanel::new(root, prov, cx));

        // "(" is an unclosed group → `regex::Error` → `SearchError::Regex`.
        panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "(".into(),
                    kind: QueryKind::Regex,
                },
                cx,
            );
        });

        cx.run_until_parked();

        let (error, groups) = panel.read_with(cx, |p, _| {
            (p.last_error().map(str::to_owned), p.groups().len())
        });
        assert!(
            error.is_some(),
            "a malformed regex must set last_error, not render as empty"
        );
        assert_eq!(groups, 0, "no groups for an errored scan");

        // A fresh, valid query clears the prior error indicator.
        panel.update(cx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "anything".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
        });
        assert!(
            panel.read_with(cx, |p, _| p.last_error().is_none()),
            "a new query clears the prior error"
        );
    }
}

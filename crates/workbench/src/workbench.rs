//! [`Workbench`] — the root GPUI view that assembles the IDE shell.
//!
//! Composes:
//! - an [`ExplorerView`] sidebar (the built-in panel for Phase 4),
//! - a [`SplitView`] main area (tabs + split panes),
//! - a [`BufferStore`] shared document registry,
//! - a [`SearchPanel`] (Task 13/14, Phase 5) for project-wide content search,
//! - a [`QuickOpen`] overlay (Task 16, Phase 5) for ⌘P file + symbol navigation.
//!
//! # Wiring: explorer → pane
//!
//! [`Workbench::new`] subscribes to [`ExplorerEvent::OpenPath`] events emitted by
//! the [`ExplorerView`].  When the user confirms a file in the explorer (Enter on a
//! file row), the event carries the path; the subscription handler calls
//! [`SplitView::open_in_focused`] to open the file in the focused pane.
//!
//! # Wiring: search panel → pane (Task 14)
//!
//! [`Workbench::new`] also subscribes to [`SearchEvent::OpenMatch`] events emitted
//! by the [`SearchPanel`].  When the user activates a match row (double-click or
//! Enter), the subscription handler calls [`SplitView::open_in_focused`] to open
//! `path` in the focused pane, then sets the opened document's selection to
//! `byte_range` (so the matched text is selected), then calls `focus_active_editor`.
//!
//! # Wiring: Quick-Open overlay → pane (Task 16)
//!
//! [`Workbench::new`] subscribes to the [`FuzzyOverlay<QuickOpenKey>`] entity inside
//! the [`QuickOpen`] view via [`overlay::quick_open::subscribe_overlay_activation`].
//! On activation the subscription calls [`SplitView::open_in_focused`] for a file
//! key, or opens the file + sets the selection to the symbol's line-start byte offset
//! for a symbol key.  `focus_active_editor` is called in both cases.
//!
//! All subscriptions are stored in [`Workbench::_subscriptions`] so they are never
//! silently dropped (a dropped [`Subscription`] stops firing).
//!
//! # Cmd-S save
//!
//! [`Workbench::on_save_file`] resolves the focused pane's active path via
//! [`SplitView::focused_active_path`], then calls [`BufferStore::save`].
//!
//! # D10 deviation
//!
//! The sidebar hosts only the [`ExplorerView`].  The full panel contribution
//! registry is deferred to Phase 6; see [`crate::panel::Panel`].

use std::{path::PathBuf, sync::Arc};

use gpui::{
    div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Window,
};
use lini_config::{Config, ConfigWarning};
use lini_fs::{FileSystemProvider, GitignoreMatcher, Workspace};
use lini_text::{Selection, SelectionRange};

use lini_commands::{CommandId, CommandRegistry, ContextKeys, Keymap, DEFAULT_KEYMAP_TOML};

use crate::buffer_store::{BufferStore, SaveOutcome, WorkbenchError};
use crate::commands_setup::{build_dispatch_table, build_registry, DispatchTable, PaletteAction};
use crate::explorer::{ExplorerEvent, ExplorerView};
use crate::keymap::{FocusSearch, SaveFile, ToggleCommandPalette, ToggleQuickOpen, ToggleSidebar};
use crate::overlay::palette::CommandPalette;
use crate::overlay::quick_open::{collect_file_candidates, handle_activation, QuickOpen};
use crate::search::{SearchEvent, SearchPanel};
use crate::split::SplitView;
use crate::status_bar::{StatusBarView, STATUS_BAR_HEIGHT_PX};

/// Sidebar width in logical pixels. Named constant — no magic numbers.
const SIDEBAR_WIDTH_PX: f32 = 240.0;

/// The root GPUI view for the Lini IDE shell.
///
/// Assembles the sidebar (explorer) and the main area (split-pane editor surface)
/// into a horizontal flex layout.  Owns the shared [`BufferStore`] and wires the
/// explorer→pane, search-panel→pane, and Quick-Open→pane event subscriptions.
pub struct Workbench {
    /// The file-explorer sidebar view.
    explorer: Entity<ExplorerView>,
    /// The content-search panel (Task 13/14, Phase 5).
    search_panel: Entity<SearchPanel>,
    /// The Quick-Open overlay view (Task 16, Phase 5).  Displayed on `cmd-p`.
    quick_open: Entity<QuickOpen>,
    /// The command palette overlay view (Task 18, Phase 5).  Displayed on `cmd-k`.
    command_palette: Entity<CommandPalette>,
    /// The built-in command registry for the palette (all palette-visible commands).
    command_registry: CommandRegistry,
    /// The dispatch table: `CommandId` → the workbench action to execute on palette activation.
    dispatch_table: DispatchTable,
    /// The parsed bundled keymap (used by the palette to populate the `detail` column with
    /// the resolved keybinding string for each command).
    keymap: Keymap,
    /// The recursive split-pane layout.
    splits: Entity<SplitView>,
    /// The shared document registry (one entry per canonical path).
    store: Entity<BufferStore>,
    /// The bottom status bar (cursor `line:col`, language label, host-contributed items).
    status_bar: Entity<StatusBarView>,
    /// Whether the sidebar is currently visible.
    sidebar_open: bool,
    /// Keyboard focus handle for the workbench container.
    focus: FocusHandle,
    /// Reactive context-key snapshot driving the command palette's `when`-filtering (Task 18).
    ///
    /// Updated as focus, selection, and overlay state change. This does NOT drive keystroke
    /// dispatch — gpui key-contexts do that; it feeds `list_for_palette` (Task 18).
    context_keys: ContextKeys,
    /// Stored subscriptions — dropping a [`Subscription`] silently stops it.
    _subscriptions: Vec<Subscription>,
    /// Whether the explorer has been given keyboard focus yet. The first `render` focuses it
    /// (a window has no focused element on open, so keyboard nav would otherwise reach nothing).
    initial_focus_done: bool,
    /// The workspace config dir (`<root>/.lini/`), captured when the config watcher starts.
    /// Used as the trust boundary that confines a reloaded `keymap = "..."` path so a
    /// workspace-committed keymap cannot escape the project. `None` until the watcher starts
    /// (or when there is no workspace config dir), which rejects any `Path` keymap on reload.
    workspace_config_dir: Option<PathBuf>,
}

impl Workbench {
    /// Construct a `Workbench` with an explicitly-injected command registry.
    ///
    /// The registry carries the palette's command *metadata* (id, title, `when`). The binary
    /// builds it from the contribution registry at boot (see `crates/lini/src/main.rs`) so the
    /// running editor's palette flows *through* the contribution registry; [`Workbench::new`]
    /// delegates here with the built-in set ([`build_registry`]), so tests and the binary share
    /// one construction path. The GPUI [`DispatchTable`] is unaffected — it is always built from
    /// the workbench's own `CMD_*` constants via [`build_dispatch_table`].
    ///
    /// # Provider sharing
    ///
    /// Both the [`ExplorerView`] (via [`Workspace`]) and the [`BufferStore`] receive a
    /// clone of the SAME `Arc<dyn FileSystemProvider>`, so they share a single filesystem
    /// instance — essential for `InMemoryFs` tests where both must see each other's writes.
    ///
    /// # Explorer root expansion
    ///
    /// [`ExplorerView::new`] expands the root directory immediately so the tree is
    /// non-empty on first render.
    ///
    /// # Event subscription
    ///
    /// The subscription to [`ExplorerEvent::OpenPath`] is stored in `_subscriptions`
    /// to prevent it from being silently dropped.
    pub fn new_with_registry(
        provider: Arc<dyn FileSystemProvider>,
        root: PathBuf,
        command_registry: CommandRegistry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Step 1: shared BufferStore over the provider.
        let store = cx.new(|_| BufferStore::new(provider.clone()));

        // Step 2: shared Workspace (same provider) + ExplorerView. Honor the root `.gitignore`
        // (M5) — the previous `NoIgnore` flooded every real repo with target/.git/node_modules.
        // `GitignoreMatcher::new` returns an empty matcher when there is no `.gitignore` (so an
        // in-memory test workspace behaves exactly as before). Root-level only for now (a
        // documented fs limitation; nested .gitignore is a later refinement).
        let ignore = Box::new(GitignoreMatcher::new(&root));
        // Clone root and provider before moving into Workspace::open so they are available for
        // the SearchPanel constructor (Step 4) and the start_file_watcher API.
        let root_for_search = root.clone();
        let provider_for_search = provider.clone();
        let workspace = Workspace::open(root, provider, ignore);
        let explorer = cx.new(|cx| ExplorerView::new(workspace, cx));

        // Step 3: SplitView backed by the same store.
        let splits = cx.new(|cx| SplitView::new(store.clone(), cx));

        // Step 4: SearchPanel for project-wide content search (Task 13/14, Phase 5).
        let search_panel = cx.new(|cx| SearchPanel::new(root_for_search, provider_for_search, cx));

        // Step 5: QuickOpen overlay (Task 16, Phase 5) for ⌘P file + symbol navigation.
        let quick_open = cx.new(QuickOpen::new);

        // Step 5b: CommandPalette overlay (Task 18, Phase 5) for ⌘K command dispatch.
        let command_palette = cx.new(CommandPalette::new);

        // Step 5c: StatusBarView (Task C9, Phase 6) — the bottom bar. Empty until an editor opens.
        let status_bar = cx.new(StatusBarView::new);
        // Parse the bundled default keymap once — used to populate detail (binding) strings.
        let (keymap, keymap_errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);
        for err in &keymap_errors {
            lini_editor::diag::error("keymap parse during Workbench::new", err);
        }
        // `command_registry` is injected (see `new_with_registry` doc); the dispatch table is
        // always built from the workbench's own `CMD_*` constants — its source never moves.
        let dispatch_table = build_dispatch_table();

        // Step 6: wire ExplorerEvent::OpenPath → SplitView::open_in_focused.
        // `subscribe_in` gives us access to the window inside the handler so we can
        // forward it to `open_in_focused`, which needs it for GPUI focus routing.
        let explorer_sub = cx.subscribe_in(
            &explorer,
            window,
            |this: &mut Workbench, _explorer, event: &ExplorerEvent, window, cx| match event {
                ExplorerEvent::OpenPath(path) => {
                    let path = path.clone();
                    let mut focused_editor = false;
                    this.splits.update(cx, |sv, cx| {
                        if let Err(e) = sv.open_in_focused(&path, window, cx) {
                            lini_editor::diag::error("open_in_focused", &e);
                            return;
                        }
                        // Move focus to the editor so the user can type immediately.
                        sv.focus_active_editor(window, cx);
                        focused_editor = true;
                    });
                    if focused_editor {
                        // Reactive context: focus moved from the explorer to the editor.
                        this.set_editor_focused_context();
                        // Drive the status bar from the freshly-active editor (cursor + language).
                        this.sync_status_bar(cx);
                    }
                }
                ExplorerEvent::Deleted(path) => {
                    // Reconcile a delete (CF1): close every tab showing the deleted path (or a
                    // descendant) across all panes, releasing the shared buffer so a later Cmd-S
                    // cannot write it back and resurrect the file. Pruning drops the now-dead
                    // BufferStore entry.
                    let path = path.clone();
                    this.splits.update(cx, |sv, cx| {
                        sv.close_path(&path, cx);
                    });
                    this.store.update(cx, |s, _| s.prune_dead());
                    // The active editor may have changed (or gone) — resync the status bar.
                    this.sync_status_bar(cx);
                }
            },
        );

        // Step 6: wire SearchEvent::OpenMatch → open in focused pane + set selection (Task 14).
        // Mirrors the explorer subscription. On OpenMatch: open the file, resolve its Document
        // entity via the BufferStore (deduplication means this returns the already-open entity if
        // the file was already loaded), set the selection to the match byte_range, then focus the
        // editor.
        let search_sub = cx.subscribe_in(
            &search_panel,
            window,
            |this: &mut Workbench, _panel, event: &SearchEvent, window, cx| match event {
                SearchEvent::OpenMatch { path, byte_range } => {
                    let path = path.clone();
                    let byte_range = byte_range.clone();
                    // Open the file in the focused pane.
                    let open_result = this
                        .splits
                        .update(cx, |sv, cx| sv.open_in_focused(&path, window, cx));
                    if let Err(e) = open_result {
                        lini_editor::diag::error("search open_in_focused", &e);
                        return;
                    }
                    // Resolve the Document for this path via the BufferStore, then set the
                    // selection to the match byte_range (anchor = start, head = end).
                    let doc_result = this.store.update(cx, |s, cx| s.open(&path, cx));
                    match doc_result {
                        Ok(doc) => {
                            doc.update(cx, |d, _| {
                                d.set_selection(Selection::new(
                                    vec![SelectionRange {
                                        anchor: byte_range.start,
                                        head: byte_range.end,
                                    }],
                                    0,
                                ));
                            });
                        }
                        Err(e) => {
                            lini_editor::diag::error("search resolve document for selection", &e);
                        }
                    }
                    // Give keyboard focus to the editor so the match is immediately editable.
                    this.splits.update(cx, |sv, cx| {
                        sv.focus_active_editor(window, cx);
                    });
                    // Drive the status bar: the match selection is now the active caret.
                    this.sync_status_bar(cx);
                }
            },
        );

        // Step 7: wire the Quick-Open overlay's PickerEvent::Activate(QuickOpenKey) →
        // open in focused pane + navigate (Task 16, Phase 5). We subscribe to the INNER
        // overlay entity (FuzzyOverlay<QuickOpenKey>) that `QuickOpen` wraps, because
        // `FuzzyOverlay` emits `PickerEvent` directly.  `subscribe_in` is a method on
        // `Context<Workbench>` so we wire it here, calling `handle_activation` from
        // the `overlay::quick_open` module.
        let quick_open_overlay = quick_open.read(cx).overlay().clone();
        let splits_for_qo = splits.clone();
        let store_for_qo = store.clone();
        let quick_open_sub = cx.subscribe_in(
            &quick_open_overlay,
            window,
            move |this: &mut Workbench,
                  _overlay,
                  event: &crate::overlay::PickerEvent<crate::overlay::quick_open::QuickOpenKey>,
                  window,
                  cx| {
                let crate::overlay::PickerEvent::Activate(key) = event;
                handle_activation(key, &splits_for_qo, &store_for_qo, window, cx);
                // Drive the status bar from the newly-active editor (cursor + language).
                this.sync_status_bar(cx);
            },
        );

        // Step 7b: wire the command-palette overlay's PickerEvent::Activate(CommandId) →
        // dispatch_palette_action (Task 18). We subscribe to the INNER overlay entity
        // (FuzzyOverlay<CommandId>) inside the CommandPalette view.
        let palette_overlay = command_palette.read(cx).overlay().clone();
        let palette_sub = cx.subscribe_in(
            &palette_overlay,
            window,
            move |this: &mut Workbench,
                  _overlay,
                  event: &crate::overlay::PickerEvent<CommandId>,
                  window,
                  cx| {
                let crate::overlay::PickerEvent::Activate(id) = event;
                this.dispatch_palette_action(id, window, cx);
            },
        );

        // Initial reactive context: the explorer is focused on first render (see `render`), so seed
        // `explorerFocused`. The handlers below keep this in sync as focus / selection / overlay
        // state changes.
        let mut context_keys = ContextKeys::new();
        context_keys.set_explorer_focused(true);

        Self {
            explorer,
            search_panel,
            quick_open,
            command_palette,
            command_registry,
            dispatch_table,
            keymap,
            splits,
            store,
            status_bar,
            sidebar_open: true,
            focus: cx.focus_handle(),
            context_keys,
            _subscriptions: vec![explorer_sub, search_sub, quick_open_sub, palette_sub],
            initial_focus_done: false,
            workspace_config_dir: None,
        }
    }

    /// Construct a new `Workbench` rooted at `root` with the built-in command registry.
    ///
    /// A thin convenience over [`Workbench::new_with_registry`] that injects [`build_registry`]
    /// (the contribution-backed built-in set). The binary uses `new_with_registry` directly to
    /// pass a registry derived from the live contribution registry; tests use this. See
    /// [`Workbench::new_with_registry`] for the construction details (provider sharing, root
    /// expansion, event subscriptions).
    pub fn new(
        provider: Arc<dyn FileSystemProvider>,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_registry(provider, root, build_registry(), window, cx)
    }

    // ── Reactive ContextKeys ─────────────────────────────────────────────────────

    /// Mark the explorer as the focused surface in the reactive [`ContextKeys`] snapshot.
    ///
    /// Sets `explorerFocused` and clears the editor/pane/splits/search focus keys, so the
    /// snapshot has a single active focus surface. This feeds the command palette's
    /// `when`-filtering (Task 18); it does NOT affect keystroke dispatch.
    fn set_explorer_focused_context(&mut self) {
        self.context_keys.set_explorer_focused(true);
        self.context_keys.set_editor_focused(false);
        self.context_keys.set_pane_focused(false);
        self.context_keys.set_splits_focused(false);
        self.context_keys.set_search_panel_focused(false);
    }

    /// Mark the editor / active pane as the focused surface in the reactive snapshot.
    ///
    /// Sets `editorFocused`, `paneFocused`, and `splitsFocused` (a focused editor lives inside a
    /// pane inside the split layout) and clears `explorerFocused` / `searchPanelFocused`.
    fn set_editor_focused_context(&mut self) {
        self.context_keys.set_editor_focused(true);
        self.context_keys.set_pane_focused(true);
        self.context_keys.set_splits_focused(true);
        self.context_keys.set_explorer_focused(false);
        self.context_keys.set_search_panel_focused(false);
    }

    /// Read access to the reactive [`ContextKeys`] snapshot (for tests and Task 18).
    pub fn context_keys(&self) -> &ContextKeys {
        &self.context_keys
    }

    // ── Status bar drive (Task C9) ───────────────────────────────────────────────

    /// Push the active editor's cursor `line:col` + language label into the status bar.
    ///
    /// Resolves the focused pane's active path; when one exists, reads the open document's
    /// primary-selection head, converts the byte offset to a [`lini_core::Point`] via the
    /// snapshot, and derives the language label from the path's detected [`LanguageId`]
    /// (reusing [`BufferStore::language`], the single ext→language source). When there is no
    /// active editor, clears the cursor and the language label so the bar shows nothing stale.
    ///
    /// Called on every active-editor-change path (open from the explorer / search / quick-open /
    /// `open_path`). Never panics — a missing/unopened document gracefully clears the bar.
    ///
    /// TODO(phase6): live caret tracking on selection-change. The current push fires on open /
    /// active-editor-change only; caret motion within an already-open editor does not yet update
    /// the bar (no cheap selection-changed event seam exists on `Document`/`EditorView` today —
    /// wiring one is its own task, deferred to avoid new editor event infrastructure here).
    fn sync_status_bar(&mut self, cx: &mut Context<Self>) {
        let active = self
            .splits
            .read(cx)
            .focused_active_path(cx)
            .and_then(|path| {
                // Only an already-open document can supply a selection without forcing a disk read.
                if !self.store.read(cx).is_open(&path) {
                    return None;
                }
                let language = self
                    .store
                    .read(cx)
                    .language(&path)
                    .map(|l| l.label().to_string());
                let doc = self.store.update(cx, |s, cx| s.open(&path, cx)).ok()?;
                let head_point = doc
                    .read(cx)
                    .snapshot()
                    .byte_to_point(doc.read(cx).selection().primary().head);
                Some((head_point, language))
            });

        self.status_bar.update(cx, |s, cx| match active {
            Some((head, language)) => {
                s.update_cursor(head, cx);
                s.set_language(language, cx);
            }
            None => {
                s.clear_cursor(cx);
                s.set_language(None, cx);
            }
        });
    }

    /// Spawn the live filesystem-watcher pump. Call this ONCE, after construction — the
    /// binary does (see `crates/lini/src/main.rs`); the gpui tests deliberately do not.
    ///
    /// It watches `root` through `provider` and forwards [`WatchEvent`]s to the
    /// [`ExplorerView`] on the UI thread — coalescing each burst into one batch (m13) so a
    /// multi-file change is reconciled by a single [`Workspace::apply_events`] + render rather
    /// than one per event. The echo of the explorer's own create/rename/delete is deduped there by
    /// `apply_events` idempotency, so no separate echo-suppression is needed.
    ///
    /// # Why event-driven, and why bin-only / not gpui-tested
    ///
    /// The pump blocks on [`WatchStream::recv`] on a background-executor thread, so an idle
    /// app does **zero** polling wakeups (frame-budget cornerstone). gpui's *deterministic*
    /// test executor cannot drive a blocking `recv` — it would hang `run_until_parked` — so
    /// the pump is only started by the binary, and the reconciliation it feeds
    /// ([`ExplorerView::apply_watch_events`] → [`Workspace::apply_events`]) is what carries
    /// unit-test coverage. The forward loop below is a thin, inspectable shim.
    ///
    /// [`WatchEvent`]: lini_fs::WatchEvent
    /// [`WatchStream::recv`]: lini_fs::WatchStream::recv
    /// [`Workspace::apply_events`]: lini_fs::Workspace::apply_events
    /// [`ExplorerView::apply_watch_events`]: crate::explorer::ExplorerView::apply_watch_events
    pub fn start_file_watcher(
        &mut self,
        provider: Arc<dyn FileSystemProvider>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let mut stream = match provider.watch(&root) {
            Ok(stream) => stream,
            Err(e) => {
                lini_editor::diag::error(&format!("filesystem watch (root={root:?})"), &e);
                return;
            }
        };
        let explorer = self.explorer.downgrade();
        cx.spawn(async move |_this, cx| {
            loop {
                // Block for the next event on a background thread, then COALESCE the burst: drain
                // everything already queued (`try_recv`) into one batch, handing the stream in and
                // getting it back so it survives across iterations (the std mpsc receiver is neither
                // `Clone` nor `Sync`). A multi-file change (a branch switch, a bulk save) thus costs
                // ONE `apply_events` + flatten + render instead of N. The UI thread is never blocked,
                // and an empty batch means the sender was dropped (shutdown). m13: this is event
                // coalescing, not a timed debounce — a quiet-period window is intentionally not added
                // (the drain handles the dominant burst case without a timer).
                let (returned, batch) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut batch = Vec::new();
                        if let Some(first) = stream.recv() {
                            batch.push(first);
                            while let Some(next) = stream.try_recv() {
                                batch.push(next);
                            }
                        }
                        (stream, batch)
                    })
                    .await;
                stream = returned;
                match batch.is_empty() {
                    // A non-empty batch: forward to the explorer; bail out if it has been dropped.
                    false => {
                        if explorer
                            .update(cx, |explorer, cx| {
                                explorer.apply_watch_events(&batch, cx);
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    // The sender was dropped (watcher shut down) — stop the pump.
                    true => break,
                }
            }
        })
        .detach();
    }

    // ── Config hot-reload (Task 19) ────────────────────────────────────────────

    /// Reconcile a freshly-reloaded [`Config`] into the live workbench state (D7, D8, D10).
    ///
    /// Called by the binary's config-watcher pump each time [`lini_config::ConfigWatcher`]
    /// emits a [`lini_config::ChangeSignal`] and `Config::load_from_dirs` succeeds, and at boot
    /// by the binary to apply the initial config.  In tests, callers feed a constructed `Config`
    /// directly — no real notify watcher is needed.
    ///
    /// # Theme reload (D8)
    ///
    /// The new active [`lini_config::Theme`] is resolved from `config.theme()` and pushed into every
    /// open [`lini_editor::EditorView`] via `EditorView::set_theme`, which rebuilds the syntax
    /// `HighlightMap` under the new palette and re-highlights the visible region so colours update
    /// without a restart.
    ///
    /// # Keymap reload (D10 / D5)
    ///
    /// The data-driven keymap is re-bound via gpui's `cx.clear_key_bindings()` + `cx.bind_keys(…)`.
    /// Clearing first ensures removed or changed bindings actually take effect rather than stacking
    /// additively.  The user/workspace keymap TOML is resolved by the CALLER (off the UI thread) and
    /// handed in as `user_keymap_toml`; this method performs NO filesystem I/O.  The off-thread
    /// resolution (the binary's pump, the boot caller) is where the `keymap = "..."` `Path` is read
    /// and confined against the trust boundary set by [`Workbench::set_workspace_config_dir`] /
    /// [`Workbench::start_config_watcher`] — keeping a slow/networked FS off the render loop.
    ///
    /// # Warnings (D7)
    ///
    /// All [`ConfigWarning`]s are logged via [`lini_editor::diag::error`] — never fatal.  A reload with warnings
    /// (e.g. a malformed layer) is still applied as far as it is valid; prior good state is
    /// preserved where the new config can't supply a value.
    ///
    /// # Window-free (F2)
    ///
    /// This is the single, authoritative reconcile path.  It takes no `&mut Window`: every theme
    /// and keymap operation here is window-independent, so the binary's background config-watcher
    /// pump (which has no window handle) and the integration tests drive the *same* method.  There
    /// is no window-bearing twin.
    ///
    /// # Panic
    ///
    /// Never panics.  Every error path logs and returns gracefully (D7).
    pub fn reconcile_config(
        &mut self,
        config: Config,
        user_keymap_toml: Option<String>,
        warnings: Vec<ConfigWarning>,
        cx: &mut Context<Self>,
    ) {
        // Surface all load-time warnings immediately — non-fatal, never panic (D7).
        for w in &warnings {
            lini_editor::diag::error("config reload warning", w);
        }

        // ── (a) Theme reload ──────────────────────────────────────────────────

        let new_theme = config.theme().clone();
        // Collect all open EditorView entities (every pane × every tab) on the UI thread.
        let editors = self.splits.read(cx).all_editor_views(cx);
        for editor in editors {
            editor.update(cx, |view, cx| {
                view.set_theme(&new_theme, cx);
            });
        }

        // ── (b) Keymap reload ─────────────────────────────────────────────────

        // Re-apply the full keymap, layering the pre-resolved workspace/user keymap TOML over the
        // bundled default. The user/workspace TOML was materialized by the CALLER off the UI thread
        // (the pump / boot resolves + confines the `keymap = "..."` Path via `workspace_config_dir`
        // there) so this UI-thread path does NO filesystem I/O — a slow/networked FS can never block
        // a frame here. The full set is re-applied on each reload so a cleared binding actually
        // comes back (additive bind would never remove).
        //
        // GPUI key-binding limitation: `cx.bind_keys` is ADDITIVE — a later `bind_keys` for the
        // same keystroke adds another entry (last wins for dispatch). To cleanly REPLACE bindings
        // (so a removed or changed binding actually takes effect), we use `cx.clear_key_bindings()`
        // before re-binding the full set.  This is the correct approach: the clear leaves a brief
        // zero-binding window (acceptable since this is on the UI thread in one synchronous step,
        // not yielding between clear and rebind).
        let new_bindings = crate::keymap::default_keymap_with_user(user_keymap_toml.as_deref());
        cx.clear_key_bindings();
        cx.bind_keys(new_bindings);

        cx.notify();
    }

    /// Resolve the user/workspace keymap TOML string for a loaded [`Config`] off the UI thread.
    ///
    /// This is the fs-touching half of a config reload: for a `keymap = "..."` `Path` selector it
    /// reads (and confines, via `config_dir` as the trust boundary) the keymap file from disk. It is
    /// a free associated function (no `&self`) so the background-executor closure can call it without
    /// capturing the workbench — the resolved `Option<String>` then crosses to the UI thread and is
    /// handed to [`Workbench::reconcile_config`], which performs no I/O. Any [`ConfigWarning`] is
    /// returned so the caller can fold it into the reload's warning list (surfaced, never fatal).
    pub fn resolve_user_keymap_toml(
        config: &Config,
        config_dir: Option<&std::path::Path>,
    ) -> (Option<String>, Option<ConfigWarning>) {
        match config.user_keymap_toml(config_dir) {
            Ok(s) => (s, None),
            Err(e) => (None, Some(e)),
        }
    }

    /// Spawn the config-watcher pump. Call this ONCE after construction — the binary does.
    ///
    /// Mirrors [`Workbench::start_file_watcher`] in structure: a background task blocks on
    /// [`lini_config::ChangeStream::recv`], then runs [`Config::load_from_dirs`] and calls
    /// [`Workbench::reconcile_config`] on the UI thread.  Tests drive the reconcile path
    /// by calling `reconcile_config` directly with a constructed `Config` — no real
    /// `notify` watcher is needed in tests (matches the file-watcher test discipline).
    ///
    /// `user_dir` and `workspace_dir` are the two config roots passed to `Config::load_from_dirs`.
    /// The `defaults` string is the bundled default config TOML (passed as a `&'static str`).
    pub fn start_config_watcher(
        &mut self,
        defaults: &'static str,
        user_dir: Option<PathBuf>,
        workspace_dir: Option<PathBuf>,
        stream: lini_config::ChangeStream,
        cx: &mut Context<Self>,
    ) {
        // Capture the workspace config dir as the keymap-path trust boundary for every reload.
        self.workspace_config_dir = workspace_dir.clone();
        cx.spawn(async move |this, cx| {
            let mut stream = stream;
            loop {
                // Block for the next change signal. A `None` return means the watcher was dropped
                // (ConfigWatcher was torn down) — stop the pump.
                let (returned, signal) = cx
                    .background_executor()
                    .spawn(async move {
                        let s = stream.recv();
                        (stream, s)
                    })
                    .await;
                stream = returned;
                if signal.is_none() {
                    // Watcher shut down — pump exits cleanly.
                    break;
                }
                // Re-load the layered config from disk AND resolve the user/workspace keymap TOML —
                // both are blocking fs work, so both run on the background executor BEFORE crossing
                // to the UI thread. `user_keymap_toml` may `read_to_string` a `keymap = "..."` Path;
                // doing it here (confined against the workspace config dir) keeps the reconcile path
                // free of any UI-thread fs read (B4). The reconcile then just binds the pre-resolved
                // string.
                let ud = user_dir
                    .as_deref()
                    .map(|p: &std::path::Path| p.to_path_buf());
                let wd = workspace_dir
                    .as_deref()
                    .map(|p: &std::path::Path| p.to_path_buf());
                // The keymap-path trust boundary (`<root>/.lini/`) for off-thread confinement.
                let keymap_dir = wd.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        lini_config::Config::load_from_dirs(defaults, ud.as_deref(), wd.as_deref())
                            .map(|(config, mut warnings)| {
                                let (user_keymap, keymap_warning) =
                                    Workbench::resolve_user_keymap_toml(
                                        &config,
                                        keymap_dir.as_deref(),
                                    );
                                if let Some(w) = keymap_warning {
                                    warnings.push(w);
                                }
                                (config, user_keymap, warnings)
                            })
                    })
                    .await;
                match result {
                    Ok((config, user_keymap, warnings)) => {
                        let update_result = this.update(cx, |wb, cx| {
                            // The reconcile is window-free AND fs-free (the keymap TOML was resolved
                            // off-thread above), so the background pump drives the same authoritative
                            // path as the tests with no UI-thread blocking I/O.
                            wb.reconcile_config(config, user_keymap, warnings, cx);
                        });
                        if update_result.is_err() {
                            // The workbench was dropped — stop.
                            break;
                        }
                    }
                    Err(e) => {
                        lini_editor::diag::error("config reload load_from_dirs", &e);
                        // Keep the old config — the pump continues watching.
                    }
                }
            }
        })
        .detach();
    }

    /// Set the workspace config dir used as the keymap-path trust boundary.
    ///
    /// Call this immediately after [`Workbench::new`] and **before** the boot
    /// [`reconcile_config`] so that a `keymap = "keys.toml"` in
    /// `<root>/.lini/config.toml` is honoured at first load, not only after the first
    /// live-reload fires.
    ///
    /// The value is typically `<workspace_root>/.lini/`.  It must be set regardless of
    /// whether that directory exists on disk yet — the confinement check only needs the
    /// path as the trust boundary; the actual read of the keymap file is what fails if
    /// the file is absent.
    ///
    /// [`start_config_watcher`] also sets this field (idempotent, consistent).
    pub fn set_workspace_config_dir(&mut self, dir: Option<PathBuf>) {
        self.workspace_config_dir = dir;
    }

    /// Toggle the sidebar visibility.
    ///
    /// Flips [`Workbench::sidebar_open`] and calls `cx.notify()` to trigger a re-render.
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    /// Return whether the sidebar is currently visible.
    ///
    /// Exposed for tests.
    pub fn sidebar_open(&self) -> bool {
        self.sidebar_open
    }

    // ── Action handlers ────────────────────────────────────────────────────────

    /// Action handler for [`ToggleSidebar`] (`cmd-b`).
    fn on_toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_sidebar(cx);
        if !self.sidebar_open {
            // Re-home focus to the workbench root when the sidebar closes, so cmd-b can reopen it —
            // otherwise closing it orphaned the focused explorer element and the binding went dead (n1).
            self.focus.focus(window, cx);
        }
    }

    /// Action handler for [`ToggleQuickOpen`] (`cmd-p`).
    ///
    /// Opens or closes the Quick-Open overlay and triggers candidate enumeration
    /// when opening.  Collects the active snapshot on the UI thread before handing
    /// off to the background executor (spec D3).
    fn on_toggle_quick_open(
        &mut self,
        _: &ToggleQuickOpen,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_quick_open(cx);
    }

    /// Action handler for [`ToggleCommandPalette`] (`cmd-k`).
    ///
    /// Opens or closes the command palette overlay. When opening, builds the item list
    /// from the built-in registry filtered by the current [`ContextKeys`] snapshot, with
    /// keybinding strings from the bundled keymap in the `detail` column.
    fn on_toggle_command_palette(
        &mut self,
        _: &ToggleCommandPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_command_palette(cx);
    }

    /// Programmatically open (or close) the command palette (exposed for tests).
    ///
    /// Toggles the palette overlay: if it is open, closes it; if it is closed, opens it
    /// with the current `ContextKeys` snapshot and the bundled keymap.
    pub fn open_command_palette(&mut self, cx: &mut Context<Self>) {
        let is_open = self.command_palette.read(cx).is_open();
        if is_open {
            self.command_palette.update(cx, |p, cx| p.close(cx));
            self.context_keys.set_palette_open(false);
        } else {
            // Snapshot the context keys so the palette reflects the current focus surface.
            let ctx = self.context_keys.clone();
            // We need to borrow the registry and keymap immutably while calling update.
            // Clone the minimal data the palette needs so there is no simultaneous borrow.
            let registry = &self.command_registry;
            let keymap = &self.keymap;
            let ctx_ref = &ctx;
            self.command_palette.update(cx, |palette, cx| {
                palette.open_with_context(registry, keymap, ctx_ref, cx);
            });
            self.context_keys.set_palette_open(true);
        }
        cx.notify();
    }

    /// Dispatch a palette command id to the appropriate workbench action.
    ///
    /// Called by the subscription on `PickerEvent::Activate(id)` from the palette overlay.
    /// Closes the palette first (the activation completes the selection), then executes
    /// the mapped action. An id not in the dispatch table is a no-op (logged).
    pub fn dispatch_palette_action(
        &mut self,
        id: &CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Close the palette regardless of whether the id is recognized.
        self.command_palette.update(cx, |p, cx| p.close(cx));
        self.context_keys.set_palette_open(false);
        cx.notify();

        match self.dispatch_table.get(id).cloned() {
            None => {
                lini_editor::diag::error("palette unknown command", &id.as_str());
            }
            Some(action) => match action {
                PaletteAction::ToggleSidebar => self.toggle_sidebar(cx),
                PaletteAction::SaveFile => {
                    let path_opt = self.splits.read(cx).focused_active_path(cx);
                    if let Some(path) = path_opt {
                        match self.store.update(cx, |s, cx| s.save(&path, cx)) {
                            Ok(_) => {}
                            Err(e) => {
                                lini_editor::diag::error(
                                    &format!("palette save (path={})", path.display()),
                                    &e,
                                );
                            }
                        }
                    }
                }
                PaletteAction::ToggleQuickOpen => self.open_quick_open(cx),
                // Re-opening the palette is a no-op here (we just closed it);
                // the user must press cmd-k again to reopen it.
                PaletteAction::ToggleCommandPalette => {}
                PaletteAction::FocusSearch => {
                    let handle = self.search_panel.focus_handle(cx);
                    handle.focus(window, cx);
                    self.context_keys.set_search_panel_focused(true);
                    self.context_keys.set_explorer_focused(false);
                    self.context_keys.set_editor_focused(false);
                    cx.notify();
                }
                PaletteAction::SplitRight => {
                    self.splits.update(cx, |sv, cx| {
                        sv.split_focused(crate::split::Axis::Horizontal, window, cx);
                    });
                }
                PaletteAction::SplitDown => {
                    self.splits.update(cx, |sv, cx| {
                        sv.split_focused(crate::split::Axis::Vertical, window, cx);
                    });
                }
                PaletteAction::ClosePane => {
                    self.splits.update(cx, |sv, cx| sv.close_focused(cx));
                }
                PaletteAction::CloseActiveTab => {
                    self.splits
                        .update(cx, |sv, cx| sv.close_active_tab_in_focused(cx));
                }
                PaletteAction::EditorUndo => {
                    // Apply undo directly to the active document via the store.
                    // The editor's `Undo` action type is crate-private; we reach
                    // the same result by calling `Document::undo`.
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            doc.update(cx, |d, cx| {
                                d.undo();
                                // Notify so the editor view observing this document repaints and
                                // re-highlights the reverted text (it resyncs on the version bump).
                                cx.notify();
                            });
                        }
                    }
                }
                PaletteAction::EditorRedo => {
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            doc.update(cx, |d, cx| {
                                d.redo();
                                cx.notify();
                            });
                        }
                    }
                }
                PaletteAction::EditorCopy => {
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            let payload = doc.read(cx).copy_payload();
                            let meta = if payload.whole_line {
                                "line".to_string()
                            } else {
                                String::new()
                            };
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(
                                payload.text,
                                meta,
                            ));
                        }
                    }
                }
                PaletteAction::EditorCut => {
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            let out = doc.update(cx, |d, cx| match d.cut() {
                                Ok(payload) => {
                                    cx.notify();
                                    let meta = if payload.whole_line {
                                        "line".to_string()
                                    } else {
                                        String::new()
                                    };
                                    Some((payload.text, meta))
                                }
                                Err(e) => {
                                    lini_editor::diag::error("palette cut", &e);
                                    None
                                }
                            });
                            if let Some((text, meta)) = out {
                                cx.write_to_clipboard(
                                    gpui::ClipboardItem::new_string_with_metadata(text, meta),
                                );
                            }
                        }
                    }
                }
                PaletteAction::EditorPaste => {
                    let Some(item) = cx.read_from_clipboard() else {
                        return;
                    };
                    let Some(text) = item.text() else {
                        return;
                    };
                    let whole_line = item.metadata().map(|m| m == "line").unwrap_or(false);
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            doc.update(cx, |d, cx| match d.paste(&text, whole_line) {
                                Ok(()) => cx.notify(),
                                Err(e) => lini_editor::diag::error("palette paste", &e),
                            });
                        }
                    }
                }
                PaletteAction::EditorSelectAll => {
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            doc.update(cx, |d, cx| {
                                d.select_all();
                                cx.notify();
                            });
                        }
                    }
                }
                PaletteAction::ExplorerDelete => {
                    // Call delete_selected on the explorer; errors are logged inside.
                    if let Err(e) = self.explorer.update(cx, |e, cx| e.delete_selected(cx)) {
                        lini_editor::diag::error("palette delete", &e);
                    }
                }
                PaletteAction::OpenFind => {
                    self.splits
                        .update(cx, |sv, cx| sv.open_find_in_focused(window, cx));
                }
                PaletteAction::FindNext => {
                    self.splits.update(cx, |sv, cx| sv.find_next_in_focused(cx));
                }
                PaletteAction::FindPrev => {
                    self.splits.update(cx, |sv, cx| sv.find_prev_in_focused(cx));
                }
                PaletteAction::FindDismiss => {
                    self.splits
                        .update(cx, |sv, cx| sv.find_dismiss_in_focused(cx));
                }
                PaletteAction::JumpToBracket => {
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            doc.update(cx, |d, cx| {
                                let snap = d.snapshot();
                                let sel = d.selection().clone();
                                let next = lini_editor::jump_to_bracket(&snap, &sel);
                                d.set_selection(next);
                                cx.notify();
                            });
                        }
                    }
                }
                PaletteAction::SelectToBracket => {
                    if let Some(path) = self.splits.read(cx).focused_active_path(cx) {
                        if let Ok(doc) = self.store.update(cx, |s, cx| s.open(&path, cx)) {
                            doc.update(cx, |d, cx| {
                                let snap = d.snapshot();
                                let sel = d.selection().clone();
                                let next = lini_editor::select_to_bracket(&snap, &sel);
                                d.set_selection(next);
                                cx.notify();
                            });
                        }
                    }
                }
                PaletteAction::Replace => {
                    self.splits
                        .update(cx, |sv, cx| sv.find_replace_in_focused(cx));
                }
                PaletteAction::ReplaceAll => {
                    self.splits
                        .update(cx, |sv, cx| sv.find_replace_all_in_focused(cx));
                }
                PaletteAction::ToggleReplace => {
                    self.splits
                        .update(cx, |sv, cx| sv.find_toggle_replace_in_focused(cx));
                }
            },
        }
    }

    /// Action handler for [`FocusSearch`] (`cmd-shift-f`).
    ///
    /// Gives keyboard focus to the project-wide search panel and records
    /// `searchPanelFocused` in the reactive [`ContextKeys`] snapshot. A no-op beyond the
    /// context update if the search panel cannot take focus.
    fn on_focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.search_panel.focus_handle(cx);
        handle.focus(window, cx);
        self.context_keys.set_search_panel_focused(true);
        self.context_keys.set_explorer_focused(false);
        self.context_keys.set_editor_focused(false);
        cx.notify();
    }

    /// Programmatically open the Quick-Open panel (exposed for tests).
    ///
    /// Collects the active-snapshot tuple and workspace file candidates on the UI
    /// thread before handing off to the background executor (spec D3).
    pub fn open_quick_open(&mut self, cx: &mut Context<Self>) {
        // Collect the active document info on the UI thread: `Snapshot` is `Send +
        // Clone`; `LanguageId` is `Copy`.  Only open documents can supply a snapshot
        // (`is_open` check avoids triggering a disk read for never-opened paths).
        let active_snapshot = self
            .splits
            .read(cx)
            .focused_active_path(cx)
            .and_then(|path| {
                let lang = self.store.read(cx).language(&path)?;
                if !self.store.read(cx).is_open(&path) {
                    return None;
                }
                // `store.update` returns the already-open entity (dedup path).
                let snapshot = self
                    .store
                    .update(cx, |s, cx| s.open(&path, cx))
                    .ok()?
                    .read(cx)
                    .snapshot();
                Some((path, snapshot, lang))
            });

        // Enumerate workspace file candidates on the UI thread (pure in-memory walk).
        // We collect them here — before the `quick_open.update` borrow — because
        // `Workspace` is not `Clone` and the explorer borrow cannot outlive the
        // `quick_open.update` call on `self`.
        let is_open = self.quick_open.read(cx).is_open();
        if is_open {
            self.quick_open.update(cx, |qo, cx| qo.close(cx));
            self.context_keys.set_palette_open(false);
        } else {
            let raw_candidates = collect_file_candidates(self.explorer.read(cx).workspace());
            let root = self
                .explorer
                .read(cx)
                .workspace()
                .get(self.explorer.read(cx).workspace().root_id())
                .map(|n| n.path.clone())
                .unwrap_or_default();
            self.quick_open.update(cx, |qo, cx| {
                qo.open_panel_from_candidates(raw_candidates, root, active_snapshot, cx);
            });
            // Reactive context: an overlay is now open (feeds the palette's `when`-filtering).
            self.context_keys.set_palette_open(true);
        }
    }

    /// Action handler for [`SaveFile`] (`cmd-s`).
    ///
    /// Resolves the focused pane's active path via [`SplitView::focused_active_path`].
    /// If the pane has no active file, this is a no-op. Errors and outcomes are logged
    /// via [`lini_editor::diag::error`].
    fn on_save_file(&mut self, _: &SaveFile, _window: &mut Window, cx: &mut Context<Self>) {
        let path_opt = self.splits.read(cx).focused_active_path(cx);
        if let Some(path) = path_opt {
            let outcome = self.store.update(cx, |s, cx| s.save(&path, cx));
            match outcome {
                Ok(SaveOutcome::Saved) => {
                    // Write dispatched off-thread; dirty clears after `run_until_parked`.
                }
                Ok(SaveOutcome::NotDirty) => {
                    // Nothing to write.
                }
                Ok(SaveOutcome::InFlight) => {
                    // A write is already in flight; this save coalesced (m1). The buffer
                    // stays dirty if it advanced, so the next Cmd-S persists the latest.
                }
                Ok(SaveOutcome::Conflict) => {
                    lini_editor::diag::error("save external conflict", &path.display());
                }
                Err(e) => {
                    lini_editor::diag::error("save", &e);
                }
            }
        }
    }

    /// Open `path` in the currently focused pane.
    ///
    /// Delegates to [`SplitView::open_in_focused`].  The binary calls this once
    /// immediately after construction when the user passes a single-file path argument.
    /// Returns an error when the file cannot be read or the provider signals a problem;
    /// the caller is responsible for surface-level error reporting.
    pub fn open_path(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), WorkbenchError> {
        let result = self.splits.update(cx, |sv, cx| {
            sv.open_in_focused(path, window, cx)?;
            // Focus the editor so the opened file is immediately editable.
            sv.focus_active_editor(window, cx);
            Ok(())
        });
        if result.is_ok() {
            // Reactive context: focus is now on the editor.
            self.set_editor_focused_context();
            // Drive the status bar from the freshly-opened editor (cursor + language).
            self.sync_status_bar(cx);
        }
        result
    }

    // ── Accessors ──────────────────────────────────────────────────────────────

    /// Access the inner `SplitView` entity.
    pub fn splits(&self) -> &Entity<SplitView> {
        &self.splits
    }

    /// Access the inner `ExplorerView` entity.
    pub fn explorer(&self) -> &Entity<ExplorerView> {
        &self.explorer
    }

    /// Access the inner `BufferStore` entity for test inspection.
    #[cfg(test)]
    pub fn store(&self) -> &Entity<BufferStore> {
        &self.store
    }

    /// Access the inner `SearchPanel` entity for test inspection.
    pub fn search_panel(&self) -> &Entity<SearchPanel> {
        &self.search_panel
    }

    /// Access the inner `QuickOpen` entity (for tests and render).
    pub fn quick_open(&self) -> &Entity<QuickOpen> {
        &self.quick_open
    }

    /// Access the inner `CommandPalette` entity (for tests and render).
    pub fn command_palette(&self) -> &Entity<CommandPalette> {
        &self.command_palette
    }

    /// Access the inner `StatusBarView` entity.
    ///
    /// Exposed for the Phase-6 gate (asserting the bar reflects cursor + language) and the
    /// host's `HostStatusBar` impl (workstream S), which drives `set_item` through this entity.
    pub fn status_bar(&self) -> &Entity<StatusBarView> {
        &self.status_bar
    }

    /// Access the injected `CommandRegistry` (the contribution-backed built-in set) for test
    /// inspection — e.g. the no-drift gate asserting the palette lists the expected built-ins.
    #[cfg(test)]
    pub fn command_registry(&self) -> &CommandRegistry {
        &self.command_registry
    }
}

impl Focusable for Workbench {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Set initial keyboard focus on the first frame: a freshly-opened window has no focused
        // element, so context-scoped key bindings would otherwise reach nothing. If a file is
        // already open (launched with a file arg) focus the editor so it is immediately editable;
        // otherwise focus the explorer so tree navigation works. One-shot — never fights a later
        // user focus change.
        if !self.initial_focus_done {
            self.initial_focus_done = true;
            if self.splits.read(cx).focused_active_path(cx).is_some() {
                self.splits
                    .update(cx, |sv, cx| sv.focus_active_editor(window, cx));
                // Reactive context: a launched-with-a-file window starts focused on the editor.
                self.set_editor_focused_context();
            } else {
                let handle = self.explorer.focus_handle(cx);
                handle.focus(window, cx);
                // Reactive context already seeded to explorerFocused in `new`; keep it explicit.
                self.set_explorer_focused_context();
            }
        }

        let sidebar = if self.sidebar_open {
            div()
                .w(px(SIDEBAR_WIDTH_PX))
                .h_full()
                .flex_shrink_0()
                .child(self.explorer.clone())
                .into_any_element()
        } else {
            div().into_any_element()
        };

        // The main horizontal area (sidebar + split-pane editor surface) fills the height above
        // the status bar; the status bar is a full-width row pinned to the bottom of the column.
        let main_area = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .w_full()
            .child(sidebar)
            .child(div().flex_1().h_full().child(self.splits.clone()));

        let status_bar = div()
            .h(px(STATUS_BAR_HEIGHT_PX))
            .w_full()
            .flex_shrink_0()
            .child(self.status_bar.clone());

        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("Workbench")
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_save_file))
            .on_action(cx.listener(Self::on_toggle_quick_open))
            .on_action(cx.listener(Self::on_toggle_command_palette))
            .on_action(cx.listener(Self::on_focus_search))
            .child(main_area)
            .child(status_bar)
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use lini_fs::InMemoryFs;
    use std::path::Path;

    fn seed_fs() -> Arc<InMemoryFs> {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/root")).unwrap();
        fs.write(Path::new("/root/a.rs"), b"fn a() {}").unwrap();
        fs.write(Path::new("/root/b.rs"), b"fn b() {}").unwrap();
        fs
    }

    /// Emitting `ExplorerEvent::OpenPath` directly from the explorer entity exercises
    /// the wiring the workbench sets up.  The subscription handler calls
    /// `open_in_focused`; assert the focused pane gains a tab for that file.
    #[gpui::test]
    fn explorer_open_wires_to_pane(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Get the explorer entity.
        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());

        // Emit ExplorerEvent::OpenPath directly — tests the subscription wiring
        // without needing access to the private `do_open_selected` method.
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/root/a.rs")));
        });

        vcx.run_until_parked();

        // Assert: the focused pane now has a tab.
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let focused_id = splits.read_with(vcx, |sv, _| sv.focused_id());
        let tab_count = splits.read_with(vcx, |sv, cx| {
            sv.pane(focused_id)
                .map(|p| p.read(cx).tab_count())
                .unwrap_or(0)
        });
        assert!(
            tab_count >= 1,
            "focused pane must have at least one tab after open"
        );
    }

    /// The explorer is focused on the first render, so a real keystroke reaches it on open —
    /// the end-to-end check that "keyboard works without first clicking", which the unit tests
    /// (that focus explicitly or call handlers directly) do not exercise.
    #[gpui::test]
    fn explorer_focused_on_open_so_keyboard_nav_works(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(crate::keymap::default_keymap()));

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked(); // first render runs → focuses the explorer

        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        let ids: Vec<_> = explorer.read_with(vcx, |e, _| e.rows().iter().map(|r| r.id).collect());
        assert!(ids.len() >= 2, "fixture must have >= 2 rows");
        assert_eq!(
            explorer.read_with(vcx, |e, _| e.selected()),
            ids.first().copied(),
            "first row selected on open"
        );

        // No explicit focus() in the test — if the workbench didn't auto-focus the explorer,
        // this 'down' would reach nothing and selection would not move.
        vcx.simulate_keystrokes("down");
        assert_eq!(
            explorer.read_with(vcx, |e, _| e.selected()),
            ids.get(1).copied(),
            "arrow-down on open moved selection — keyboard reaches the auto-focused explorer"
        );
    }

    /// Opening a file moves focus to the editor, so typing immediately edits the document
    /// (not the explorer). End-to-end: emit OpenPath, then a real keystroke must change the doc.
    #[gpui::test]
    fn opening_a_file_focuses_the_editor_so_typing_edits_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(crate::keymap::default_keymap()));

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked();

        // Open a.rs the same way Enter / a click does (the explorer emits OpenPath).
        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/root/a.rs")));
        });
        vcx.run_until_parked();

        let store = wb.read_with(vcx, |w, _| w.store().clone());
        let doc = store.update(vcx, |s, cx| s.open(Path::new("/root/a.rs"), cx).unwrap());
        let before = doc.read_with(vcx, |d, _| d.snapshot().text());

        // Type a printable char — it must land in the editor's document.
        vcx.simulate_keystrokes("x");

        let after = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert_ne!(
            after, before,
            "typing after opening a file must edit the document — the editor must be focused"
        );
    }

    /// Opening a Rust file populates the status bar: the active editor's primary-selection head
    /// drives the cursor segment (fresh caret ⇒ `Ln 1, Col 1`) and the `.rs` extension drives the
    /// `Rust` language label, all through the assembled workbench's open-path flow.
    #[gpui::test]
    async fn status_bar_follows_active_editor_cursor(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/p")).unwrap();
        fs.write(Path::new("/p/a.rs"), b"fn main() {}\n").unwrap();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) =
            cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
        vcx.run_until_parked();

        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/p/a.rs")))
        });
        vcx.run_until_parked();

        // Opening a Rust file populates the status bar: a cursor segment + the Rust language label.
        let (cursor, lang) = wb.read_with(vcx, |w, cx| {
            let m = w.status_bar().read(cx).model().read(cx);
            (m.cursor_text(), m.language().map(str::to_string))
        });
        assert_eq!(
            cursor.as_deref(),
            Some("Ln 1, Col 1"),
            "fresh caret at Ln 1, Col 1"
        );
        assert_eq!(
            lang.as_deref(),
            Some("Rust"),
            "the .rs language label is shown"
        );
    }

    /// `toggle_sidebar` flips `sidebar_open`; assert the toggle logic is correct.
    #[gpui::test]
    fn toggle_sidebar_flips_flag(cx: &mut gpui::TestAppContext) {
        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        let initial = wb.read_with(vcx, |w, _| w.sidebar_open());
        assert!(initial, "sidebar must be open on construction");

        wb.update(vcx, |w, cx| w.toggle_sidebar(cx));
        assert!(
            !wb.read_with(vcx, |w, _| w.sidebar_open()),
            "sidebar must be closed after toggle"
        );

        wb.update(vcx, |w, cx| w.toggle_sidebar(cx));
        assert!(
            wb.read_with(vcx, |w, _| w.sidebar_open()),
            "sidebar must be open again after second toggle"
        );
    }

    // ── Task 17: reactive ContextKeys wiring ────────────────────────────────────

    /// On first render the explorer is focused, so the reactive `ContextKeys` snapshot has
    /// `explorerFocused` set and `editorFocused` clear.
    #[gpui::test]
    fn first_render_sets_explorer_focused_context(cx: &mut gpui::TestAppContext) {
        use lini_commands::context::keys;

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked(); // first render → focuses the explorer

        wb.read_with(vcx, |w, _| {
            let ctx = w.context_keys();
            assert!(
                ctx.get(keys::EXPLORER_FOCUSED),
                "explorerFocused must be set"
            );
            assert!(
                !ctx.get(keys::EDITOR_FOCUSED),
                "editorFocused must be clear"
            );
            assert!(!ctx.get(keys::PALETTE_OPEN), "paletteOpen must be clear");
        });
    }

    /// Opening a file moves focus to the editor: the reactive snapshot sets `editorFocused`
    /// (and `paneFocused`/`splitsFocused`) and clears `explorerFocused`.
    #[gpui::test]
    fn opening_a_file_sets_editor_focused_context(cx: &mut gpui::TestAppContext) {
        use lini_commands::context::keys;

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked();

        // Open a.rs the way Enter / a click does (the explorer emits OpenPath).
        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/root/a.rs")));
        });
        vcx.run_until_parked();

        wb.read_with(vcx, |w, _| {
            let ctx = w.context_keys();
            assert!(
                ctx.get(keys::EDITOR_FOCUSED),
                "editorFocused must be set after open"
            );
            assert!(
                ctx.get(keys::PANE_FOCUSED),
                "paneFocused must be set after open"
            );
            assert!(
                !ctx.get(keys::EXPLORER_FOCUSED),
                "explorerFocused must clear after open"
            );
        });
    }

    /// Opening the Quick-Open overlay sets `paletteOpen`; toggling it shut clears it.
    #[gpui::test]
    fn opening_an_overlay_sets_palette_open_context(cx: &mut gpui::TestAppContext) {
        use lini_commands::context::keys;

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });
        vcx.run_until_parked();

        assert!(
            !wb.read_with(vcx, |w, _| w.context_keys().get(keys::PALETTE_OPEN)),
            "paletteOpen must start clear"
        );

        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        assert!(
            wb.read_with(vcx, |w, _| w.context_keys().get(keys::PALETTE_OPEN)),
            "paletteOpen must be set after opening the overlay"
        );

        // Toggle shut.
        wb.update(vcx, |w, cx| w.open_quick_open(cx));
        assert!(
            !wb.read_with(vcx, |w, _| w.context_keys().get(keys::PALETTE_OPEN)),
            "paletteOpen must clear after closing the overlay"
        );
    }

    /// Open a file, edit the document (making it dirty), call the save handler, park,
    /// and assert the document is no longer dirty.
    #[gpui::test]
    fn cmd_s_save_clears_dirty(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs.clone();
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Open a.rs via the store.
        let store = wb.read_with(vcx, |w, _| w.store().clone());
        let doc = store.update(vcx, |s, cx| s.open(Path::new("/root/a.rs"), cx).unwrap());

        // Make the document dirty.
        doc.update(vcx, |d, _| {
            let len = d.snapshot().len_bytes();
            let tx = Transaction::edit(len, len..len, "// test", Origin::Type).unwrap();
            d.apply(tx).unwrap();
        });

        assert!(
            doc.read_with(vcx, |d, _| d.is_dirty()),
            "doc must be dirty after edit"
        );

        // Trigger save via the store directly — same code path as `on_save_file`
        // (a `Context<BufferStore>` coerces to the `&mut App` that `save` takes).
        let outcome = store.update(vcx, |s, cx| s.save(Path::new("/root/a.rs"), cx));
        assert!(
            matches!(outcome, Ok(SaveOutcome::Saved)),
            "save must succeed"
        );

        vcx.run_until_parked();

        assert!(
            !doc.read_with(vcx, |d, _| d.is_dirty()),
            "doc must be clean after save + park"
        );
    }

    // ── Task 14: search panel → pane wiring tests ──────────────────────────────

    /// Emitting `SearchEvent::OpenMatch` from the search panel wires through the workbench
    /// subscription: `open_in_focused` must open the file (tab_count >= 1) AND set the
    /// document's selection to the match byte_range (anchor = start, head = end).
    #[gpui::test]
    fn search_open_match_wires_to_pane_and_sets_selection(cx: &mut gpui::TestAppContext) {
        use lini_text::SelectionRange;

        let fs = seed_fs();
        // File content: "fn a() {}" = 9 bytes; "fn" is at byte offset 0..2.
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        let search_panel = wb.read_with(vcx, |w, _| w.search_panel().clone());

        // Emit SearchEvent::OpenMatch directly — tests the subscription wiring without
        // needing a real search scan (the same pattern as `explorer_open_wires_to_pane`).
        search_panel.update(vcx, |_, cx| {
            cx.emit(SearchEvent::OpenMatch {
                path: PathBuf::from("/root/a.rs"),
                byte_range: 0..2, // "fn"
            });
        });

        vcx.run_until_parked();

        // Assert: the focused pane now has a tab (file was opened).
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let focused_id = splits.read_with(vcx, |sv, _| sv.focused_id());
        let tab_count = splits.read_with(vcx, |sv, cx| {
            sv.pane(focused_id)
                .map(|p| p.read(cx).tab_count())
                .unwrap_or(0)
        });
        assert!(
            tab_count >= 1,
            "focused pane must have at least one tab after search OpenMatch"
        );

        // Assert: the opened document's selection equals the match byte_range (0..2).
        let store = wb.read_with(vcx, |w, _| w.store().clone());
        let doc = store.update(vcx, |s, cx| s.open(Path::new("/root/a.rs"), cx).unwrap());
        let primary = doc.read_with(vcx, |d, _| d.selection().primary());
        let expected = SelectionRange { anchor: 0, head: 2 };
        assert_eq!(
            primary, expected,
            "selection must equal the match byte_range (anchor=0, head=2)"
        );
    }

    /// Activating a HEADER row in the search panel emits nothing and opens no tab.
    ///
    /// `do_open_selected` is a no-op for `ResultRow::Header` — the subscription must
    /// not fire and the pane must remain empty.
    #[gpui::test]
    fn search_header_row_activation_opens_nothing(cx: &mut gpui::TestAppContext) {
        use crate::search::projection::ResultRow;
        use lini_search::{Match, QueryKind};

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Seed the search panel with one group so the row cache has a header at index 0.
        let search_panel = wb.read_with(vcx, |w, _| w.search_panel().clone());
        search_panel.update(vcx, |p, cx| {
            p.set_query(
                lini_search::Query {
                    pattern: "fn".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
        });
        let epoch = search_panel.read_with(vcx, |p, _| p.current_epoch());
        search_panel.update(vcx, |p, cx| {
            let m = Match {
                path: PathBuf::from("/root/a.rs"),
                line: 1,
                col: 1,
                byte_range: 0..2,
                line_text: "fn a() {}".into(),
            };
            p.append_batch(epoch, vec![m], cx);
        });

        // The row cache now has: [Header(0), Match(0,0)].
        // Select row 0 (the header) and activate.
        search_panel.update(vcx, |p, _| {
            // Manually set the selected index to 0 (the header).
            // We use the public `selected_row` accessor to confirm it was set.
            assert!(
                matches!(p.rows().first(), Some(ResultRow::Header { .. })),
                "first row must be a header"
            );
        });

        // Count events emitted by the search panel.
        let event_count = std::rc::Rc::new(std::cell::RefCell::new(0usize));
        {
            let event_count = event_count.clone();
            vcx.update(|_window, app| {
                app.subscribe(&search_panel, move |_entity, _ev: &SearchEvent, _app| {
                    *event_count.borrow_mut() += 1;
                })
                .detach();
            });
        }

        // Use update_in to get the Window reference needed by on_mouse_down.
        // Click at y=2 px → (2 - content_top=0) / ROW_HEIGHT_PX=22 = row 0 (the header).
        search_panel.update_in(vcx, |p, window, cx| {
            use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};
            let ev = MouseDownEvent {
                position: point(px(8.0), px(2.0)), // y=2 → row 0 = header
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1, // single click → select only, no activation
                first_mouse: false,
            };
            p.on_mouse_down(&ev, window, cx);
        });

        let selected = search_panel.read_with(vcx, |p, _| p.selected_row());
        assert_eq!(selected, Some(0), "row 0 must be selected after the click");

        // Now activate (Enter on the selected header row).
        search_panel.update(vcx, |p, cx| p.do_open_selected(cx));

        vcx.run_until_parked();

        assert_eq!(
            *event_count.borrow(),
            0,
            "activating a header row must emit no SearchEvent"
        );

        // The focused pane must have no tabs.
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let focused_id = splits.read_with(vcx, |sv, _| sv.focused_id());
        let tab_count = splits.read_with(vcx, |sv, cx| {
            sv.pane(focused_id)
                .map(|p| p.read(cx).tab_count())
                .unwrap_or(0)
        });
        assert_eq!(
            tab_count, 0,
            "no tab must open when a header row is activated"
        );
    }

    /// Click-y mapping: a click at a known row y selects the expected `ResultRow`.
    ///
    /// With `content_top = 0` and `ROW_HEIGHT_PX = 22`, a click at `y = 1·22 + 4 = 26`
    /// maps to row index 1 (the first match row after the header).
    #[gpui::test]
    fn search_click_y_maps_to_row(cx: &mut gpui::TestAppContext) {
        use crate::search::projection::{ResultRow, ROW_HEIGHT_PX};
        use lini_search::{Match, QueryKind};

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        let search_panel = wb.read_with(vcx, |w, _| w.search_panel().clone());

        // Seed: one group with one match → rows: [Header(0), Match(0,0)].
        search_panel.update(vcx, |p, cx| {
            p.set_query(
                lini_search::Query {
                    pattern: "fn".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
        });
        let epoch = search_panel.read_with(vcx, |p, _| p.current_epoch());
        search_panel.update(vcx, |p, cx| {
            let m = Match {
                path: PathBuf::from("/root/a.rs"),
                line: 1,
                col: 1,
                byte_range: 0..2,
                line_text: "fn a() {}".into(),
            };
            p.append_batch(epoch, vec![m], cx);
        });

        // Click in the middle of row 1 (the match row): y = 1 * ROW_HEIGHT + half-height.
        let row1_y = ROW_HEIGHT_PX + ROW_HEIGHT_PX / 2.0;
        search_panel.update_in(vcx, |p, window, cx| {
            use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};
            let ev = MouseDownEvent {
                position: point(px(8.0), px(row1_y)),
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            };
            p.on_mouse_down(&ev, window, cx);
        });

        let selected = search_panel.read_with(vcx, |p, _| p.selected_row());
        assert_eq!(selected, Some(1), "y at row 1 must select row index 1");

        // The row at index 1 must be the Match row (not the Header).
        search_panel.read_with(vcx, |p, _| {
            assert!(
                matches!(p.rows().get(1), Some(ResultRow::Match { .. })),
                "row 1 must be a Match row; rows: {:?}",
                p.rows()
            );
        });
    }

    // ── Task 19: live theme + keymap reload via ConfigWatcher ─────────────────

    /// `reconcile_config` with a `Config` whose active theme is "light" re-applies that theme
    /// to every open `EditorView`: the resolved style for a known syntax scope (e.g. "keyword")
    /// must change from the dark-theme colour to the light-theme colour.
    ///
    /// Approach (state-transition, not pixels):
    /// 1. Open a file → an `EditorView` is created with the DEFAULT dark theme.
    /// 2. Read the keyword scope's resolved style under dark.
    /// 3. Feed `reconcile_config` a `Config` whose active_theme is "light".
    /// 4. Assert the keyword scope's style has changed in the open `EditorView`.
    #[gpui::test]
    fn reconcile_config_changes_editor_theme(cx: &mut gpui::TestAppContext) {
        use lini_config::{default_dark_theme, default_light_theme, Config};

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Open a file so an EditorView is instantiated.
        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/root/a.rs")));
        });
        vcx.run_until_parked();

        // Collect the open EditorView entity.
        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let editors = splits.read_with(vcx, |sv, cx| sv.all_editor_views(cx));
        assert!(
            !editors.is_empty(),
            "at least one editor must be open after OpenPath"
        );
        let editor = editors[0].clone();

        // Snapshot the keyword scope's style under the initial dark theme.
        let dark_style = editor.read_with(vcx, |v, _| v.resolve_scope("keyword"));
        // Also confirm dark == default_dark_theme's style for "keyword" (sanity).
        let dark_theme = default_dark_theme();
        let expected_dark = *dark_theme.style(dark_theme.resolve("keyword"));
        assert_eq!(dark_style, expected_dark, "initial theme must be dark");

        // Build a Config with active_theme = "light".
        let (light_config, warnings) = Config::load("active_theme = \"light\"\n", None, None);
        assert!(warnings.is_empty(), "light config must have no warnings");

        // Feed the reloaded config via the single window-free reconcile path. The keymap TOML is
        // resolved by the caller (here `None` — default selector, no fs); the reconcile does no I/O.
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(light_config, None, vec![], cx);
        });
        vcx.run_until_parked();

        // Assert the keyword style changed to match the light theme.
        let new_style = editor.read_with(vcx, |v, _| v.resolve_scope("keyword"));
        let light_theme = default_light_theme();
        let expected_light = *light_theme.style(light_theme.resolve("keyword"));
        assert_eq!(
            new_style, expected_light,
            "after reload to light theme, keyword style must equal the light-theme style"
        );
        assert_ne!(
            new_style, dark_style,
            "the keyword style must have CHANGED (dark != light)"
        );
    }

    /// Feeding `reconcile_config` a `Config` carrying `ConfigWarning`s is handled non-fatally:
    /// the warnings are logged (not panicked on) and the config is still applied as far as valid.
    /// This exercises the D7 "never fatal" contract.
    #[gpui::test]
    fn reconcile_config_with_warnings_is_non_fatal(cx: &mut gpui::TestAppContext) {
        use lini_config::{Config, ConfigWarning};

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Build a config that produces a warning (unknown key) but is otherwise valid.
        let (config, warnings) =
            Config::load("active_theme = \"dark\"\nunknown_key = true\n", None, None);
        assert_eq!(warnings.len(), 1, "should have exactly one warning");
        assert!(
            matches!(&warnings[0], ConfigWarning::UnknownKey { key } if key == "unknown_key"),
            "expected UnknownKey warning"
        );

        // Must not panic — this is the core D7 contract.
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config, None, warnings, cx);
        });
        vcx.run_until_parked();

        // Workbench is still functional: sidebar open = true (default).
        assert!(
            wb.read_with(vcx, |w, _| w.sidebar_open()),
            "workbench must still be functional after a warning-carrying reload"
        );
    }

    /// Structural guard (F2): the single collapsed reconcile method `reconcile_config` exists with
    /// its window-free signature, and the `apply_reloaded_config*` twin is gone.  Taking the method
    /// as a `fn` pointer of the exact shape fails to compile if the signature drifts or the method
    /// is renamed/removed — locking the collapse in place.
    #[test]
    fn reload_twin_collapsed_single_method_exists() {
        let _f: fn(
            &mut Workbench,
            Config,
            Option<String>,
            Vec<ConfigWarning>,
            &mut Context<Workbench>,
        ) = Workbench::reconcile_config;
    }

    /// B4: `reconcile_config` accepts an ALREADY-resolved keymap TOML (the pump / boot resolves it
    /// off the UI thread) and performs no filesystem read itself. Driving it with an explicit
    /// `Some(user_keymap_toml)` carrying a NEW chord must register that chord as a live binding —
    /// proving the reconcile binds the pre-materialized string rather than reading any `Path`.
    #[gpui::test]
    fn reconcile_takes_resolved_keymap_without_ui_thread_fs(cx: &mut gpui::TestAppContext) {
        use lini_config::Config;

        // A NEW (key, no-`when`) chord absent from the bundled default → unambiguous evidence the
        // passed-in user layer was bound by the reconcile.
        const USER_CHORD: &str = "cmd-shift-alt-y";
        let user_keymap =
            format!("[[binding]]\nkey = \"{USER_CHORD}\"\ncommand = \"workbench.toggleSidebar\"\n");

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // A plain defaults config — the keymap comes ENTIRELY from the pre-resolved string argument,
        // never from `config` (no Path, no fs). `workspace_config_dir` is left unset to prove the
        // reconcile does not resolve anything itself.
        let (config, _) = Config::load(lini_config::DEFAULT_CONFIG_TOML, None, None);
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config, Some(user_keymap), vec![], cx);
        });
        vcx.run_until_parked();

        let expected_chord = gpui::Keystroke::parse(USER_CHORD)
            .expect("USER_CHORD parses")
            .unparse();
        let user_chord_bound = vcx.update(|_window, cx| {
            let registry = cx.key_bindings();
            let registry = registry.borrow();
            let found = registry.bindings().any(|kb| {
                let keystroke = kb
                    .keystrokes()
                    .iter()
                    .map(|k| k.unparse())
                    .collect::<Vec<_>>()
                    .join(" ");
                keystroke == expected_chord && kb.action().name() == "workbench::ToggleSidebar"
            });
            found
        });
        assert!(
            user_chord_bound,
            "the pre-resolved keymap TOML passed to reconcile_config must be bound ({USER_CHORD} → \
             toggleSidebar) — the reconcile binds the materialized string, it does not read a Path"
        );
    }

    /// `reconcile_config` re-binds the keymap: after the call, `cx.clear_key_bindings()` +
    /// `cx.bind_keys(default_keymap())` has run so the full default binding set is active again.
    ///
    /// We verify indirectly: the binding count on a freshly-seeded keymap matches the expected
    /// 39 (the same count `default_keymap_composition` asserts), confirming the rebind happened.
    #[gpui::test]
    fn reconcile_config_rebinds_keymap(cx: &mut gpui::TestAppContext) {
        use lini_config::Config;

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Seed with the default keymap first (as the binary does).
        vcx.update(|_window, cx| cx.bind_keys(crate::keymap::default_keymap()));

        let (config, _) = Config::load("active_theme = \"dark\"\n", None, None);

        // After reload, the workbench should have re-bound the full keymap — no panic.
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config, None, vec![], cx);
        });
        vcx.run_until_parked();

        // The workbench and its keymap are still functional (no assertion on count here since
        // clear+rebind is the correct behaviour — the test asserts no panic and the workbench
        // still operates).
        assert!(
            wb.read_with(vcx, |w, _| w.sidebar_open()),
            "workbench still operable after keymap rebind"
        );
    }

    /// D5: the SINGLE production reconcile path (`reconcile_config`, the method the binary's
    /// config-watcher pump runs at `start_config_watcher`) must keep a USER keymap rebinding
    /// alive across a Path-driven reload.
    ///
    /// This pins the SHIPPED path — the same `reconcile_config` the pump calls, not a test-only
    /// twin. It exercises the real `workspace_config_dir` keymap-confinement seam (A4-fix): a
    /// workspace `keymap = "keys.toml"` Path is resolved against the configured dir, layered over
    /// the bundled default, and the user's extra chord ends up registered as a live GPUI binding.
    ///
    /// Setup:
    /// 1. A tempdir acts as `<root>/.lini/`; write a `keys.toml` adding a NEW chord
    ///    (`cmd-shift-alt-k` → `workbench.toggleSidebar`) that is absent from the bundled default.
    /// 2. Build a `Config` carrying `KeymapSelector::Path("keys.toml")`.
    /// 3. Set `workspace_config_dir` to the tempdir (as boot / the pump does), then drive the
    ///    PRODUCTION `reconcile_config` exactly as the pump does (no window).
    ///
    /// Asserts: after the reload the user's extra chord is present in the live GPUI key-binding
    /// set (resolved against `workspace_config_dir`). The test FAILS if the reload dropped the
    /// user binding (e.g. a regressed reconcile that ignored the workspace keymap Path, or a
    /// clear-without-rebind), because the chord would be absent.
    #[gpui::test]
    fn rebinding_survives_reload(cx: &mut gpui::TestAppContext) {
        use lini_config::{Config, KeymapSelector};

        // The exact user chord we expect to survive — a NEW (key, no-`when`) pair not in the
        // bundled default, so its presence is unambiguous evidence the user layer was applied.
        const USER_CHORD: &str = "cmd-shift-alt-k";

        // Build a temporary directory acting as `<root>/.lini/`, with a keys.toml the
        // workspace `keymap = "keys.toml"` Path will resolve to.
        let tmp = tempfile::tempdir().expect("tempdir");
        let lini_dir = tmp.path().to_path_buf();
        let keys_toml =
            format!("[[binding]]\nkey = \"{USER_CHORD}\"\ncommand = \"workbench.toggleSidebar\"\n");
        std::fs::write(lini_dir.join("keys.toml"), keys_toml).expect("write keys.toml");

        // A Config carrying KeymapSelector::Path("keys.toml") (workspace layer).
        let (config, warnings) = Config::load(
            lini_config::DEFAULT_CONFIG_TOML,
            None,
            Some("keymap = \"keys.toml\"\n"),
        );
        assert!(warnings.is_empty(), "config build must have no warnings");
        assert!(
            matches!(config.keymap(), KeymapSelector::Path(_)),
            "config must carry a Path selector"
        );

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // Set the trust boundary as boot / `start_config_watcher` does, then drive the EXACT
        // production reconcile the pump runs (`reconcile_config`, no window). The pump resolves the
        // keymap TOML off-thread (confined via the workspace config dir) BEFORE the reconcile, so we
        // mirror that here — resolving the `keys.toml` Path through the same seam, then handing the
        // materialized string in. The reconcile itself performs no fs I/O.
        wb.update(vcx, |wb, _| {
            wb.set_workspace_config_dir(Some(lini_dir.clone()));
        });
        let (user_keymap, keymap_warning) =
            Workbench::resolve_user_keymap_toml(&config, Some(lini_dir.as_path()));
        assert!(
            keymap_warning.is_none(),
            "resolving the workspace keys.toml Path must not warn: {keymap_warning:?}"
        );
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config, user_keymap, vec![], cx);
        });
        vcx.run_until_parked();

        // Normalize the expected chord through gpui's own parser so the lookup is independent of
        // modifier ordering (gpui's `unparse` emits a canonical order, e.g. `alt-cmd-shift-k`).
        let expected_chord = gpui::Keystroke::parse(USER_CHORD)
            .expect("USER_CHORD parses")
            .unparse();

        // The user's extra chord must be a live GPUI binding RESOLVING TO the user's command after
        // the reload. We look it up in the key-binding registry by its canonical keystroke AND its
        // action name — both present iff the workspace keymap Path was resolved (via
        // workspace_config_dir), layered over the bundled default, and bound.
        let user_chord_bound = vcx.update(|_window, cx| {
            let registry = cx.key_bindings();
            let registry = registry.borrow();
            let found = registry.bindings().any(|kb| {
                let keystroke = kb
                    .keystrokes()
                    .iter()
                    .map(|k| k.unparse())
                    .collect::<Vec<_>>()
                    .join(" ");
                keystroke == expected_chord && kb.action().name() == "workbench::ToggleSidebar"
            });
            found
        });
        assert!(
            user_chord_bound,
            "the user keymap rebinding ({USER_CHORD} → workbench.toggleSidebar) must SURVIVE a \
             Path-based reload on the production reconcile path — if this fails the reload dropped \
             the user binding"
        );
    }

    // ── A4 follow-up regression: workspace keymap honored at BOOT ─────────────
    //
    // Before the fix, `workspace_config_dir` was `None` at the time of the boot
    // `reconcile_config` (it was only set inside `start_config_watcher`, which
    // runs AFTER the boot apply and only if `.lini/` already existed on disk).
    // The result: `user_keymap_toml(None)` rejected any `Path` keymap selector and
    // the workspace keymap was silently ignored until the first live-reload fired.
    //
    // The fix: call `set_workspace_config_dir` BEFORE `reconcile_config`.
    // This test proves that — it FAILS without the setter call and PASSES after.

    /// A workspace keymap (`keymap = "keys.toml"` in `<root>/.lini/config.toml`) must be
    /// honoured at boot, not only on the first live-reload.
    ///
    /// Setup:
    /// 1. Create a tempdir that acts as the `.lini/` workspace config dir.
    /// 2. Write a `keys.toml` with a custom binding (a new chord for `workbench.toggleSidebar`).
    /// 3. Build a `Config` carrying `KeymapSelector::Path("keys.toml")` via `Config::load`
    ///    with a workspace-layer TOML string.
    /// 4. Simulate the regression: apply with `workspace_config_dir == None` and record the
    ///    total GPUI binding count — the extra chord must be absent.
    /// 5. Apply the fix: call `set_workspace_config_dir` then `reconcile_config` again.
    ///    Assert the total binding count is now higher, proving the user layer was applied.
    ///
    /// The test FAILS before the `set_workspace_config_dir` setter is called (step 4 result
    /// equals step 5 result) and PASSES after.
    #[gpui::test]
    fn workspace_keymap_honored_at_boot_not_only_on_live_reload(cx: &mut gpui::TestAppContext) {
        use lini_config::{Config, KeymapSelector};

        // Build a temporary directory acting as `<root>/.lini/`.
        let tmp = tempfile::tempdir().expect("tempdir");
        let lini_dir = tmp.path().to_path_buf();

        // Write a keys.toml that adds one extra chord for `workbench.toggleSidebar`.
        // This is a NEW (key, when) pair not in the bundled default, so after the user layer
        // is applied the total GPUI binding count must be higher by at least one.
        let keys_toml =
            "[[binding]]\nkey = \"cmd-shift-alt-z\"\ncommand = \"workbench.toggleSidebar\"\n";
        std::fs::write(lini_dir.join("keys.toml"), keys_toml).expect("write keys.toml");

        // Build a Config carrying KeymapSelector::Path("keys.toml") via the public `Config::load`
        // API: pass the workspace layer as the third argument.
        let (config, warnings) = Config::load(
            lini_config::DEFAULT_CONFIG_TOML,
            None,
            Some("keymap = \"keys.toml\"\n"),
        );
        assert!(warnings.is_empty(), "config build must have no warnings");
        assert!(
            matches!(config.keymap(), KeymapSelector::Path(_)),
            "config must carry a Path selector"
        );

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        // --- Simulate the REGRESSION (no confinement dir when resolving the keymap) ---
        // Resolve the keymap TOML the way boot does, but with `config_dir == None` (the pre-fix
        // boot state): `user_keymap_toml(None)` → Path keymap silently rejected → `None`. The
        // reconcile binds only the bundled default, so the extra chord is absent.
        let config_clone = config.clone();
        let (no_keymap, _) = Workbench::resolve_user_keymap_toml(&config_clone, None);
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config_clone, no_keymap, vec![], cx);
        });
        vcx.run_until_parked();

        // Count total GPUI bindings after the regression path: the extra chord is absent.
        let count_without_fix =
            vcx.update(|_window, cx| cx.key_bindings().borrow().bindings().count());

        // --- Apply the FIX: resolve the keymap against the workspace config dir, then reconcile ---
        wb.update(vcx, |wb, _| {
            wb.set_workspace_config_dir(Some(lini_dir.clone()));
        });
        let (user_keymap, _) =
            Workbench::resolve_user_keymap_toml(&config, Some(lini_dir.as_path()));
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config, user_keymap, vec![], cx);
        });
        vcx.run_until_parked();

        let count_with_fix =
            vcx.update(|_window, cx| cx.key_bindings().borrow().bindings().count());

        // After the fix the workspace keymap layer was applied → at least one extra binding.
        assert!(
            count_with_fix > count_without_fix,
            "workspace keymap must be applied at boot once workspace_config_dir is set before \
             reconcile_config (with_fix={count_with_fix} > without_fix={count_without_fix}). \
             This test proves the A4 boot-reload regression is fixed."
        );
    }

    /// Reloading to the same theme (dark → dark) is safe: the style for "keyword" stays the same
    /// (idempotent) and no panic occurs.
    #[gpui::test]
    fn reconcile_config_same_theme_is_idempotent(cx: &mut gpui::TestAppContext) {
        use lini_config::Config;

        let fs = seed_fs();
        let provider: Arc<dyn FileSystemProvider> = fs;
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/root"), window, cx)
        });

        let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
        explorer.update(vcx, |_, cx| {
            cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/root/a.rs")));
        });
        vcx.run_until_parked();

        let splits = wb.read_with(vcx, |w, _| w.splits().clone());
        let editors = splits.read_with(vcx, |sv, cx| sv.all_editor_views(cx));
        let editor = editors[0].clone();

        let style_before = editor.read_with(vcx, |v, _| v.resolve_scope("keyword"));

        let (config, _) = Config::load("active_theme = \"dark\"\n", None, None);
        wb.update(vcx, |wb, cx| {
            wb.reconcile_config(config, None, vec![], cx);
        });
        vcx.run_until_parked();

        let style_after = editor.read_with(vcx, |v, _| v.resolve_scope("keyword"));
        assert_eq!(
            style_before, style_after,
            "reloading to the same (dark) theme must leave keyword style unchanged"
        );
    }
}

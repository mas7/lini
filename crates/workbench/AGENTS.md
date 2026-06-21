# `lini-workbench` — Charter (AGENTS.md)

## Purpose

`lini-workbench` (L5) is the IDE chrome — the GPUI shell that composes the editor surface, file
explorer, tabs, and split panes into a workspace. It owns:

- **BufferStore:** a `path → shared Entity<Document>` registry (dedup: opening an already-open path
  returns the existing entity; one buffer, N views). Orchestrates save (snapshot → off-thread
  `lini-fs` write → supersede-checked `mark_saved`) and dirty queries.
- **Explorer:** a custom virtualizing tree `Element` (request_layout → prepaint → paint, O(visible)
  realization) over `lini-fs`'s `Workspace` tree entity. Keyboard nav (up/down/Home/End/left=
  collapse/right=expand), create/rename/delete/reveal file system actions, inline filter, and
  "open editors" section. A `rows_realized()` perf-probe (analogous to the editor's `lines_shaped()`)
  asserts O(visible) realization as a deterministic CI gate.
- **Tabs + split panes:** a `Pane` = tab strip + active `EditorView`; panes compose into a recursive
  H/V `SplitTree`. The same `Entity<Document>` appears in many panes — one shared buffer, two views.
  Pure split/tab geometry (insert/close/split/focus/activate) is proptestable headlessly; GPUI only
  at the render edge.
- **Panel-host sidebar + `Workbench` root view:** the activity-bar + sidebar (explorer now, search
  Phase 5), the pane area, `default_keymap()` (D10), and the `Panel` trait + minimal built-in
  registry seam.

It does NOT own the editor surface itself (that is `lini-editor`), the filesystem seam
(`lini-fs`), the syntax/highlighting engine (`lini-syntax`), the theme definitions
(`lini-config`), the data-driven command/keymap registry (`lini-commands`, Phase 5), or the
extension contribution registry (`lini-extension`, Phase 6).

## Public API contract

Items are planned (Phase 4 Tasks 9–16); they land in later tasks. Nothing is public yet beyond the
empty lib. The planned surface is documented here so the charter is complete on creation.

**Planned public surface:**

- `BufferStore` — `open(path, cx) -> Entity<Document>` (provider supplied at construction;
  deduplicated via canonicalized path→entity map — `LocalFs` uses `std::fs::canonicalize` to
  resolve symlinks and case; `InMemoryFs` uses lexical normalization), `save(path, cx) ->
  Task<Result<(), WorkbenchError>>` (snapshot → off-thread `lini-fs` write → supersede-checked
  `mark_saved`), `is_dirty(path) -> bool`, `open_paths()`.
- `Explorer` — the explorer GPUI view (`impl Render`), its tree `Element` (`ExplorerElement`
  implementing the three-method GPUI element lifecycle), and `rows_realized()` /
  `rows_realized_reset()` (exposed only under `#[cfg(any(test, feature = "perf-probe"))]`).
  - `explorer::view` — [`ExplorerView`] (the `Render` view: owns `Workspace`, drives keyboard nav,
    maintains the filtered row cache, emits [`ExplorerEvent::OpenPath`]);
    [`ExplorerEvent`] (the event enum); [`ExplorerOpError`] (wraps `NameError` + `FsError`);
    [`explorer_keymap`] (the hardcoded Phase-4 keymap for the `"Explorer"` key context:
    up/down/left/right/enter/delete/backspace bindings).
  - `ExplorerView` mutation methods: `create_file(name, cx)`, `create_folder(name, cx)`,
    `rename_selected(new_name, cx)`, `delete_selected(cx)` (moves to OS trash; no confirm dialog
    in v1), `reveal(path, cx)` (expands ancestors and selects the node).
  - `ExplorerView::apply_watch_events(events, cx)` — the seam the live watcher-event pump
    (Task 16) will drive; also used in tests to inject synthetic echo / external events.
  - `explorer::mutations` — [`validate_name`] (pure name validation, no fs dependency);
    [`NameError`] enum (Empty / Whitespace / Separator / Reserved / NulByte / TooLong);
    `MAX_NAME_LEN = 255`.
- `Pane` + `SplitTree` — `Pane` (tab strip + active `EditorView`; add/close/activate tab),
  `SplitTree` (recursive H/V split node tree; insert/close/focus operations; pure geometry,
  gpui-free, proptestable).
- `Workbench` — the root GPUI view (`impl Render`); mounts the sidebar + pane area;
  `Workbench::new(workspace: Entity<Workspace>, store: Entity<BufferStore>, …)`;
  `default_keymap() -> Vec<gpui::KeyBinding>` (the hardcoded Phase-4 keymap; D10).
- `Panel` trait (D10 seam) — `fn id(&self) -> PanelId`, `fn render(&self, cx: &mut WindowContext)
  -> impl IntoElement` (the minimal shape Phase 6 will replace with the extension contribution
  path); `register_panel(…)` + `BuiltinPanelRegistry` (the tiny Phase-4 built-in registry).
- `WorkbenchError` — `thiserror` enum (save failures, fs errors, path not found, …).

`EditorElement` and the internal projection helpers are crate-private. The `rows_realized` probe
is not a release surface.

## Allowed dependencies

The layering law (Constitution + `xtask CRATE_DEPS`) permits `workbench` (L5) to depend on
`core`, `fs`, `config`, `syntax`, `search`, `commands`, `editor`, `extension`, and all external
deps the framework requires. Phase 4 uses the subset listed below.

Currently wired (Phase 4):

- `lini-core` (L0 — `Point`, latency value types, named `const`s)
- `lini-fs` (L1 — `FileSystemProvider`, `Workspace`, `LocalFs`, `InMemoryFs`, `FsError`,
  `DirEntry`, `WatchStream`)
- `lini-editor` (L4 — `Document`, `EditorView`, `ScrollState`)
- `lini-syntax` (L2 — `language_for_path`, `LanguageId`; used at open-file to pick the language
  for the new `EditorView` — D13)
- `lini-config` (L1 — `Theme`, `default_dark_theme`; the workbench renders themed chrome)
- `lini-text` (L1 — `Transaction`, `Origin`; dev-dependency only, used in buffer-store tests)
- `gpui` (the GPU framework; pinned at workspace rev)
- `gpui_platform` (platform abstractions; pinned at workspace rev)

Permitted-but-not-yet-added (arrives in later phases):

- `lini-commands` (L2 — Phase 5; replaces the hardcoded `default_keymap`)
- `lini-search` (L2 — Phase 5; search panel)
- `lini-extension` (L3 — Phase 6; replaces the `Panel` seam with the real contribution registry)

## Invariants

- **State/View seam:** durable, serializable state lives in `lini-fs` entities (`Workspace`,
  `TreeNode`) and `lini-editor` entities (`Document`). Ephemeral view state (expanded-set, scroll
  offset, selection highlight, tab order, split geometry, filter text) lives in workbench views and
  is rebuildable from the underlying entities. No durable state is kept only in GPUI view structs.
- **O(visible) realization:** `prepaint` in `ExplorerElement` realizes ONLY the visible rows.
  `rows_realized()` is a hard CI assertion, analogous to `lines_shaped()`.
- **Off-thread IO:** all disk reads, directory walks, and saves run on `cx.background_executor()`.
  The UI thread applies only the result (diff to tree, `mark_saved` call). Never `std::fs::*`
  on the UI thread.
- **Watcher diff on UI thread:** `notify` events cross to the UI thread, are debounced, and the
  pure `diff(tree, events) -> (tree, row_delta)` from `lini-fs` is applied on the UI thread.
  Explorer-initiated mutations are reconciled against resulting watch events by stable `NodeId`
  (D8) to prevent double-application.
- **Generation/epoch supersession:** every off-thread task carries an epoch; a stale result (the
  subtree was collapsed or deleted since the spawn) is discarded at install time, exactly mirroring
  `editor::EditorSyntax::install_if_current`.
- **One buffer, N views:** the `BufferStore` enforces that a given canonical path maps to exactly
  one `Entity<Document>`. A second call to `open(path)` with the same path returns the existing
  entity. View state diverges; buffer state is shared via GPUI's entity model.
  The cross-view re-render contract (an edit in one `EditorView` triggers `cx.notify()` which
  causes every other view's render to see the updated buffer) is owned by `EditorView`'s
  `cx.observe` + the edit-path `cx.notify()` call — not by `BufferStore`. `BufferStore`'s tests
  prove shared STATE (same `entity_id`, shared rope); re-render propagation is tested in the
  `EditorView` layer.
- **No `unwrap`/`expect` in non-test code** except on a documented invariant (comment why).
- **`lini-fs` owns disk IO; `lini-editor` owns the rope.** The workbench orchestrates between them
  but never reaches into the rope directly or issues raw `std::fs` calls.
- **Pure SplitTree geometry:** insert/close/split/focus/activate operations on `SplitTree` are
  pure functions on a plain data structure (no GPUI), proptested headlessly with round-trip checks.
- **Language associated with the buffer-store entry:** language detection (`language_for_path`) runs
  once at open and is stored on the `BufferStore` entry, so two views of one file agree on language
  without recomputing it per view (D13).

## Patterns

**Off-thread directory read with supersession (D6):**

```rust
let epoch = self.next_epoch();
cx.spawn(async move |this, cx| {
    let result = cx.background_executor().spawn(async move {
        provider.read_dir(&path)
    }).await;
    this.update(&mut cx, |view, cx| view.install_if_current(result, epoch, cx))
})
```

Mirror `editor::EditorSyntax` for the spawn/supersede/notify cycle.

**BufferStore dedup:**

```rust
if let Some(entity) = self.open_buffers.get(&canonical_path) {
    return entity.clone();
}
let doc = Document::from_file(path.clone(), &text);
let entity = cx.new(|_| doc);
self.open_buffers.insert(canonical_path, entity.clone());
entity
```

**Explorer virtualization:** identical structure to `EditorElement` — `request_layout` claims the
full bounds with `Style { size: gpui::Size::full(), .. }`; `prepaint` calls `lini-fs::flatten` to
get the row list, then realizes only the visible window; `paint` draws them. `rows_realized()`
counts realized rows per frame.

**GPUI `cx.observe` for cross-entity reactivity:** the `Workbench` and `Pane` observe their
`Entity<Document>` handles; an edit in one view triggers `cx.notify()` which causes the shared
entity's view in every other pane to re-render. No explicit invalidation threading needed.

## Anti-patterns

- Do NOT call `std::fs::*` directly on the UI thread. All disk IO goes through `lini-fs`'s
  `FileSystemProvider` on the background executor.
- Do NOT add `lini-fs` functionality to `lini-editor` (the editor crate must remain `fs`-free).
- Do NOT put GPUI types in the pure projection/geometry modules (`SplitTree`, `flatten`, `diff`).
  They stay headlessly testable with no GPUI import.
- Do NOT call `language_for_path` per-view. Call it once at open and store on the buffer-store
  entry. Two views of one file must use the same `LanguageId`.
- Do NOT import `lini-extension`, `lini-commands`, or `lini-search` until their phases arrive
  (Phase 6, 5, and 5 respectively). Use the Phase-4 seam (`Panel` trait, `default_keymap`) until
  then.
- Do NOT abstract GPUI behind a god-wrapper (spec D5). Accept `Window`/`App`/`Entity` directly
  in the view and element layers.
- Do NOT shape/realize rows outside the visible window in `ExplorerElement` — O(visible) is a
  hard invariant guarded by the `rows_realized` CI gate.
- Do NOT keep durable IDE state (open files, expanded dirs, split layout) only in view structs.
  State that must survive a view teardown belongs in the `BufferStore` or `lini-fs` entities.

## How to extend

- **Adding a new panel:** `docs/workflows/add-a-workbench-panel.md`. NOTE: Phase 4 uses the
  built-in `Panel` trait + registry seam (D10). Step 2 of that playbook says "register as a
  contribution" — until Phase 6 this means registering with the built-in `BuiltinPanelRegistry`
  in `workbench`, not the `lini-extension` contribution registry.
- **Adding a workbench keybinding:** `docs/workflows/add-a-keybinding.md`. Phase 4 adds bindings
  to `default_keymap()` in `workbench`. Phase 5 migrates this to the `lini-commands` crate.
- **Adding a command:** `docs/workflows/add-a-command.md`. Phase 4 wires commands directly.
- **New language:** `docs/workflows/add-a-language.md` (owned by `lini-syntax`; no workbench
  change needed unless a new file-type icon is required).

## D10 Deviation — contribution registry deferred

`docs/workflows/add-a-workbench-panel.md` step 2 mandates panels register through the `extension`
contribution registry (L3). That registry arrives in Phase 6.

**Phase 4 deviation:** `lini-workbench` stands up a MINIMAL `Panel` trait + a tiny
`BuiltinPanelRegistry` directly in `workbench`. Built-in panels (explorer, future search) register
with this registry. The workbench also provides a hardcoded `default_keymap()` (the Phase-2
precedent from `lini-editor`) until the L2 `lini-commands` crate arrives in Phase 5.

**Phase 5** replaces `default_keymap()` with data-driven bindings from `lini-commands`.
**Phase 6** replaces the `BuiltinPanelRegistry` + `Panel` seam with the real `lini-extension`
contribution registry, removing this deviation entirely.

This deviation is intentional, documented, and bounded. No Constitution edit is needed.

## Tests

- **gpui state-transition interaction tests** (not pixels): open/close/focus panel state
  transitions; `BufferStore` dedup (opening the same path twice → one entity; editing in one
  `EditorView` re-renders the other); tab open/close/activate; split insert/close/focus; explorer
  keyboard-nav + create/rename/delete state. Use `gpui::TestAppContext`; assert entity identity and
  view state, not pixel output.
- **`rows_realized` virtualization gate:** a `#[gpui::test]` opens a tree large enough to far
  exceed the viewport (e.g. 1 000 nodes) and asserts `rows_realized() <= viewport_rows + 2`
  (the hard O(visible) CI assertion for the explorer, analogous to `prepaint_shapes_only_visible_rows`).
- **Pure-geometry headless tests:** `SplitTree` insert/close/split/focus operations (proptest
  round-trips: split-then-close-active is identity; focus always lands on a valid pane);
  `BufferStore` dirty-tracking and dedup logic (pure, no gpui needed).
- **Integration harness (headless):** the umbrella's `open-folder → open-file → edit → split →
  save` flow, using `InMemoryFs` as the provider. Asserts dirty bit, dedup, split geometry, and
  that `mark_saved` clears the dirty flag only if the document version hasn't advanced.
- **Name validation** (`src/explorer/mutations.rs`): each `NameError` variant is triggered by the
  corresponding bad input; valid names (`"main.rs"`, `"sub dir"`, `".hidden"`) return `Ok(())`.
- **Explorer mutations** (`src/explorer/view.rs`): `create_file`/`create_folder` add a row and
  select the new node; parent resolution is correct for file-selected vs expanded-dir-selected;
  `rename_selected` changes the name in `rows_cache`; `delete_selected` removes the row;
  `create_file` followed by an OS-watcher echo via `apply_watch_events` yields exactly one row
  (dedup proof); an external `Created` event merges into the view via `apply_watch_events`;
  `reveal` expands ancestors and selects the target node.
- Coverage expectation: pure modules (`SplitTree`, `BufferStore` pure logic) ≥ 90%; GPUI glue
  is covered by the state-transition + gate tests; pixel draw is excluded from the coverage bar
  (documented exception, mirroring `lini-editor`).

# Phase 4 — Workspace, Explorer, Files — Design Spec

**Status:** DESIGN (for review). Successor to Phase 3 (syntax, merged). Greenfield on the fs/workbench
side. Grounded in the umbrella spec (`2026-06-20-lini-core-ide-design.md` §3, §4.4, §5.4, §6.1, §6.6,
§9.1, §10), the design-reference React prototype (`design-reference/src/app/{Explorer,EditorTabBar}.tsx`),
and a 4-area Phase-4 design scout (2026-06-21).

**Goal (one sentence):** Open a folder, browse it in a live virtualized file explorer, open files into
tabs and split panes that share one buffer across views, and save edits to disk — all off-thread,
headless-testable, and within the 120 Hz budget.

---

## 1. Scope

**In (the umbrella §10 Phase-4 gate: "explorer + split flows tested"):**
- `lini-fs` (L1): a `FileSystemProvider` trait + a `LocalFs` impl (std::fs), an `InMemoryFs` (tests), a
  gitignore-aware lazy tree model, a `notify` watcher, and a single-root `Workspace`.
- `lini-workbench` (L5): the GPUI chrome — a **buffer store** (path → shared `Entity<Document>`), the
  **explorer** (virtualized tree, keyboard nav, create/rename/delete/reveal, filter, "open editors"),
  **tabs**, and **split panes** (a recursive split tree of `Pane`s, each a tab strip + active editor).
- Open-folder / open-file; dirty tracking + explicit save (Cmd-S); the panel-host sidebar (explorer
  now, search later).
- Additive `editor::Document` API: optional path identity + a saved-version baseline (for `is_dirty`).

**Out (kept as seams, deferred):** search panel + symbols/outline (Phase 5); status bar + command
palette + full a11y (Phase 6); the data-driven `commands`/keymap crate (Phase 5; Phase 4 hardcodes
keybindings like Phase 2's `default_keymap`); the `extension`/contribution registry (Phase 6; Phase 4
wires built-ins directly behind a seam); git status, diagnostics, "drift", and the AI context menu
(post-v1); multi-root workspaces, tab reorder/pin/preview, drag-and-drop, multi-select (later).

---

## 2. Settled decisions (D1–D14)

**D1 — Two charter-first crates.** `lini-fs` (L1 → core only) and `lini-workbench` (L5 → core, all
services, editor, gpui). Both slots are already reserved in the Constitution + `xtask` `CRATE_DEPS`/
`LAYERS`; create-first mandates `AGENTS.md` before source via `cargo xtask new-crate`. No Constitution
edit needed.

**D2 — `lini-fs` is a pure-trait + effectful-adapter split inside one L1 crate.** A `FileSystemProvider`
**trait** (the only disk seam), a **pure** tree/diff/ignore/sort/flatten model (gpui-free, deterministic,
proptestable), a `LocalFs` adapter (std::fs + `notify` + `ignore`), and an `InMemoryFs` for headless
tests. Satisfies "fs is L1 → core", keeps ≥90% coverage reachable, and makes remote/virtual fs a later
drop-in (umbrella §6.1). `fs` deals in paths/bytes/metadata/watch-events — **never** `text::Buffer`
(that's a sibling L1 crate; buffer construction happens at L4/L5).

**D3 — Save/dirty ownership = a workbench buffer store (your fork choice).** `lini-workbench` owns a
`BufferStore` mapping canonical path → shared `Entity<Document>`. Opening an already-open file returns
the existing entity ("one shared buffer, two views" for free via GPUI shared entities + `cx.observe`).
`editor::Document` gains **additive, disk-agnostic** state — an optional `path` and a `saved_version:
u64` baseline so `is_dirty() = version() != saved_version` — but the **disk write goes through the `fs`
provider**, orchestrated by the store (the editor crate never gains an `fs` dep nor raw `std::fs`).
Save = `snapshot().text()` → `provider.write(path, bytes)` off-thread → on success the store records the
new `saved_version` if the document hasn't advanced past the written snapshot (a supersession check
identical to syntax's `install_if_current`).

**D4 — Explorer renders via a custom virtualizing `Element` (your fork choice).** Reuse the editor's
proven `request_layout → prepaint → paint` virtualization (shape/realize only visible rows) rather than
gpui's `uniform_list`, so the explorer can carry sticky folder headers, indent guides, status dots, and
a deterministic CI gate. A `rows_realized()` probe (analogous to the editor's `lines_shaped()`) asserts
O(visible) realization regardless of tree size.

**D5 — Full scope (your fork choice): fs + explorer + tabs + splits** (see §1).

**D6 — Off-thread IO + watcher via the proven spawn+marshal+supersede pattern.** Directory reads, the
initial walk, and large-subtree expansion run on `cx.background_executor()`, then install on the UI
thread carrying a generation/epoch so a result for a since-collapsed/since-deleted dir is discarded
(mirrors `spawn_reparse`/`install_if_current`). The `notify` watcher runs on its OS thread (FSEvents);
its events cross to the UI thread, are **debounced**, and **diff into the tree on the UI thread** via a
pure diff function. Cancel-on-drop throughout. No UI state is mutated off-thread.

**D7 — Pure-projection geometry for the tree.** A gpui-free module computes `flatten(tree, expanded) ->
Vec<VisibleRow>`, the visible window over a fixed row height, keyboard-nav targets
(up/down/Home/End/left=collapse/right=expand), and the watcher `diff(tree, events) -> (tree, row_delta)`.
All proptested headlessly (round-trips: expand-then-collapse is identity; a create/delete event maps to
a minimal correct row delta), mirroring `editor::projection`.

**D8 — Node identity = interned stable `NodeId` → current path.** Nodes key by an interned `NodeId`
mapped to their current path, so a rename/move preserves expanded + selection state (keying by raw path
would lose it). The watcher diff is expressed over stable identity.

**D9 — Single-root `Workspace` for v1.** The `Workspace`-over-`FileSystemProvider` type does not
foreclose multi-root, but v1 opens exactly one root folder.

**D10 — Defer the contribution registry; wire built-ins directly behind a seam.** The L3 `extension`
contribution registry arrives in Phase 6. Phase 4 stands up a **minimal panel/command seam** in
`workbench` (a `Panel` trait + a tiny built-in registry) so the explorer/tabs register through a stable
shape that Phase 6 can replace, but does NOT build the full extension system. Keybindings are a
hardcoded `workbench::default_keymap()` (the Phase-2 precedent) until the L2 `commands` crate (Phase 5).
This deviation from `add-a-workbench-panel.md` is documented in the workbench charter.

**D11 — Save UX = explicit Cmd-S (v1).** No autosave. Atomic write (temp file + rename). Close-with-
unsaved prompts (discard / keep / save). Conflict detection: compare the on-disk mtime/len at save
against the baseline captured at open/last-save; surface a conflict rather than clobbering. Preserve the
original line-ending style and trailing-newline on write (capture the file's dominant ending at read).

**D12 — Large-file discipline at the `fs` boundary.** The provider exposes chunked/streamed reads; a
file is never slurped into one `String` above a size cap. Named-const thresholds, reconciled with the
editor's existing Phase-3 degraded mode (>4 MiB / >32 KiB line): a `MAX_OPEN_BYTES` read-cap and a
chunked path above it. (These resolve umbrella §12's open degraded-mode constants.)

**D13 — Language detection reuses `syntax::language_for_path`.** The explorer's open-file action calls
the existing `language_for_path(&Path)` to pick the `LanguageId` for `EditorView::with_language`, so
opening from the tree exercises the exact path the bin already uses. Language is associated with the
buffer-store entry (so two views of one file agree), not recomputed per view.

**D14 — Scope discipline vs the prototype.** Implement the v1-real subset (tree, expand/collapse,
filter, create/rename/delete/reveal, open-editors, file-type icons, tabs, splits). Explicitly exclude
the prototype's status chips (modified/drift/err), the AI context menu, and the outline/symbols section
(symbols are Phase 5). The dirty indicator ↔ close-button shared slot (dot by default, × on hover) IS
copied (it's a clean, fidelity-correct affordance).

---

## 3. Crate structure & public-API delta

### 3.1 `lini-fs` (L1 → core) — pure trait + effectful adapters
- `FileSystemProvider` trait (object-safe where it can be; the only disk seam):
  - `read_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError>` (one level; lazy).
  - `read(&self, path: &Path) -> Result<FileRead, FsError>` where `FileRead` is small-text-`String` or a
    chunked/streamed reader above `MAX_OPEN_BYTES` (D12).
  - `write(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError>` (atomic; temp+rename — D11).
  - `create_file` / `create_dir` / `rename` / `remove` (move-to-trash on macOS where available — D11).
  - `metadata(&self, path: &Path) -> Result<Metadata, FsError>` (len, mtime, kind).
  - `watch(&self, root: &Path) -> Result<WatchStream, FsError>` (off-thread; cancel-on-drop — D6).
- `DirEntry { name, kind: File|Dir, … }`, `Metadata`, `FsError` (`thiserror` enum; never panics — fs is
  the most failure-prone surface).
- Pure tree model: `TreeNode`/`NodeId`-interned tree, `Workspace { root, provider }`, `expanded: Set<NodeId>`,
  gitignore filter (`ignore` crate), sort (dirs-first, case-insensitive), `flatten(tree, expanded) ->
  Vec<VisibleRow>`, and `diff(tree, debounced_events) -> (tree, row_delta)` (D7/D8). All gpui-free.
- `LocalFs` (std::fs + notify + ignore), `InMemoryFs` (seeded map for tests).

### 3.2 `editor::Document` — additive (disk-agnostic)
- `path: Option<PathBuf>` (the file identity, set at open; `None` for scratch).
- `saved_version: u64` + `is_dirty(&self) -> bool` (`version() != saved_version`); `mark_saved(version: u64)`.
- `line_ending: LineEnding` (captured at read, round-tripped on write — D11).
- No `save()` on Document itself (the store/`fs` performs the write); no `fs` dep added to `editor`.

### 3.3 `lini-workbench` (L5 → core, fs, editor, syntax, config, gpui)
- `BufferStore` (D3): `open(path) -> Entity<Document>` (dedupes via path→entity map), `save(path, cx)`
  (snapshot → off-thread `fs.write` → supersede-checked `mark_saved`), dirty queries.
- `Explorer` (D4): the custom virtualizing tree `Element` + view; reads the `fs` `Workspace` tree
  entity; keyboard nav, filter, inline create, context menu (real create/rename/delete/reveal — D14).
- `Pane` + `SplitTree` (D5): a `Pane` = tab strip + active `EditorView`; panes compose into a recursive
  H/V split tree. Tabs are `Entity<Document>` handles from the store; the same handle can appear in many
  panes. Pure split/tab structure (insert/close/split/focus) is proptestable; gpui only at the render edge.
- `Workbench` root view: the activity-bar + panel-host sidebar (explorer now), the pane area, and
  `default_keymap()` (D10). Replaces the bin's bare `EditorView` mount.
- `Panel` trait + minimal built-in registry seam (D10).

### 3.4 `lini` (bin)
- Replace the single-file `std::fs` boot (`initial_document`) with: open a root folder (CLI folder arg
  or open-folder command) → mount the `Workbench` over a `LocalFs`-backed `Workspace`.

---

## 4. Threading & concurrency (D6)
- **Directory reads / walk / expand:** `cx.spawn(async move |this, cx| { let r =
  cx.background_executor().spawn(read).await; this.update(cx, |v, cx| v.install_if_current(r, epoch)) })`,
  carrying a per-subtree epoch so stale results (since-collapsed/deleted) are discarded.
- **Watcher:** `fs.watch(root)` runs notify on its OS thread; events stream over a channel into a
  `cx.spawn` receiver that **debounces** (window TBD, ~50–100 ms) then applies the **pure** `diff` to the
  tree entity **on the UI thread**. Echo/dedup: explorer-initiated mutations (create/rename/delete) are
  reconciled against the resulting watch events by stable `NodeId` so a change isn't double-applied.
- **Save:** snapshot (O(1), thread-safe) → `cx.background_executor().spawn(fs.write)` → on the UI thread
  `mark_saved` IF the document's version hasn't advanced past the written snapshot.

---

## 5. Testing strategy (umbrella §9.1)
- **`lini-fs` (≥90%, headless):** `InMemoryFs` + temp-dir fixtures; gitignore cases; proptests for the
  pure model — `flatten`/expand-collapse round-trips, sort determinism, and the watcher `diff` against an
  `InMemoryFs` oracle (events → tree delta equals a full re-walk). No gpui, no unseeded clock/random.
- **`lini-workbench` (gpui state-transition tests, not pixels):** open/close/focus panel transitions;
  `BufferStore` dedup (opening a path twice yields one entity; edit in one view re-renders the other);
  tab open/close/activate; split insert/close; the explorer keyboard-nav + create/rename/delete state.
  A deterministic `rows_realized()` gate (D4) asserting O(visible) tree realization.
- **Integration harness (headless):** the umbrella's `open-folder → open-file → edit → highlight →
  split` flow driven through the GPUI test context — the Phase-4 definition-of-done gate.

## 6. Performance (120 Hz)
Per-frame explorer work is O(visible rows) via the custom Element (D4); flatten is incremental (no full
re-walk per frame); the ignore-walk + dir reads + watcher diff are off-thread (D6); the tree never blocks
the UI thread on a syscall. The `rows_realized` probe gates virtualization in CI like `lines_shaped`.

## 7. Definition of done (the §10 gate)
`cargo xtask check` green (incl. `lini-fs` ≥90% coverage); the integration harness exercises
open-folder → open-file (into a tab) → edit (highlighted) → split (same file, two views, one buffer) →
save (dirty cleared); explorer create/rename/delete/reveal + keyboard nav tested; `rows_realized` gate
holds. CI green.

## 8. Risks & open items
- **Watcher echo/dedup** (explorer op + its own watch event) — the hardest correctness surface; modeled
  as a pure diff over stable `NodeId` and proptested against an `InMemoryFs` oracle (§5).
- **Contribution-seam deviation** (D10) — documented; Phase 6 replaces it. Risk: the built-in seam shape
  doesn't generalize — mitigated by keeping it minimal and trait-shaped.
- **`notify` + `ignore` are new workspace deps** — pin them in `[workspace.dependencies]` (one locked
  unit, like the grammars).
- **Conflict-on-save UX** (D11) — v1 detects + surfaces; full 3-way merge is out of scope.
- **Split-tree complexity** — the recursive H/V tree is the largest single piece; the pure structure is
  proptested before the gpui render edge.
- **Two watchers** (`fs` now, `config` hot-reload in Phase 5, both L1) — Phase 4 owns the `fs` watcher;
  the watcher primitive's home (fs vs a shared spot) is revisited in Phase 5.

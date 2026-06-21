# Phase 4 — Workspace, Explorer, Files — Implementation Plan

> **For agentic workers:** execute via subagent-driven-development (fresh implementer per task, full
> `cargo xtask check` each, controller review of every diff, **independent adversarial review** on the
> load-bearing tasks flagged `[REVIEW]`). Steps use `- [ ]` tracking. **Code is authored at dispatch
> time** from the signatures here + the design spec (the Phase-3 precedent), not inlined in every step.

**Goal:** Open a folder → live virtualized explorer → open files into tabs + split panes sharing one
buffer → save to disk; off-thread, headless-testable, 120 Hz.

**Design spec:** `docs/superpowers/specs/2026-06-21-lini-phase4-workspace-explorer-design.md` (D1–D14).

**Architecture:** two charter-first crates — `lini-fs` (L1 → core; pure trait + tree model + effectful
`LocalFs`/`notify`/`ignore` + `InMemoryFs`) and `lini-workbench` (L5; buffer store, explorer Element,
tabs, split tree). `editor::Document` gains additive path/dirty/save-baseline. The bin mounts a
`Workbench` instead of a bare `EditorView`.

**Order rationale:** `fs` bottom-up (trait → adapters → tree → watcher → mutations) so each layer tests
headlessly; then the small `Document` delta; then `workbench` (store → save → explorer → tabs → splits →
root) on top; then the bin + integration gate + docs. Group by crate/file to keep tasks independent.

**Tech stack:** Rust, GPUI (pinned rev `f99df1a1`), `notify` (watcher), `ignore` (gitignore walk),
`thiserror`, the existing `text`/`syntax`/`config`/`editor` crates.

---

## Workstream A — `lini-fs` (L1, pure/headless)

### Task 1 — Scaffold `lini-fs` charter-first + pin deps
- **Files:** `crates/fs/AGENTS.md` (via `cargo xtask new-crate fs`), `crates/fs/Cargo.toml`, root
  `Cargo.toml` `[workspace.dependencies]`, root `AGENTS.md` index (auto by new-crate).
- Steps: `cargo xtask new-crate fs`; fill the charter — Purpose (provider trait + pure tree model +
  watcher + ignore; does NOT own gpui/rendering/Buffer), Allowed deps (`core`, `notify`, `ignore`,
  `thiserror`; **no gpui, no text**), Invariants (gpui-free; provider is the only disk seam; no panic on
  fs errors; deterministic tree given a provider), Tests (`InMemoryFs` + temp-dir + gitignore + proptest).
  Pin `notify`/`ignore` in `[workspace.dependencies]` (one locked unit). `cargo xtask preflight` ok.
- **Gate:** preflight ok, empty crate builds. **Commit:** `feat(fs): scaffold the fs crate (L1) charter-first`.

### Task 2 — `FsError`, entry/metadata types, `FileSystemProvider` trait, `InMemoryFs`
- **Files:** `crates/fs/src/{error.rs, provider.rs, memory.rs, lib.rs}`.
- `FsError` (`thiserror`); `DirEntry{name,kind}`, `FileKind::{File,Dir}`, `Metadata{len,mtime,kind}`,
  `FileRead::{Text(String), Chunked(..)}` (D12), `LineEnding`. The `FileSystemProvider` trait
  (`read_dir`/`read`/`write`/`create_file`/`create_dir`/`rename`/`remove`/`metadata`/`watch` — spec §3.1).
  `InMemoryFs` (seeded map) implementing it for tests.
- **Tests:** `InMemoryFs` round-trips (write→read, create→read_dir, rename, remove); error cases
  (missing path → typed `FsError`, never panic).
- **Gate/commit:** `cargo xtask check`; `feat(fs): FileSystemProvider trait + InMemoryFs + error model`.

### Task 3 — `LocalFs` reads (std::fs) + temp-dir tests
- **Files:** `crates/fs/src/local.rs`.
- `LocalFs` implements `read_dir`/`read`/`metadata` over `std::fs` (chunked read above `MAX_OPEN_BYTES`
  per D12; no panic — map every IO error to `FsError`).
- **Tests:** temp-dir fixtures (create files/dirs, assert listing/read/metadata); a >cap file uses the
  chunked path; a permission/missing error returns `FsError`.
- **Gate/commit:** `feat(fs): LocalFs read_dir/read/metadata over std::fs`.

### Task 4 — Pure tree model: `Workspace`, `NodeId`, ignore, sort, `flatten` `[REVIEW]`
- **Files:** `crates/fs/src/tree.rs` (gpui-free).
- `NodeId` interning (D8); `TreeNode`/the lazy tree; `Workspace{root, provider}`; `expanded: Set<NodeId>`;
  gitignore filter (`ignore`); sort (dirs-first, case-insensitive); `flatten(tree, expanded) ->
  Vec<VisibleRow>` and keyboard-nav target helpers (D7). Lazy per-directory child loading (children
  populated on first expand via the provider).
- **Tests (proptest, headless over `InMemoryFs`):** expand-then-collapse is identity; `flatten` yields
  exactly the visible (expanded-ancestor) rows in sorted order; ignore rules exclude matched paths;
  nav targets are in-range. ≥90% coverage on this module.
- **Review:** `[REVIEW]` — the tree/flatten/nav math is the explorer's load-bearing pure core.
- **Commit:** `feat(fs): pure lazy tree model (NodeId, ignore, sort, flatten)`.

### Task 5 — Watcher: `LocalFs::watch` (notify) + pure `diff(tree, events)` `[REVIEW]`
- **Files:** `crates/fs/src/{local.rs, watch.rs}`.
- `LocalFs::watch(root) -> WatchStream` (notify on its OS thread; cancel-on-drop). The **pure**
  `diff(tree, debounced_events) -> (tree, row_delta)` keyed by stable `NodeId` (D6/D8) — create/delete/
  rename/move map to a minimal correct delta.
- **Tests:** proptest the `diff` against an `InMemoryFs` oracle — applying a random sequence of
  fs mutations then `diff` equals a full re-walk + flatten; rename preserves `expanded`/identity. A
  temp-dir integration test that a real fs change produces the expected event(s).
- **Review:** `[REVIEW]` — the watcher diff + echo/dedup is the hardest correctness surface (spec §8).
- **Commit:** `feat(fs): notify watcher + pure tree-diff over stable NodeId`.

### Task 6 — Mutations: write (atomic), create/rename/remove
- **Files:** `crates/fs/src/local.rs`.
- `write` (temp file + rename, atomic — D11), `create_file`/`create_dir`, `rename`, `remove`
  (move-to-trash on macOS where available, else error/hard-delete behind a flag). Line-ending +
  trailing-newline preserved on write (D11).
- **Tests:** temp-dir — write is atomic (no partial on simulated failure where testable), rename/remove
  effects, line-ending round-trip.
- **Commit:** `feat(fs): atomic write + create/rename/remove`.

## Workstream B — `editor::Document` delta (small, additive)

### Task 7 — `Document` path + dirty baseline + line-ending (additive, disk-agnostic)
- **Files:** `crates/editor/src/document.rs`, `crates/editor/AGENTS.md`.
- Add `path: Option<PathBuf>`, `saved_version: u64`, `is_dirty()`, `mark_saved(version)`, `line_ending`
  (D3). NO `fs` dep, NO `save()` on Document (the store writes). Update the charter's API contract.
- **Tests:** `is_dirty` flips on edit and clears on `mark_saved(current_version)`; a fresh `from_str`
  with a path is not dirty.
- **Commit:** `feat(editor): Document path + saved-version dirty baseline (disk-agnostic)`.

## Workstream C — `lini-workbench` (L5, GPUI chrome)

### Task 8 — Scaffold `lini-workbench` charter-first
- **Files:** `crates/workbench/AGENTS.md` (`cargo xtask new-crate workbench`), `Cargo.toml`, root index.
- Charter: Purpose (IDE chrome — buffer store, explorer, tabs, splits, panel host); Allowed deps
  (`core`, `fs`, `editor`, `syntax`, `config`, `gpui`); the **D10 deviation note** (built-in panels +
  hardcoded keymap; contribution registry deferred to Phase 6); Tests (gpui state-transition + the
  integration harness). preflight ok.
- **Commit:** `feat(workbench): scaffold the workbench crate (L5) charter-first`.

### Task 9 — `BufferStore` (path → shared `Entity<Document>`) `[REVIEW]`
- **Files:** `crates/workbench/src/buffer_store.rs`.
- `BufferStore` with `open(path, cx) -> Entity<Document>` (dedup via a `HashMap<PathBuf, WeakEntity<Document>>`;
  reuses a live entity, else reads via `fs` + builds a `Document` with path/line-ending; picks language
  via `syntax::language_for_path` — D3/D13). Dirty queries.
- **Tests (gpui):** opening a path twice yields ONE entity; an edit through one handle re-renders a
  second `EditorView` over the same entity ("one buffer, two views"); a closed-then-reopened path
  rebuilds.
- **Review:** `[REVIEW]` — the shared-entity dedup is the central Phase-4 pivot.
- **Commit:** `feat(workbench): BufferStore — one shared Document per path`.

### Task 10 — Save path (off-thread, supersede-checked, conflict-detected)
- **Files:** `crates/workbench/src/buffer_store.rs`.
- `save(path, cx)`: snapshot → `cx.background_executor().spawn(fs.write)` → on the UI thread
  `mark_saved` IF the document version hasn't advanced past the written snapshot (supersede, mirrors
  `install_if_current`); conflict detection vs the on-disk mtime/len baseline (D11) → surface a conflict
  rather than clobber.
- **Tests (gpui):** save clears dirty; an edit during the in-flight write keeps it dirty (supersede);
  a simulated on-disk change since open is detected as a conflict.
- **Commit:** `feat(workbench): off-thread save with supersession + conflict detection`.

### Task 11 — Explorer: custom virtualizing `Element` + geometry + `rows_realized` gate `[REVIEW]`
- **Files:** `crates/workbench/src/explorer/{element.rs, projection.rs}`.
- The custom `request_layout→prepaint→paint` tree Element realizing ONLY visible rows over
  `fs::flatten` (D4), with sticky folder headers + indent guides; a pure `projection` module for the
  visible-window + row geometry; a `rows_realized()` probe (D4/D6).
- **Tests:** a deterministic gate (small tree vs 100× tree → identical rows realized, ≤ window+const) —
  the explorer analogue of `lines_shaped`.
- **Review:** `[REVIEW]` — virtualization correctness + the O(visible) gate.
- **Commit:** `feat(workbench): virtualizing explorer Element + O(visible) gate`.

### Task 12 — Explorer view: keyboard nav, filter, open-file
- **Files:** `crates/workbench/src/explorer/view.rs`.
- The explorer view: arrow/Home/End/Enter/left-collapse/right-expand nav (over `fs` nav helpers),
  name-filter, selection, and the open-file action → `BufferStore.open` → a tab in the active pane.
- **Tests (gpui state):** nav moves the selected row; expand/collapse toggles state; filter flattens;
  Enter opens the file into a tab (store has the entity).
- **Commit:** `feat(workbench): explorer view — keyboard nav, filter, open-file`.

### Task 13 — Explorer mutations: create/rename/delete/reveal + watcher reconciliation `[REVIEW]`
- **Files:** `crates/workbench/src/explorer/{view.rs, mutations.rs}`.
- Inline new-file/new-folder (name validation), rename (inline/F2), delete (trash + confirm), reveal —
  all via the `fs` provider; reconcile the explorer op with the resulting watch event by stable `NodeId`
  so the change isn't double-applied (D6 echo/dedup).
- **Tests (gpui + fs):** create/rename/delete update the tree exactly once (no double-apply); a
  concurrent external change merges; name validation rejects bad names.
- **Review:** `[REVIEW]` — the op↔watcher dedup is the spec's flagged hard surface.
- **Commit:** `feat(workbench): explorer create/rename/delete/reveal + watcher dedup`.

### Task 14 — Tabs: `Pane` tab strip
- **Files:** `crates/workbench/src/pane/{tab_bar.rs, pane.rs}`.
- A `Pane` = tab strip + active `EditorView` over a store handle; open/close/activate; the dirty-dot ↔
  close-× shared slot (D14); arrow-key tab nav.
- **Tests (gpui state):** open adds a tab (no dup), close activates the nearest, activate switches the
  editor; dirty dot reflects `Document::is_dirty`.
- **Commit:** `feat(workbench): Pane tab strip (open/close/activate, dirty indicator)`.

### Task 15 — Splits: recursive `SplitTree` `[REVIEW]`
- **Files:** `crates/workbench/src/split.rs`.
- A pure `SplitTree` (H/V recursive composition of `Pane`s; insert/close/split/focus as pure ops,
  proptested) + the gpui render edge. The same store handle can appear in multiple panes (shared buffer).
- **Tests:** proptest the pure split ops (split-then-close is identity where applicable; focus invariants);
  a gpui test: split a pane → the same file in two views over one buffer; an edit in one shows in both.
- **Review:** `[REVIEW]` — the split tree is the largest structural piece + the "two views, one buffer" gate.
- **Commit:** `feat(workbench): recursive split-pane tree (shared buffer, two views)`.

### Task 16 — `Workbench` root: activity-bar + panel-host + keymap + Panel seam
- **Files:** `crates/workbench/src/{workbench.rs, panel.rs, keymap.rs}`.
- The root view composing the activity-bar + the panel-host sidebar (explorer now; search seam),
  the pane/split area, and `default_keymap()` (D10). A minimal `Panel` trait + built-in registry seam.
- **Tests (gpui state):** toggling the explorer panel open/close + focus; the keymap dispatches the
  explorer-toggle + Cmd-S save + open-file.
- **Commit:** `feat(workbench): root view — activity bar, panel host, keymap, Panel seam`.

## Workstream D — bin + integration + docs

### Task 17 — Bin: mount the `Workbench` over a `LocalFs` `Workspace`
- **Files:** `crates/lini/src/main.rs`, `crates/lini/AGENTS.md`, `crates/lini/Cargo.toml`.
- Replace `initial_document`/the bare `EditorView` mount: a folder CLI arg (or open-folder) → a
  `LocalFs`-backed `Workspace` → mount the `Workbench`. Keep a single-file fallback. Add `lini-fs`/
  `lini-workbench` deps; update the charter.
- **Tests:** a smoke test that the workbench builds over a temp-dir workspace and renders headlessly.
- **Commit:** `feat(lini): boot the Workbench over a LocalFs workspace`.

### Task 18 — Integration harness (the DoD gate) `[REVIEW]`
- **Files:** `crates/workbench/tests/integration.rs` (or `crates/lini/tests/`).
- The umbrella flow headlessly: open-folder → open-file (into a tab, highlighted) → edit → split (same
  file, two views, one buffer) → save (dirty cleared). Assert STATE transitions, not pixels.
- **Review:** `[REVIEW]` — this is the Phase-4 definition-of-done gate (§7).
- **Commit:** `test(workbench): integration gate — open-folder→open→edit→split→save`.

### Task 19 — Docs/charter/CI reconciliation
- **Files:** the two new `AGENTS.md`, root `AGENTS.md` index, `docs/book/src/architecture.md`,
  `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` §10, `README.md`,
  `.github/workflows/ci.yml`, `xtask` coverage (`fs` joins `PURE_CRATES`).
- Reconcile the charters to the as-built API; add `fs`/`workbench` to the book layering diagram + mark
  §10 Phase 4 landed; add `lini-fs` to the ≥90% pure-coverage set; pin `notify`/`ignore` noted as a
  locked unit; bump README status.
- **Commit:** `docs(workbench): reconcile Phase-4 charters, book, CI`.

---

## Self-review (writing-plans checklist)
- **Spec coverage:** every spec decision D1–D14 maps to a task (D1→T1/T8, D2→T2-6, D3→T7/T9/T10, D4→T11,
  D5→T14/T15, D6→T5/T10/T13, D7→T4/T11, D8→T4/T5, D9→T2, D10→T8/T16, D11→T6/T10, D12→T2/T3, D13→T9, D14→T13).
- **Type consistency:** `FileSystemProvider`, `Workspace`, `NodeId`, `BufferStore`, `Pane`, `SplitTree`,
  `Document::{is_dirty,mark_saved}`, `flatten`, `diff` are named identically across tasks + the spec.
- **No placeholders:** each task has files, the key steps, the test intent, the gate, and a commit;
  code bodies are authored at dispatch (Phase-3 precedent), grounded in the spec's §3 signatures.
- **Independent review** on the load-bearing tasks: T4 (tree/flatten), T5 (watcher diff), T9 (buffer
  dedup), T11 (explorer virtualization), T13 (mutation↔watcher dedup), T15 (split tree), T18 (DoD gate).

## Open items to settle during execution (from the scout)
Debounce window (~50–100 ms); the precise `MAX_OPEN_BYTES` const; trash-vs-hard-delete on non-macOS;
the exact `FileRead::Chunked` reader shape; whether the `Panel` seam needs a command id now or a bare
toggle suffices. None block the task sequence; each is a small in-task decision.

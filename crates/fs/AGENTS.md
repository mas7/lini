# `lini-fs` — Charter (AGENTS.md)

## Purpose

`lini-fs` (L1) is the filesystem seam for the Lini IDE. It owns: a `FileSystemProvider` trait (the
ONLY abstraction over disk I/O — every disk touch goes through this seam); a `LocalFs` adapter
(`std::fs` + `notify` watcher + `ignore` gitignore walk); an `InMemoryFs` (seeded in-memory map for
headless tests); a **pure, gpui-free** lazy tree model (`Workspace` / `TreeNode` / `NodeId`-interned
identity) with gitignore-aware filtering, dirs-first sort, `flatten(tree, expanded) -> Vec<VisibleRow>`,
`diff(tree, debounced_events) -> (tree, row_delta)`; a `notify`-backed watcher that runs on its own
OS thread and delivers cancel-on-drop `WatchStream` events.

It deals in **paths / bytes / metadata / watch-events only**. It does NOT own: rendering; GPUI
entities or scheduling; `text::Buffer` construction (buffer construction happens at L4/L5 in the
workbench); user-visible UI state; the debounce timer (that is wired in `lini-workbench`). The pure
tree model is deterministic given a provider; no unseeded clock or random is used.

## Public API contract

Planned surface — items land in Tasks 2–6 (see the Phase-4 implementation plan). All items marked
`(planned)` are not yet in `src/`.

**Error type**
- `FsError` (`thiserror` enum) — typed errors for every IO failure; the provider never panics on
  filesystem errors.

**Entry / metadata types**
- `DirEntry { name: String, kind: FileKind }` — one directory listing row.
- `FileKind::{File, Dir}` — entry discriminant.
- `Metadata { len: u64, mtime: SystemTime, kind: FileKind }`.
- `FileRead::{Text(String), Chunked(..)}` — small files as text, files above `MAX_OPEN_BYTES` as a
  chunked/streamed reader (spec D12). `MAX_OPEN_BYTES` is a named `const`.
- `LineEnding::{Lf, Crlf}` — captured at read, round-tripped on write (spec D11).

**`FileSystemProvider` trait** (object-safe where feasible; the only disk seam)
- `read_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError>` — one level; lazy.
- `read(&self, path: &Path) -> Result<FileRead, FsError>` — small-text or chunked (D12).
- `write(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError>` — atomic (temp-file + rename, D11).
- `create_file(&self, path: &Path) -> Result<(), FsError>`.
- `create_dir(&self, path: &Path) -> Result<(), FsError>`.
- `rename(&self, from: &Path, to: &Path) -> Result<(), FsError>`.
- `remove(&self, path: &Path) -> Result<(), FsError>` — move-to-trash on macOS where available
  (spec D11); otherwise hard-delete behind a behaviour flag.
- `metadata(&self, path: &Path) -> Result<Metadata, FsError>`.
- `watch(&self, root: &Path) -> Result<WatchStream, FsError>` — off-thread, cancel-on-drop (D6).

**Watcher**
- `WatchStream` — a `Receiver` of `Vec<WatchEvent>`; dropped to cancel the watcher.
- `WatchEvent { path: PathBuf, kind: WatchKind }`.
- `WatchKind::{Create, Modify, Remove, Rename { from, to }}`.

**Pure tree model** (gpui-free)
- `NodeId` — a stable interned identifier; persists across renames/moves (spec D8).
- `TreeNode` — a node in the lazy tree (name, kind, children-loaded flag, `NodeId`).
- `Workspace { root: PathBuf, provider: Arc<dyn FileSystemProvider> }` — single-root (spec D9).
- `flatten(tree: &Tree, expanded: &HashSet<NodeId>) -> Vec<VisibleRow>` — pure projection; O(visible
  rows) after the first walk (spec D7).
- `VisibleRow { node_id: NodeId, depth: u32, name: String, kind: FileKind }`.
- `diff(tree: Tree, events: &[WatchEvent]) -> (Tree, RowDelta)` — pure function; keyed by stable
  `NodeId`; produces a minimal correct row delta (spec D6/D7/D8).
- `RowDelta` — the set of insertions/removals applied to the flattened view.
- **Provider-backed mutation methods** on `Workspace` — each calls the provider then reflects via
  `apply_events`; the OS-watcher echo is deduped by `apply_events` idempotency (no separate
  suppression mechanism):
  - `create_file(parent: NodeId, name: &str) -> Result<Option<NodeId>, FsError>`
  - `create_dir(parent: NodeId, name: &str) -> Result<Option<NodeId>, FsError>`
  - `rename(id: NodeId, new_name: &str) -> Result<(), FsError>`
  - `remove(id: NodeId) -> Result<(), FsError>` (OS trash on `LocalFs`; recoverable)

**Adapters**
- `LocalFs` — implements `FileSystemProvider` over `std::fs` + `notify` + `ignore`.
- `InMemoryFs` — implements `FileSystemProvider` over a seeded in-memory map; used in tests and the
  pure-diff proptest oracle.

## Allowed dependencies

- `lini-core` (L0 — `StyleId`, `Point`; internal)
- `notify` (watcher — pinned in `[workspace.dependencies]`)
- `ignore` (gitignore-aware directory walk — pinned in `[workspace.dependencies]`)
- `thiserror` (error derives — pinned in `[workspace.dependencies]`)
- dev: `proptest`, `tempfile`

Explicitly **no** `gpui`, **no** `lini-text` (sibling L1 — a sideways edge is disallowed by the
layering law), **no** `lini-syntax`, **no** `lini-config`, **no** `lini-editor`, **no** `lini-workbench`.

## Invariants

- **gpui-free and headless-unit-testable.** This crate has zero gpui imports; every public function
  can be exercised from a plain `#[test]` with no GPU or window system.
- **`FileSystemProvider` is the only disk seam.** No code in this crate calls `std::fs` directly
  outside `LocalFs`. Tests use `InMemoryFs`; production uses `LocalFs`.
- **No panic on filesystem errors.** Every IO error maps to a typed `FsError` variant. `anyhow` is
  used only at the binary edge (`lini` bin); this library never uses it.
- **Deterministic pure model.** `flatten` and `diff` are pure functions of their inputs. They import
  no clock, no thread-id, no random. Given the same provider state they produce the same output.
- **Cancel-on-drop watcher.** `WatchStream` cancels the underlying `notify` watcher when dropped.
  No background thread outlives its owner.
- **Atomic writes.** `write` uses a temp-file + rename pattern; a crash mid-write leaves the
  original file untouched.
- **`notify` + `ignore` are pinned as one locked unit.** Never float them via `cargo update` without
  re-validating the watcher and ignore-walk behaviour.

## Patterns

- **Trait + adapter split inside one crate.** The `FileSystemProvider` trait abstracts disk I/O; all
  business logic (tree, ignore, sort, flatten, diff) is tested against `InMemoryFs`, not `LocalFs`.
  `LocalFs` tests use `tempfile` fixtures.
- **NodeId interning.** `NodeId` is a newtype over a `u32` index into a slab. A rename/move updates
  the slab mapping without changing the `NodeId`, preserving expanded/selection state in the explorer.
- **Pure diff.** `diff(tree, events)` takes ownership of the tree, applies the event sequence, and
  returns the updated tree + a `RowDelta`. The caller (`lini-workbench`) applies the delta to the
  GPUI entity on the UI thread; this function does not touch GPUI.
- **Lazy children.** `TreeNode` starts with `children_loaded: false`; children are populated by
  calling the provider's `read_dir` exactly once per node, on first expand. Subsequent expands reuse
  the cached children (invalidated only by a watcher `diff` that touches that subtree).
- **Error mapping.** Every `std::io::Error` is mapped to a named `FsError` variant immediately at
  the call site in `LocalFs`. No raw `io::Error` escapes the adapter.

## Anti-patterns

- Do NOT import `gpui`, `lini-text`, `lini-syntax`, `lini-config`, or `lini-editor` — this crate is
  at L1 and must remain headless.
- Do NOT call `std::fs` directly outside `local.rs` / `LocalFs`. All disk access is mediated by the
  `FileSystemProvider` trait.
- Do NOT use `unwrap()` or `expect()` in non-test code except on a documented invariant (comment why).
- Do NOT slurp a file into a `String` above `MAX_OPEN_BYTES` — use the `Chunked` path (spec D12).
- Do NOT mutate UI state off-thread. The watcher runs on its OS thread and delivers events through a
  channel; the UI thread applies `diff` via `lini-workbench`. This crate never touches GPUI entities.
- Do NOT add `anyhow` as a regular dependency — `thiserror` typed enums only; `anyhow` belongs at
  the binary edge.
- Do NOT add a sideways L1 dependency (`lini-text`, `lini-config`) — the layering law forbids
  same-layer edges that are not in `CRATE_DEPS`.

## How to extend

- Adding a new provider backend (e.g. remote/virtual fs): implement `FileSystemProvider` for the new
  type; no changes to the tree model or `flatten`/`diff` are needed.
- Adding a new `WatchKind`: add the variant, update `diff`, add a proptest case for it.
- Changing the `flatten` sort order or ignore rules: the sort + ignore logic lives in `tree.rs`;
  update the proptests that assert determinism.
- See `docs/workflows/add-a-crate.md` for cross-cutting governance when extending this crate.

## Tests

- **`InMemoryFs` round-trips** (`src/memory.rs`): `write → read`, `create → read_dir`, `rename`,
  `remove`; error cases (missing path → typed `FsError`, never panic).
- **`LocalFs` temp-dir fixtures** (`src/local.rs`): create files/dirs, assert listing/read/metadata;
  a file above `MAX_OPEN_BYTES` exercises the `Chunked` path; a permission/missing-file error returns
  a typed `FsError`.
- **Gitignore cases** (`src/tree.rs`): a `.gitignore` excluding `*.log` hides the matched entries
  from `flatten`; nested ignore files compose correctly.
- **`flatten` proptests** (`src/tree.rs`): expand-then-collapse is identity; `flatten` yields exactly
  the visible (expanded-ancestor) rows in sorted (dirs-first, case-insensitive) order; ignore rules
  exclude matched paths; `VisibleRow` indices are in-range.
- **`diff` proptests** (`src/watch.rs`): applying a random sequence of `WatchEvent`s then `diff`
  equals a full re-walk + `flatten` against the `InMemoryFs` oracle; rename preserves `NodeId` /
  expanded state.
- **Watcher integration** (`tests/`): a real `LocalFs::watch` on a `tempfile` directory receives an
  event when a file is created/modified/removed.
- **Workspace mutation + dedup proofs** (`src/tree.rs`): `create_file`/`create_dir`/`rename`/`remove`
  insert/move/delete exactly one node; feeding the OS-watcher echo (and the alternate
  `[Removed{from}, Created{to}]` shape for rename) leaves the count unchanged; an external
  `Created` event for a path no op touched still merges into the tree.
- **Coverage target: ≥90% line coverage** — `lini-fs` joins the `PURE_CRATES` set in the CI
  coverage gate. No unseeded clock or random is used in any test.

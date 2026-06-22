# `lini-fs` — Charter (AGENTS.md)

## Purpose

`lini-fs` (L1) is the filesystem seam for the Lini IDE. It owns: a `FileSystemProvider` trait (the
ONLY abstraction over disk I/O — every disk touch goes through this seam); a `LocalFs` adapter
(`std::fs` + `notify` watcher + `ignore` gitignore walk); an `InMemoryFs` (seeded in-memory map for
headless tests); a **pure, gpui-free** lazy tree model (`Workspace` / `Node` / `NodeId`-interned
identity) with gitignore-aware filtering, dirs-first sort, `Workspace::flatten(&self) -> Vec<VisibleRow>`,
`Workspace::apply_events(&mut self, events: &[WatchEvent]) -> RowDelta`; a `notify`-backed watcher
that runs on its own OS thread and delivers cancel-on-drop `WatchStream` events.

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
- `FileRead::{Text(String), Large { size: u64 }}` — small files as text, files above `MAX_OPEN_BYTES`
  as `Large { size }` (a placeholder shape; the real chunked reader is deferred to Task 3). `MAX_OPEN_BYTES` is a named `const`.
- `LineEnding::{Lf, CrLf}` — captured at read, round-tripped on write (spec D11).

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
- `WatchStream` — a `Receiver` of `WatchEvent`; dropped to cancel the watcher.
- `WatchEvent { path: PathBuf, kind: WatchKind }`.
- `WatchKind::{Created, Modified, Removed, Renamed { from: PathBuf, to: PathBuf }}`.

**Pure tree model** (gpui-free)
- `NodeId` — a stable interned identifier; persists across renames/moves (spec D8).
- `Node` — an arena entry `{ id: NodeId, parent: Option<NodeId>, name: String, kind: FileKind, path: PathBuf, children: Children }`. The `children` field is **private**; callers access tree structure through `Workspace` methods.
- `Children` — an enum: `Loaded(Vec<NodeId>)` (dir has been read and cached) or `Unloaded` (not yet read). Exposed as a public type but mutated only by `expand`/`apply_events`.
- `Workspace` — single-root tree (spec D9); opened via `Workspace::open(root_path: PathBuf, provider: Arc<dyn FileSystemProvider>, ignore: Box<dyn IgnoreMatcher>) -> Self`.
  - The `expanded` set is **private**. Read it via `Workspace::is_expanded(id: NodeId) -> bool`; mutate via `expand`/`collapse`/`toggle`.
- `Workspace::flatten(&self) -> Vec<VisibleRow>` — method on `Workspace`; O(visible rows) walk (spec D7).
- `VisibleRow { id: NodeId, depth: u32, name: String, kind: FileKind, expanded: bool }`.
- `Workspace::apply_events(&mut self, events: &[WatchEvent]) -> RowDelta` — applies a batch of watch events in-place; keyed by stable `NodeId`; pure given tree state + events (spec D6/D7/D8). There is no free `diff` function and no separate `src/watch.rs` file; this method lives in `src/tree.rs`.
- `RowDelta { changed: bool }` — a coarse signal: `changed = true` means the tree changed structurally; callers should re-invoke `flatten` to rebuild their display list.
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
- **Deterministic pure model.** `Workspace::flatten` and `Workspace::apply_events` are deterministic
  given their inputs. They import no clock, no thread-id, no random. Given the same provider state
  and event sequence they produce the same output.
- **Cancel-on-drop watcher.** `WatchStream` cancels the underlying `notify` watcher when dropped.
  No background thread outlives its owner.
- **Atomic writes.** `write` uses a temp-file + rename pattern; a crash mid-write leaves the
  original file untouched.
- **`notify` + `ignore` are pinned as one locked unit.** Never float them via `cargo update` without
  re-validating the watcher and ignore-walk behaviour.

## Patterns

- **Trait + adapter split inside one crate.** The `FileSystemProvider` trait abstracts disk I/O; all
  business logic (tree, ignore, sort, `flatten`, `apply_events`) is tested against `InMemoryFs`, not `LocalFs`.
  `LocalFs` tests use `tempfile` fixtures.
- **NodeId interning.** `NodeId` is a newtype over a `u32` index into a slab. A rename/move updates
  the slab mapping without changing the `NodeId`, preserving expanded/selection state in the explorer.
- **Pure diff.** `Workspace::apply_events(&mut self, events)` applies a watch-event batch in-place
  and returns a `RowDelta { changed: bool }`. The caller (`lini-workbench`) re-invokes `flatten`
  when `changed` is `true` and applies the new rows to the GPUI entity on the UI thread; this
  method does not touch GPUI.
- **Lazy children.** `Node` starts with `children: Children::Unloaded`; children are populated by
  calling the provider's `read_dir` exactly once per node, on first expand. Subsequent expands reuse
  the cached `Children::Loaded` list (invalidated only by `apply_events` removing or adding nodes
  in that subtree).
- **Error mapping.** Every `std::io::Error` is mapped to a named `FsError` variant immediately at
  the call site in `LocalFs`. No raw `io::Error` escapes the adapter.

## Anti-patterns

- Do NOT import `gpui`, `lini-text`, `lini-syntax`, `lini-config`, or `lini-editor` — this crate is
  at L1 and must remain headless.
- Do NOT call `std::fs` directly outside `local.rs` / `LocalFs`. All disk access is mediated by the
  `FileSystemProvider` trait.
- Do NOT use `unwrap()` or `expect()` in non-test code except on a documented invariant (comment why).
- Do NOT slurp a file into a `String` above `MAX_OPEN_BYTES` — return `FileRead::Large { size }` (spec D12).
- Do NOT mutate UI state off-thread. The watcher runs on its OS thread and delivers events through a
  channel; the UI thread applies `apply_events` results via `lini-workbench`. This crate never touches GPUI entities.
- Do NOT add `anyhow` as a regular dependency — `thiserror` typed enums only; `anyhow` belongs at
  the binary edge.
- Do NOT add a sideways L1 dependency (`lini-text`, `lini-config`) — the layering law forbids
  same-layer edges that are not in `CRATE_DEPS`.

## How to extend

- Adding a new provider backend (e.g. remote/virtual fs): implement `FileSystemProvider` for the new
  type; no changes to the tree model or `flatten`/`apply_events` are needed.
- Adding a new `WatchKind`: add the variant, update `Workspace::apply_events`, add a proptest case for it.
- Changing the `flatten` sort order or ignore rules: the sort + ignore logic lives in `tree.rs`;
  update the proptests that assert determinism.
- See `docs/workflows/add-a-crate.md` for cross-cutting governance when extending this crate.

## Tests

- **`InMemoryFs` round-trips** (`src/memory.rs`): `write → read`, `create → read_dir`, `rename`,
  `remove`; error cases (missing path → typed `FsError`, never panic).
- **`LocalFs` temp-dir fixtures** (`src/local.rs`): create files/dirs, assert listing/read/metadata;
  a file above `MAX_OPEN_BYTES` exercises the `Large` path; a permission/missing-file error returns
  a typed `FsError`.
- **Gitignore cases** (`src/tree.rs`): a `.gitignore` excluding `*.log` hides the matched entries
  from `flatten`; nested ignore files compose correctly.
- **`flatten` proptests** (`src/tree.rs`): expand-then-collapse is identity; `flatten` yields exactly
  the visible (expanded-ancestor) rows in sorted (dirs-first, case-insensitive) order; ignore rules
  exclude matched paths; `VisibleRow` indices are in-range.
- **`apply_events` proptests** (`src/tree.rs`): applying a random sequence of `WatchEvent`s then
  `apply_events` equals a full re-walk + `flatten` against the `InMemoryFs` oracle; rename preserves
  `NodeId` / expanded state.
- **Watcher integration** (`tests/`): a real `LocalFs::watch` on a `tempfile` directory receives an
  event when a file is created/modified/removed.
- **Workspace mutation + dedup proofs** (`src/tree.rs`): `create_file`/`create_dir`/`rename`/`remove`
  insert/move/delete exactly one node; feeding the OS-watcher echo (and the alternate
  `[Removed{from}, Created{to}]` shape for rename) leaves the count unchanged; an external
  `Created` event for a path no op touched still merges into the tree.
- **Coverage target: ≥90% line coverage** — `lini-fs` joins the `PURE_CRATES` set in the CI
  coverage gate. No unseeded clock or random is used in any test.

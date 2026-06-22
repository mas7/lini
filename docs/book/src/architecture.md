# Architecture

Lini is a Cargo workspace whose layers are compiler-enforced (an upward import does not compile):

- **core** (L0) — base types, errors, position units, latency instrumentation (pure value types — `DurationNanos`/`LatencyHistogram`; landed in Phase 1.5).
- **text / fs / config** (L1) — rope `Buffer` + `Transaction`/`ChangeSet`/`Snapshot`/`Selection`/undo; filesystem provider; layered config. `config` provides `Theme` (scope→`StyleId` resolution, `ResolvedStyle`/`Rgba`) and the bundled `default_dark_theme()`. `fs` (Phase 4, shipped) is a **pure trait + effectful adapter** split (spec D2): the object-safe `FileSystemProvider` trait, an `InMemoryFs` (tests) and `LocalFs` (`std::fs` + `notify` watcher + `trash`), plus a pure tree model — arena `Workspace`, `flatten()` → `VisibleRow`s, and an idempotent `apply_events` diff (oracle-proptested: incremental == full rewalk) that also dedups the explorer's own watcher echoes. `notify`/`ignore`/`trash` are pinned as one locked unit (see the workspace `Cargo.toml`).
- **syntax / search / commands** (L2) — Tree-sitter highlighting (Phase 3, shipped); ripgrep + fuzzy search; command registry. `syntax` owns the language registry (12 `LanguageId` variants, 11 grammar crates), incremental `reparse`, viewport-bounded `highlight`, `HighlightMap`, and `TokenCache`; it is theme-agnostic. `EditorSyntax` (scheduling + shaping seam) lives in `editor`, not here. (`search`/`commands` are **reserved** — Phase 5.)
- **extension** (L3) — contribution registry + WASM (wasmtime/WIT) sandbox. (**Reserved** — Phase 6.)
- **editor** (L4) — the custom GPU editor surface (Phase 2+3, shipped). A custom GPUI `Element` that
  renders one `text::Buffer` (held as `Document`) with strict viewport virtualization (O(visible
  rows) per frame), cursor, multi-range selection, keyboard editing, scroll, and multi-run syntax
  highlighting. The **State/View seam**: all layout math lives in the pure `projection` module (no
  GPUI import); the element converts `f32` ↔ `gpui::Pixels` at the boundary. Pinned to gpui rev
  `f99df1a1`. Depends on `lini-syntax` (L2) + `lini-config` (L1) (D6: the editor renders themed,
  highlighted text; `config → editor` is a permitted upward arrow within the layering law).
- **workbench** (L5) — the IDE chrome and panel system (Phase 4, shipped). The `Workbench` root
  view composes a file-explorer sidebar over a custom virtualizing tree `Element` (O(visible) rows,
  like the editor), a recursive `SplitView` of `Pane`s (tab strips + editor surfaces), and a shared
  `BufferStore` (one `Entity<Document>` per canonical path — so splitting a pane yields two views
  over one buffer). It wires explorer→pane via a stored event subscription, composes the
  `default_keymap` (editor + explorer + pane + workbench bindings), saves off-thread (Cmd-S, fsync
  off the frame thread), and runs a live filesystem-watcher pump that reconciles external changes
  through the same idempotent `apply_events`.
- **lini** (L6) — the thin binary entry point (Phase 2; rewired in Phase 4). Boots the GPUI
  application, binds the composed keymap, and mounts the `Workbench` over a `LocalFs`-backed
  workspace resolved from a folder/file CLI arg (single-file fallback opens the file in a pane).
  Requires full Xcode (Metal shader compilers) or `--features lini-editor/runtime_shaders` for a
  non-Xcode build.

Each crate's invariants live in its `crates/<name>/AGENTS.md`. See the spec for the full design.

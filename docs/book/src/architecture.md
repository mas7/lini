# Architecture

Lini is a Cargo workspace whose layers are compiler-enforced (an upward import does not compile):

- **core** (L0) — base types, errors, position units, latency instrumentation (pure value types — `DurationNanos`/`LatencyHistogram`; landed in Phase 1.5).
- **text / fs / config** (L1) — rope `Buffer` + `Transaction`/`ChangeSet`/`Snapshot`/`Selection`/undo; filesystem provider; layered config.
- **syntax / search / commands** (L2) — Tree-sitter highlighting; ripgrep + fuzzy search; command registry.
- **extension** (L3) — contribution registry + WASM (wasmtime/WIT) sandbox.
- **editor** (L4) — the custom GPU editor surface (Phase 2, shipped). A custom GPUI `Element` that
  renders one `text::Buffer` (held as `Document`) with strict viewport virtualization (O(visible
  rows) per frame), cursor, multi-range selection, keyboard editing, and scroll. The **State/View
  seam**: all layout math lives in the pure `projection` module (no GPUI import); the element
  converts `f32` ↔ `gpui::Pixels` at the boundary. Pinned to gpui rev `f99df1a1`.
- **workbench** (L5) — the IDE chrome and panel system (Phase 4+, not yet started).
- **lini** (L6) — the thin binary entry point (Phase 2, shipped). Boots the GPUI application, opens
  an editor window, and mounts an `EditorView` over one `Document`. Requires full Xcode (Metal
  shader compilers) or `--features lini-editor/runtime_shaders` for a non-Xcode build.

Each crate's invariants live in its `crates/<name>/AGENTS.md`. See the spec for the full design.

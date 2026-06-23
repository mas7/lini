# Architecture

Lini is a Cargo workspace whose layers are compiler-enforced (an upward import does not compile):

- **core** (L0) — base types, errors, position units, latency instrumentation (pure value types — `DurationNanos`/`LatencyHistogram`; landed in Phase 1.5).
- **text / fs / config** (L1) — rope `Buffer` + `Transaction`/`ChangeSet`/`Snapshot`/`Selection`/undo; filesystem provider; layered config. `config` (Phase 5, full layered loader shipped) provides `Config::load` (deep-merge bundled defaults → user → workspace TOML with friendly non-fatal validation), a `ConfigWatcher` hot-reload watcher (debounced, cancel-on-drop, pure `coalesce` core), a multi-theme registry (`ThemeSet`) with bundled dark and light ("Daylight") themes, `Config::user_keymap_toml()` resolving the `KeymapSelector`, and the full `Theme`/`ResolvedStyle`/`Rgba` scope→`StyleId` model. `fs` (Phase 4, shipped) is a **pure trait + effectful adapter** split (spec D2): the object-safe `FileSystemProvider` trait, an `InMemoryFs` (tests) and `LocalFs` (`std::fs` + `notify` watcher + `trash`), plus a pure tree model — arena `Workspace`, `flatten()` → `VisibleRow`s, and an idempotent `apply_events` diff (oracle-proptested: incremental == full rewalk) that also dedups the explorer's own watcher echoes. `notify`/`ignore`/`trash` are pinned as one locked unit (see the workspace `Cargo.toml`).
- **syntax / search / commands** (L2) — Tree-sitter highlighting (Phase 3, shipped); ripgrep + fuzzy search engine (Phase 5, shipped); command registry + data-driven keymap (Phase 5, shipped). `syntax` owns the language registry (12 `LanguageId` variants, 11 grammar crates), incremental `reparse`, viewport-bounded `highlight`, `HighlightMap`, `TokenCache`, and document-symbol extraction via `tags.scm` queries (7 grammars; TypeScript/TSX use a vendored augmented query); it is theme-agnostic. `EditorSyntax` (scheduling + shaping seam) lives in `editor`, not here. `search` provides a ripgrep-native `ContentSearch` (gitignore-aware, epoch-superseded, batch-streaming) and a pure `nucleo`-backed `FuzzyMatcher` + `file_candidates` enumeration over the loaded `Workspace` tree. `commands` provides a `CommandRegistry` (metadata only — no closures), a `WhenClause` evaluator over a `ContextKeys` snapshot, and a layered data-driven `Keymap` (TOML, last-layer-wins) with a bundled default that replaces every hardcoded Phase-4 binding.
- **extension** (L3) — contribution registry + WASM (wasmtime/WIT) sandbox. (**Reserved** — Phase 6.)
- **editor** (L4) — the custom GPU editor surface (Phase 2+3, shipped). A custom GPUI `Element` that
  renders one `text::Buffer` (held as `Document`) with strict viewport virtualization (O(visible
  rows) per frame), cursor, multi-range selection, keyboard editing, scroll, and multi-run syntax
  highlighting. The **State/View seam**: all layout math lives in the pure `projection` module (no
  GPUI import); the element converts `f32` ↔ `gpui::Pixels` at the boundary. Pinned to gpui rev
  `f99df1a1`. Depends on `lini-syntax` (L2) + `lini-config` (L1) (D6: the editor renders themed,
  highlighted text; `config → editor` is a permitted upward arrow within the layering law).
- **workbench** (L5) — the IDE chrome and panel system (Phases 4–5, shipped). The `Workbench` root
  view composes a file-explorer sidebar over a custom virtualizing tree `Element` (O(visible) rows,
  like the editor), a recursive `SplitView` of `Pane`s (tab strips + editor surfaces), and a shared
  `BufferStore` (one `Entity<Document>` per canonical path — so splitting a pane yields two views
  over one buffer). Phase 5 adds: a streamed content-search panel (ripgrep, epoch-gated
  `results_realized` drain), a reusable `FuzzyOverlay` powering both Quick-Open ⌘P (files + symbols
  via tree-sitter `tags.scm`) and the command palette ⌘K (when-filtered, registered commands), a
  data-driven keymap replacing every hardcoded binding (`default_keymap_with_user` applies bundled
  default + optional user layer), `ContextKeys` updated by views on focus/selection change, and live
  theme + keymap reload via `apply_reloaded_config` driven by the `ConfigWatcher` pump.
- **lini** (L6) — the thin binary entry point (Phase 2; rewired in Phases 4–5). Boots the GPUI
  application, loads the layered config (`Config::load_from_dirs`), resolves the user keymap via
  `Config::user_keymap_toml()`, binds the composed keymap (`default_keymap_with_user`), mounts the
  `Workbench` over a `LocalFs`-backed workspace, applies the boot config immediately
  (`apply_reloaded_config`), and starts both the filesystem-watcher and config-watcher pumps for
  live reload. Workspace root is resolved from a folder/file CLI arg (single-file fallback opens
  the file in a pane). Requires full Xcode (Metal shader compilers) or
  `--features lini-editor/runtime_shaders` for a non-Xcode build.

Each crate's invariants live in its `crates/<name>/AGENTS.md`. See the spec for the full design.

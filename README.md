# Lini

Lini is a native, GPU-rendered, open-source IDE written in Rust — built as a reference masterpiece
for performance, structure, and extensibility.

> **Status:** Phases 0, 0.5, 1, 1.5, 2, 3, and **4** shipped — governance scaffold → `core`/`text`
> editor core → hardening → GPU shell → syntax highlighting → **workspace/explorer/files** (`fs` L1
> pure-trait + `LocalFs`/`notify`/`trash` adapter + oracle-proptested tree diff; `workbench` L5:
> virtualizing file explorer, recursive split panes with tabs, a shared buffer store — two views,
> one buffer — off-thread save, and a live filesystem watcher). Run it:
> `cargo run -p lini [folder|file]` (requires full Xcode, or build with
> `--features lini-editor/runtime_shaders` for a non-Xcode environment). v1 builds a fast editor,
> file explorer, and search with Tree-sitter highlighting, a command palette, a customizable keymap,
> themes/settings, and tabs/splits — macOS first. See the
> [design spec](docs/superpowers/specs/2026-06-20-lini-core-ide-design.md).

## Develop

```bash
cargo xtask check   # fast local pre-push check: fmt + clippy + test + preflight
cargo xtask book    # build the architecture book (requires mdbook)
```

CI additionally runs build, commit-lint, coverage, and the book.

## Contributing

Read the root [`AGENTS.md`](AGENTS.md) (the Constitution) **first** — it is the binding source of
truth, especially the Prime Directive. Common tasks have deterministic playbooks in
[`docs/workflows/`](docs/workflows/).

The original React/Vite design prototype is archived under
[`design-reference/`](design-reference/) as the visual/behavioral spec.

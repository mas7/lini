# Lini

Lini is a native, GPU-rendered, open-source IDE written in Rust — built as a reference masterpiece
for performance, structure, and extensibility.

> **Status:** Phases 0–6 shipped + Phase 5.1 review remediation landed — governance scaffold →
> `core`/`text` editor core → hardening → GPU shell → syntax highlighting → workspace/explorer/files
> → **search, commands, and customization** (`search` L2: ripgrep content engine + `nucleo` fuzzy
> matcher, gitignore-aware, epoch-superseded; `commands` L2: command registry + data-driven layered
> keymap + when-clauses, retiring every hardcoded binding; `config` L1: full layered loader +
> `ConfigWatcher` hot-reload + bundled light/dark themes; `workbench` surfaces: project-wide
> content-search panel, Quick-Open ⌘P over files + tree-sitter symbols, command palette ⌘K,
> user-overridable keymap, live theme/keymap reload). **Phase 5.1** (A− → fixes applied): both HIGH
> defects closed (`MAX_WHEN_DEPTH` recursion bound + `Arc`/borrow materialization probes eliminating
> UI-thread allocation breaches); `bytes_shaped` work probe + degraded long-line shaping; cold-start
> instrumentation; `editor::diag` logging facade; fs disk-seam name validation + keymap-path
> confinement; `compose`/`map_pos` + quick_open-epoch correctness fixes; reload collapsed to one
> `reconcile_config` path; in-crate DoD gate (7 tests, runs in `cargo xtask check`). **Phase 6**
> (extension host + chrome polish): a GPU-free `extension` (L3) crate —
> manifest/registry/activation/capability/limits/host — with a frozen `lini.wit@0.1.0`
> (compat-pinned), a default-deny capability `GrantSet`, and a wasmtime sandbox enforcing an
> epoch-interrupt deadline + linear-memory cap; built-ins (dark/light themes + the command set) are
> loaded *as* contributions through the registry with a zero-drift gate; the `word-count` example
> dogfoods the real pipeline (activate → read-text → set-status-item, `fs` denied) — proven via the
> headless `host_integration` test (built by `cargo xtask build-fixtures`), **not yet live-mounted in
> the running GUI**; `workbench` chrome adds a status bar (cursor/language + contributed items),
> buffer-local ⌘F find-in-file, and AccessKit roles + labels. Run it:
> `cargo run -p lini [folder|file]` (requires full Xcode, or build with
> `--features lini-editor/runtime_shaders` for a non-Xcode environment). v1 builds a fast editor,
> file explorer, and project-wide search with Tree-sitter highlighting, a command palette, a
> user-customizable data-driven keymap, live theme/keymap reload, tabs/splits, and a Quick-Open for
> files and symbols — macOS first. See the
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

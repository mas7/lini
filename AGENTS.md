# Lini — Constitution (AGENTS.md)

This is the top-level law for the Lini codebase. It binds every contributor, **especially AI
agents**. The design rationale lives in
[`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`](docs/superpowers/specs/2026-06-20-lini-core-ide-design.md).

## Prime Directive (read this first)

Before creating or modifying any file under `crates/<X>/`, you MUST read `crates/<X>/AGENTS.md`
and the relevant `docs/workflows/*.md`. If the crate's `AGENTS.md` is missing, or it contradicts
the task, or no workflow covers the task — **STOP**. Do not improvise, do not invent a pattern, do
not proceed. Surface the gap and ask. **Consistency outranks progress.**

If a required document does not exist, it is **created first** (see "Create-first", below) — a
governed artifact never exists without its doc.

## The layering law

Dependencies flow strictly downward; an upward import must not compile.

```
L0 core
L1 text · fs · config            -> core
L2 syntax -> core,text   search -> core,fs   commands -> core,config
L3 extension                     -> core, config, commands (+ narrow service traits)
L4 editor                        -> core, text, syntax, config, commands, gpui
L5 workbench                     -> core, all services, editor, extension, gpui
L6 lini (bin)                    -> workbench, editor, services
```

Only `editor`, `workbench`, and the binary may depend on GPUI. `text`, `syntax`, `search`,
`config` are GPU-free and headless-testable.

*Phase 3 (D6): `config` joins `editor`'s allowed set — the editor renders themed text; `StyleId` in
`core` keeps `syntax` theme-agnostic so there is no `syntax↔config` edge.*

*(Anchoring is offset-based, remapped through `ChangeSet`; a distinct `Anchor` type is deferred.)*

## Code rules

- **No magic values.** Behavioral literals are named `const`s (in the crate or `core`); visual/
  content values are config/tokens/data. Allowed bare: `0`, `1`, `-1`, `""`, array indices.
- **Errors.** Libraries return `Result` with `thiserror` enums; `anyhow` only at the binary edge.
  No `unwrap()`/`expect()` in non-test code except on a documented invariant (comment why).
- **Concurrency.** The text buffer is edited synchronously on the UI thread. All heavy work
  (parse, search, I/O, watching) runs off-thread against an immutable `Snapshot`; every task is
  cancel-on-drop. Never put async/RPC between the UI and the buffer.
- **State/View seam.** Durable, serializable state lives in pure crates; GPU-coupled ephemera live
  in view code and must be rebuildable from state.
- **Naming.** Crates `lini-<name>`; types `PascalCase`; functions/modules `snake_case`.

## Testing

- Pure crates (`core`, `text`, `syntax`, `search`, `config`, `commands`) keep **≥90%** coverage and
  are tested headlessly. Tests must be deterministic (no unseeded clock/random).
- Every `pub` item has rustdoc explaining the *why*.

## Commits

Conventional Commits, scope = crate name (e.g. `feat(text): add ChangeSet inversion`).
Types: `feat`, `fix`, `docs`, `style`, `refactor`, `test`, `chore`, `perf`, `ci`, `build`, `revert`.

## Documentation update policy (create-first + docs-follow-code)

- **Create-first:** creating a crate means authoring its `crates/<X>/AGENTS.md` *first* (see
  `docs/workflows/add-a-crate.md`). A task with no matching playbook means writing the playbook
  first (if it is a recurring pattern) or stopping (if it is a true one-off).
- **Docs follow code in the same change:** a child change that alters what a doc describes updates
  that doc in the same commit (public API → charter "Public API contract"; deps → "Allowed
  dependencies"; new invariant/pattern → the matching section; cross-cutting law → this file).
- Enforced now by `cargo xtask preflight` (charter existence + required sections + the layering
  dependency-graph guard + index reconciliation), the workspace lints (no-`unwrap`/`expect`,
  `missing_docs`), `commit-lint`, and the `>=90%` coverage gate (active over the `PURE_CRATES` set:
  `core`, `text`, `fs`, `config`, `syntax`, `search`, `commands` — see `xtask/src/coverage.rs`).
  Dependency public-API drift and the `docs-reviewed:` trailer remain deferred to Phase 1+.

## Index

### Crate index

- extension — crates/extension/AGENTS.md

- commands — crates/commands/AGENTS.md

- search — crates/search/AGENTS.md

- workbench — crates/workbench/AGENTS.md

- fs — crates/fs/AGENTS.md

- syntax — crates/syntax/AGENTS.md

- config — crates/config/AGENTS.md

- editor — crates/editor/AGENTS.md

- lini — crates/lini/AGENTS.md

- text — crates/text/AGENTS.md

- core — crates/core/AGENTS.md

<!-- preflight keeps this list in exact sync with crates/*. -->

### Workflow playbooks

- add-a-crate — docs/workflows/add-a-crate.md
- add-a-command — docs/workflows/add-a-command.md
- add-a-language — docs/workflows/add-a-language.md
- add-a-theme — docs/workflows/add-a-theme.md
- add-a-setting — docs/workflows/add-a-setting.md
- add-a-keybinding — docs/workflows/add-a-keybinding.md
- add-a-workbench-panel — docs/workflows/add-a-workbench-panel.md
- add-a-decoration-kind — docs/workflows/add-a-decoration-kind.md
- add-an-extension-contribution-point — docs/workflows/add-an-extension-contribution-point.md
- evolve-the-wit-contract — docs/workflows/evolve-the-wit-contract.md

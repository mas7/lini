# `lini:ext` WIT API Reference

The `lini:ext@0.1.0` WIT world is the sole stable surface between the Lini host and any WASM guest
extension. It is **frozen as of Phase 6** (spec §3.3): imports and exports in this file are
additive-only; removal or signature changes are breaking and are caught by
`crates/extension/tests/wit_compat.rs`. See the [`evolve-the-wit-contract`](../../workflows/evolve-the-wit-contract.md)
playbook before touching it.

## Frozen contract

```wit
{{#include ../../../crates/extension/wit/lini.wit}}
```

## Capability mapping

Each host import listed above is either capability-gated (the extension must declare the
capability in its manifest) or is available unconditionally (diagnostic / contributed surface).

| Import | Capability required |
|---|---|
| `log` | *(diagnostic — not capability-gated)* |
| `exec-command` | `commands` |
| `read-text` | `editor:read` |
| `read-selection` | `editor:read` |
| `apply-edit` | `editor:write` *(mediated transaction)* |
| `add-decoration` | `editor:write` |
| `read-file` | `fs:read:<glob>` *(path-checked)* |
| `set-status-item` | *(contributed surface — not gated)* |
| `notify` | *(not gated)* |

The host enforces capabilities via `guarded_*` dispatch methods in
`crates/extension/src/host.rs`; a guest calling a gated import without the capability in its
grant set receives an error return, never a panic.

# `lini-extension` — Charter (AGENTS.md)

## Purpose

`lini-extension` is the **headless extension host core** (L3, GPU-free). It owns the extension model
end-to-end *except* rendering and the live editor state:

- the `manifest.json` schema + **friendly, non-fatal validation** (per-field degrade, mirroring
  `lini-config`: a malformed field warns and drops, the rest still parse — it never panics);
- the **precedence-tiered contribution registry** (commands, keybindings, themes, languages,
  settings, status-bar items), deduplicated and ordered by precedence tier;
- **activation-event matching** + lazy-instantiation hooks (`onLanguage:*`, `onCommand:*`, …);
- the **default-deny capability/limits model** — an empty grant set permits nothing; resource
  ceilings (epoch deadline, guest memory cap) are enforced by the wasmtime sandbox;
- the **frozen `lini:ext@0.1.0` WIT world** (`wit/lini.wit`, frozen + compat-tested; additive-only
  evolution), and the wasmtime component-model host glue that drives capability-gated,
  epoch-interrupted, memory-capped guest calls;
- the narrow read-only host **service traits** (`HostEditor`, `HostWorkspace`, `HostStatusBar`,
  `HostNotify`) that `lini-workbench` implements over the live editor.

It does **NOT** render anything, does **NOT** touch GPUI, and does **NOT** own the live `Document`/
`Workspace` — it reaches them only through the service traits, which `workbench` implements. There is
no upward or sideways edge: this crate links only the lower layers `lini-core`, `lini-config`,
`lini-commands` plus external crates.

## Public API contract

The stable public surface lands incrementally across the Phase 6 workstreams (H2–H7 / S2–S8 / X);
this charter enumerates the **planned** re-exports so the contract is reviewed up front. Everything
not listed stays private.

- **Crate guard:** `CRATE_NAME: &str` — the package name (`"lini-extension"`), used by the
  governance smoke test and diagnostics. **(SHIPPED in this task.)**
- **Errors / warnings** (`error`): `ManifestError`, `ManifestWarning`, `RegistryError`, `HostError`,
  `CapabilityDenied`, `ContributionWarning`. Typed `thiserror` enums/struct; a malformed manifest, a
  denied capability, or a guest trap is a *value*, never an abort. `ContributionWarning`
  (`ThemeParse` / `CommandWhenParse`) mirrors `lini_config::ConfigWarning` for the
  populate-into-live-state bridge — a malformed theme is skipped + warned, a malformed command
  `when` degrades to always-available + warned; both non-fatal. **(Stub shipped this task; variants
  grow with H2/H4/H6 + B4/B5.)**
- **Manifest** (`manifest`): `Manifest`, `Contributions`, and the per-contribution descriptors;
  `Manifest::parse(&str) -> Result<(Manifest, Vec<ManifestWarning>), ManifestError>`.
- **Registry** (`registry`): `Registry`, `PrecedenceTier`. **(SHIPPED in H7; registration-order +
  `ingest_contributions` seam added in B3.)** Ingests manifests (`ingest(&Manifest, tier)`) or a bare
  `Contributions` block (`ingest_contributions(&str id, &Contributions, tier)` — the seam the
  built-ins use directly) and dedups colliding contribution keys by precedence TIER (`Fallback <
  Default < Extend < Override`): a strictly-higher tier wins, a strictly-lower ingest is a silent
  no-op, and a same-tier key collision is a fatal `RegistryError::DuplicateAtTier` (it names both
  colliding source extensions and the tier). The typed queries (`commands()`/`keybindings()`/
  `themes()`/`languages()`/`settings()`/`status_bar_items()`) return the winning contributions in
  **registration order** — the order each key was first ingested, NOT id-sorted — matching the
  Phase-5 `CommandRegistry`'s predictable-palette-order contract (so the B5 parity test holds). Each
  kind is a `BTreeMap` keyed by id (the keybinding key is the composite `key@command`) for O(log n)
  dedup, but every slot carries a monotonic insertion sequence that the queries sort by; an
  across-tier override replaces the value in place and keeps the key's original sequence (it does not
  jump to the end).
- **Built-in registry** (`builtins::registry`): `builtin_registry() -> Registry`,
  `BUILTIN_MANIFEST_ID: &str` (`"lini.builtins"`). **(SHIPPED in B3.)** The single startup seam: a
  `Registry` pre-loaded with the built-in themes (`builtins::themes`) + commands
  (`builtins::commands`) at `PrecedenceTier::Default`, so a user/workspace contribution at `Override`
  can replace one by key while a `Fallback` contribution can never shadow a built-in. Panic-free: the
  built-in set has no same-tier key collision, so the ingest is infallible by construction (the
  `Result` is matched, never `unwrap`/`expect`).
- **Populate bridge** (`builtins::populate`):
  `theme_set_from_contributions(&[ThemeContribution]) -> (ThemeSet, Vec<ContributionWarning>)`
  (re-exported at the crate root alongside `theme_contributions`). **(SHIPPED in B4.)** Builds a
  live `lini_config::ThemeSet` FROM theme contributions onto `ThemeSet::empty()`, re-serializing each
  scope to the TOML shape `lini_config::parse_theme` consumes (quoted scope keys so dotted names stay
  literal; modifier scopes use the `{ fg, … }` table form) and running it through that SAME parser —
  one parser, one warning shape across the contribution path and the user-`[themes]` path. A
  malformed scope is skipped with `ContributionWarning::ThemeParse`; total, never panics. The
  command half (`command_registry_from_contributions`) lands in B5.
- **Activation** (`activation`): `ActivationEvent`, `ActivationTrigger`, `ActivationSet`. **(SHIPPED
  in H4.)** Parses the manifest's raw `activation_events` (degrades on unknown/malformed, never
  panics) and matches a runtime trigger to the extensions it lazily activates (once-only); the
  wasmtime instantiation it gates lives in a later workstream task.
- **Capability** (`capability`): `Capability`, `GrantSet` (default-deny). **(SHIPPED in H5.)**
  `Capability::parse_all` is the seam from the manifest's raw `capabilities` (degrades on unknown,
  never panics); `GrantSet::check`/`check_fs_read` name the refused WIT `import` + needed capability
  in a `CapabilityDenied`. The default (empty) set permits nothing; `editor:write` subsumes a read
  use but `editor:read` never grants write; a wildcard `fs:read` glob is flagged via `has_wildcard`.
- **Limits** (`limits`): `StoreLimitsSpec`, `MAX_ACTIVATION_DEADLINE`, `MAX_GUEST_MEMORY_BYTES`.
  **(SHIPPED in H5.)** Pure, clock-free values; workstream S5 maps `StoreLimitsSpec` onto wasmtime's
  `StoreLimitsBuilder` + epoch deadline.
- **Host seam** (`host`): the service traits `HostEditor`, `HostWorkspace`, `HostStatusBar`,
  `HostNotify` (defined here, implemented in `workbench`), the host value types `HostRange`,
  `HostEdit`, `HostLevel`, the capability-gated `HostState` (its `guarded_*` methods enforce the
  default-deny `GrantSet` BEFORE any host resource is touched, plus the `limiter()` `ResourceLimiter`
  hook — a custom `CappedLimiter` that returns an `Err` carrying a marker on an over-cap
  `memory.grow` so the denial is classifiable host-side as `TrapKind::MemoryDenied`), and
  `build_engine()` (the hardened wasmtime `Engine`:
  epoch-interruption + component-model; async runs via the crate's `async` feature). **(Host CORE
  SHIPPED in S5.)** The thin wasmtime runtime — the `bindgen!` host bindings over `wit/lini.wit`
  (world struct `Extension`, world-import trait `ExtensionImports`, guest calls
  `call_activate`/`call_on_change`/`call_on_command`), `build_linker` (the `component::Linker`,
  wiring WASI preview-2 + the capability-gated `ExtensionImports for HostState` shims), and the
  `ExtensionHost`/`Instance`/`LoadedComponent` async lifecycle — **SHIPPED in the X integration task**,
  where the `word-count` wasm round-trip (activate → `read-text` → `set-status-item`) exercises and
  covers it. `read-file` returns the WIT `io-error::denied` **error arm** (not a trap) on a default-deny
  denial, recording the refused capability in a shared denial-audit log
  (`ExtensionHost::capability_denials`); every denial on an infallible import (`read-text` etc.) traps
  the instance instead. The epoch deadline is armed far out per store (a large *finite* delta +
  `epoch_deadline_trap`) so a normal call never spuriously trips it; `ExtensionHost::run_with_epoch_budget`
  (X8) drives a small per-store deadline + a **bounded** background `Engine::increment_epoch` ticker (the
  `Engine` is exposed clonable via `ExtensionHost::engine`), so a runaway guest is deterministically
  epoch-interrupted (`HostError::is_epoch_interrupt`) without ever hanging the host. The over-cap memory
  denial is `HostError::is_memory_denied`. Both are proven end-to-end by the `spin-and-grow` adversarial
  fixture in `tests/host_integration.rs`.

Each module currently ships a documented placeholder so the crate compiles; its owning workstream
task replaces the placeholder with the real surface and updates this section in the same change
(docs-follow-code).

## Allowed dependencies

Internal (workspace) crates — strictly lower-layer per the Constitution's L3 layering line
(`extension -> core, config, commands`):

- `lini-core` (L0) — shared primitives and error helpers.
- `lini-config` (L1) — the config/warning conventions the manifest validation mirrors; the
  `extension -> config` edge is reserved in the Constitution's L3 line.
- `lini-commands` (L2) — command/keybinding metadata the contribution registry feeds into.

External crates:

- `serde` (with `derive`) — typed deserialization of the `manifest.json` schema.
- `serde_json` — JSON parsing for `manifest.json`.
- `thiserror` — structured error enums (the library error convention).
- `wasmtime` + `wit-bindgen` + `wasmtime-wasi` — the component-model host runtime + guest-binding
  generator + WASI preview-2 host. **Pinned EXACT as ONE locked unit** in `[workspace.dependencies]`
  (`wasmtime = "=46.0.0"`, `wasmtime-wasi = "=46.0.0"` with `default-features = false, features =
  ["p2"]`, `wit-bindgen = "=0.58.0"`): they share the WIT/component-model ABI, so none floats
  independently via `cargo update`. `wasmtime-wasi` is required because the `wasm32-wasip2` guest
  component imports the `wasi:cli`/`wasi:io` instances (pulled in by the Rust std/panic runtime even
  though `word-count` only calls `lini:ext`), so the runtime linker must wire WASI to instantiate it;
  the guest is granted zero ambient authority (a sealed `WasiCtx`: no preopens, no inherited stdio).

Dev-only:

- `proptest` — oracle proptests for manifest parse/validate, registry dedup/precedence, the
  capability grant logic, and activation matching.
- `wit-parser` (pinned `=0.251.0`) — `tests/wit_compat.rs` re-parses `wit/lini.wit` to prove the
  frozen world stays loadable. Pinned to wasmtime 46.0.0's transitive `wit-parser` so the compat
  test uses the same parser as the host `bindgen!`; bump in lockstep with the wasmtime locked unit.

**Explicitly excluded (no upward or sideways edge):** `gpui` (any version), `lini-editor`,
`lini-workbench`, `lini-fs`, `lini-text`, `lini-syntax`, `lini-search`. This crate must remain pure
and headless; the only path to the live editor is the host service traits, implemented in
`workbench`.

## Invariants

1. **Never panics on malformed input.** A malformed `manifest.json` degrades to defaults plus a
   `ManifestWarning` (mirroring `lini_config::ConfigWarning`); only un-parseable JSON is a fatal
   `ManifestError`. No `unwrap()`/`expect()` outside `#[cfg(test)]` (the workspace `deny` lint).

2. **Capabilities are default-deny.** An empty `GrantSet` permits *nothing*; every capability-bearing
   host import is refused unless the manifest explicitly granted it. `editor:read` never implies
   `editor:write`. A wildcard `fs:read **` grant is surfaced loudly as a `GrantWarning`.

3. **Resource ceilings are enforced.** Guest instances run under an epoch deadline and a memory cap;
   exceeding either traps the guest (a `HostError`, never a host-process abort). The deadline is a
   *value* advanced manually in tests (clock-free), keeping the limit logic headless.

4. **The WIT world is frozen + additive-only.** `wit/lini.wit` defines `lini:ext@0.1.0`; a
   compatibility test pins it so it only ever evolves additively (see the WIT playbook). A bump of
   the `wasmtime`/`wit-bindgen` unit re-runs the compat + host/limit tests.

5. **Headless and clock-free.** All capability/limit/manifest/registry/activation logic is testable
   without GPUI, a display server, or a real clock. The thin wasmtime runtime glue is the only part
   that touches the sandbox, and it is covered by the X integration test.

6. **GPU-free, no upward edge.** This crate never links `gpui` and never depends on `editor`,
   `workbench`, `fs`, `text`, `syntax`, or `search`. The live editor is reached only through the
   host service traits, which `workbench` implements.

## Patterns

- **Per-key serde degrade.** Manifest parsing mirrors `Config::from_merged`: one bad field warns and
  drops, the rest deserialize. The parse returns `(Manifest, Vec<ManifestWarning>)`, never aborting
  on a recoverable field.
- **`thiserror` enums per concern.** Each failure domain (manifest, registry, host, capability) has
  its own typed enum/struct; errors are values, formatted for humans via `#[error(...)]`.
- **Default-deny grant check.** Every host import asks the `GrantSet` whether its required
  `Capability` was granted; the default (empty) answer is "no". The check names the missing
  capability so denials are diagnosable.
- **Service-trait seam.** The host never owns the editor: it calls `HostEditor`/`HostWorkspace`/
  `HostStatusBar`/`HostNotify`, defined here and implemented in `workbench` over the live
  `Document`/`Workspace`. Host calls are `async` so they run off the UI thread.
- **Built-ins as contributions (B1–B7 workstream).** The built-in themes and commands are
  re-expressed as registry contributions loaded at `PrecedenceTier::Default`, letting user/workspace
  `Override`-tier contributions replace individual entries by key. The seam has two halves:
  - *Sources* — `builtins::{theme_contributions, command_contributions}` return the built-in
    content as `&[ThemeContribution]` / `&[CommandContribution]`; `builtins::builtin_registry()`
    pre-loads them both into a `Registry` at `PrecedenceTier::Default` (the single startup
    call the binary makes at boot).
  - *Bridges* — `builtins::{theme_set_from_contributions, command_registry_from_contributions}`
    are one-way functions that build a live `lini_config::ThemeSet` /
    `lini_commands::CommandRegistry` from contributions, reusing `lini_config::parse_theme` and
    `lini_commands::WhenClause::parse` so the contribution path and the user-config path share one
    parser and one warning shape.
  - *Wiring* — the binary (not this crate) calls `builtin_registry()` at boot, runs the populate
    bridges, and injects the results into `Config`/`Workbench`. This crate provides the seam; it
    does not own the wiring.
  - *Warning surface* — `ContributionWarning` (`ThemeParse` / `CommandWhenParse`) is the
    friendly, non-fatal degrade surface for contribution bridge errors, mirroring
    `lini_config::ConfigWarning`. A malformed scope is skipped; a malformed `when` clause
    degrades to always-available; neither panics.
  - *Scope* — themes and commands are the v1 proof (per spec §3.2). Keymaps and languages are
    declared-loadable-as-contributions but NOT yet wired into live state and MUST NOT be wired
    until a future workstream task explicitly does so.

## Anti-patterns

- **Never call GPUI.** Not even under `#[cfg(test)]`. Rendering, scheduling, and dispatch live in
  `lini-workbench`.
- **Never `unwrap()`/`expect()` on guest or manifest input.** A malformed manifest or a guest trap is
  a typed value, never a panic. (The workspace `deny` lint enforces this outside tests.)
- **Never expose the view tree.** This crate has no `Document`/`Workspace`/view types; it only knows
  the host service traits.
- **Never take an upward or sideways edge.** No `gpui`, no `lini-editor`/`lini-workbench`/`lini-fs`/
  `lini-text`/`lini-syntax`/`lini-search`.
- **Never block.** Host calls are async (`async` trait methods); the wasmtime host drives them
  off the UI thread.
- **Never float the wasm unit independently.** `wasmtime` and `wit-bindgen` are pinned exact as one
  locked unit; bumping one without the other (or without re-running the compat/host tests) is
  forbidden.

## How to extend

- **Add the crate / general conventions:** [`docs/workflows/add-a-crate.md`](../../docs/workflows/add-a-crate.md).
- **Add an extension contribution point:**
  [`docs/workflows/add-an-extension-contribution-point.md`](../../docs/workflows/add-an-extension-contribution-point.md).
- **Evolve the WIT contract (additive-only):**
  [`docs/workflows/evolve-the-wit-contract.md`](../../docs/workflows/evolve-the-wit-contract.md).

## Tests

- **Headless ≥90% coverage** (the crate is in `PURE_CRATES`): manifest parse/validate, registry
  dedup/precedence, capability grant logic, and activation matching are each oracle-tested with
  independent oracles and proptests, all without GPUI or a display server.
- **The wasmtime integration test** (`tests/host_integration.rs`, workstream X) covers the thin
  runtime glue (instantiate → capability-gated host calls → epoch/memory limits), since the sandbox
  itself is not unit-coverable headlessly. It loads the real `word-count`/`spin-and-grow` components,
  so it requires `cargo xtask build-fixtures` first (CI builds them before the test step; run it
  on demand locally). Each test **self-skips** with a hint if the component `.wasm` is absent, so
  `cargo xtask check` stays green without a fixture build.
- **The WIT compatibility test** (workstream S6) pins `wit/lini.wit` v0 so the world evolves only
  additively.
- **The governance smoke test** (`tests/charter_layering.rs`, this task) asserts the crate links as
  an external dependency and exposes `CRATE_NAME`.
- All tests are deterministic (no unseeded clock/random) and run under `cargo xtask check`.

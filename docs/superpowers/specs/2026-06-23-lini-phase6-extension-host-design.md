# Lini Phase 6 — Extension Host, Status Bar, A11y & Polish (Design)

**Status:** approved-pending-review · **Date:** 2026-06-23 · **Umbrella:** master design §7 (extensibility), §10 Phase 6

**Goal:** Stand up the v1 extension machinery end-to-end — a headless contribution registry, a frozen
`lini.wit` v0 host contract, a wasmtime sandbox with a real capability/limits model, and one example
extension that flows through the *real* pipeline — plus the status bar, AccessKit a11y, the deferred
buffer-local find (⌘F), and a bounded fidelity-polish pass. This is the **last v1 phase**.

**Scope is fixed by master §7.7:** contribution registry + `manifest.json` format; built-ins loaded
*as* contributions; `lini.wit` v0 frozen; wasmtime host scaffolded with one example dev extension
end-to-end; capability model defined. Phase 6 adds the status bar, AccessKit roles, ⌘F, and polish.

---

## 1. Summary

Phase 5 deliberately built the seams this phase plugs into: commands are metadata-only contributions,
config is data, the keymap is data-driven, themes are a registry. Phase 6 makes "every built-in is
itself a contribution" real, and proves the *code*-extension path (WASM, off-thread, capability-gated)
with a single dogfood extension — **without** shipping a third-party marketplace (deferred to i3).

The hard architectural law (master §7, §11): **extensions supply data + async handlers, never markup;
the view tree is never exposed.** Code runs as wasmtime components, off the UI thread, host calls
async, capabilities default-deny, per-instance epoch-interruption + memory caps so a runaway guest can
never hang a keystroke or OOM the editor.

## 2. Decisions

Pre-settled by the umbrella (carried in, not re-litigated): WASM Component Model via wasmtime + WIT
(§2.8); manifest = JSON (§2.11); one semver'd `lini.wit` (§7.2); default-deny capabilities (§7.3);
declarative/mediated UI only (§7.6). The four phase-level forks below took the recommended defaults
on 2026-06-23 (adjust at the spec-review gate).

| # | Decision | Choice |
|---|----------|--------|
| **P6-D1** | Where the host lives | **New `extension` crate at L3 (GPU-free).** Deps `core, config, commands` + narrow read-only service traits for editor/workspace (no `gpui`, no upward edge). It owns the registry, manifest schema, `lini.wit` host, wasmtime runtime, capability model, activation. `workbench` (L5) renders the contributed surfaces and supplies the service-trait impls. Charter-first (`cargo xtask new-crate extension`). |
| **P6-D2** | `lini.wit` v0 surface | **A narrow-but-real vertical slice** (§3.3): host *imports* = `log`, `commands` (execute a registered command), `editor` (read-text, read-selection, **apply-edit as a transaction**, add-decoration), `workspace` (read-file, watch), `status-bar` (set-item), `notifications`. guest *exports* = `activate`, `on-command`, `on-change`. **Deferred to i2+:** set-selection, language services, quick-picks, web views. Enough to prove the *mediated* editor seam. |
| **P6-D3** | The example extension | **`word-count` in the status bar.** Activates `onLanguage:markdown`, reads buffer text via the host, contributes a status-bar item showing the live word count (updates on `on-change`), and is **denied** an undeclared `fs:write` to prove default-deny. Smallest thing exercising activation + a contributed surface + read capability + a denied capability. |
| **P6-D4** | Capability enforcement depth (v1) | **Enforce the safety-critical limits for real; scaffold the rest.** Real: per-instance **epoch-deadline interruption** (a runaway guest is interrupted within a bounded deadline) + **memory cap** (store limiter) + **default-deny capability gating** actually exercised (the example is denied `fs:write`). Scaffolded (typed + surfaced, not fully wired in v1): `net` origin allowlist and fuel accounting — one local example needs neither. |
| **P6-D5** | Phase-5 deferrals D12/D14 | **Pull in D12 (buffer-local ⌘F find-in-file)** — small, reuses `search`. **Defer D14 (settings/keybinding GUI) to i2** — a large UI surface, lower priority than standing up the host. |

## 3. Architecture

### 3.1 The `extension` crate (L3, headless)

Files (each one responsibility; all GPU-free, headless-testable, ≥90% coverage as a PURE_CRATE):

- `manifest.rs` — the JSON `manifest.json` schema (`serde`), parse + validate; typed `Contributions`
  (commands, keybindings, themes, languages/grammars, settings schema, status-bar items) +
  `ActivationEvent`s + requested `Capability`s. Friendly non-fatal validation (mirrors `config`'s
  `ConfigWarning`), never panics on a malformed manifest.
- `registry.rs` — the **contribution registry**: ingests manifests (built-in *and* future
  third-party), dedups by precedence tier (fallback/default/extend/override, §7.4 — names, not
  numeric weights), exposes typed queries (`commands()`, `themes()`, `status_bar_items()`, …). The
  Phase-5 `CommandRegistry`/`ThemeSet`/`Keymap` are **populated from** the registry.
- `wit/lini.wit` — the single versioned world (§3.3). `host.rs` — the wasmtime `Engine`/`Linker`,
  host-import implementations, one `Store` per instance, async host calls on the background executor.
- `capability.rs` — the `Capability` enum + default-deny grant checking; `GrantSet` derived from the
  manifest, surfaced for install-time review, wildcard grants flagged loudly.
- `activation.rs` — activation-event matching (`onCommand`/`onLanguage`/`onView`/`workspaceContains`)
  and **lazy** instantiation; data-only contributions (themes/keymaps/grammars) need no activation.
- `limits.rs` — epoch-deadline + memory-cap config (`StoreLimits`); the interruption deadline is a
  named const. `error.rs` — `thiserror` enums (`ManifestError`, `HostError`, `CapabilityDenied`).

The crate depends on editor/workspace only through **narrow read-only service traits** it defines
(e.g. `trait HostEditor { fn read_text(&self) -> String; fn apply_edit(&self, edits) -> Result<…>; }`),
implemented in `workbench` over the live `Document`/`Workspace`. This keeps `extension` GPU-free and
the editor seam mediated.

### 3.2 Contribution model & built-ins-as-contributions

An extension is a directory with `manifest.json` declaring what it `contributes` + `activationEvents`
+ requested `capabilities`. **Built-ins are contributions too (the dogfood):** Phase 6 re-expresses
the **bundled themes** and the **built-in command set** as registry contributions loaded at startup —
proving the pipeline — while the existing in-process implementations remain. The registry becomes the
single source of "what is contributed"; `ThemeSet`/`CommandRegistry` are filled from it. (Keymaps,
languages/grammars are *declared* loadable-as-contributions; themes + commands are the v1 proof to
keep the integration bounded.) Data-only contributions carry no code and need no sandbox.

### 3.3 `lini.wit` v0 (frozen this phase)

A representative sketch of the world (the plan freezes the exact `.wit`; additive evolution thereafter
per `evolve-the-wit-contract.md`):

```wit
package lini:ext@0.1.0;

interface types {
  record range { start: u32; end: u32; }       // byte offsets in the active buffer
  record edit  { range: range; text: string; } // applied as ONE transaction
  enum level { debug, info, warn, error }
  variant io-error { not-found, denied, other(string) }
}

world extension {
  use types.{ range, edit, level, io-error };

  // ---- host imports = capabilities the guest may call (default-deny per manifest) ----
  import log: func(lvl: level, msg: string);
  import exec-command: func(id: string);                              // cap: commands
  import read-text: func() -> string;                                // cap: editor:read
  import read-selection: func() -> range;                            // cap: editor:read
  import apply-edit: func(edits: list<edit>) -> result<_, string>;   // cap: editor:write (mediated txn)
  import add-decoration: func(r: range, kind: string);               // cap: editor:write (mediated)
  import read-file: func(path: string) -> result<list<u8>, io-error>;// cap: fs:read <glob>
  import set-status-item: func(id: string, text: string);            // contributed status-bar item
  import notify: func(lvl: level, msg: string);

  // ---- guest exports ----
  export activate: func();
  export on-command: func(id: string);
  export on-change: func();   // active document changed
}
```

Host imports are gated: calling an import whose capability was not granted returns `CapabilityDenied`
(for `result`-typed imports) or traps the instance (for infallible ones) — never reaches the host
resource. `apply-edit` is the *only* write path into the buffer and lands as a `text` transaction
through the existing undo/anchor machinery — never raw view access.

### 3.4 Sandbox & limits (P6-D4)

Each code extension is a wasmtime **component** in its own `Store`, instantiated **on activation**, run
on `cx.background_executor()` with async host calls. Two limits are enforced for real and pinned by
deterministic tests:

- **Epoch interruption** — the engine's epoch is bumped on a timer; a guest exceeding
  `MAX_ACTIVATION_DEADLINE` (named const) is interrupted (trap), so an infinite loop in `activate`/a
  handler cannot hang a keystroke. Test: a guest that spins is interrupted within the deadline.
- **Memory cap** — `StoreLimits` caps linear memory (`MAX_GUEST_MEMORY_BYTES`); an over-cap allocation
  fails inside the guest, never OOMs the host. Test: a guest requesting past the cap is denied.

`net` allowlist + fuel accounting are typed and surfaced but not fully wired in v1 (no example needs
them); this is documented, not silent.

### 3.5 Workbench surfaces

- **Status bar** — a new `workbench` element rendering, left-to-right: cursor `line:col`, active
  language, and **contributed status-bar items** (host-mediated via `set-status-item`). O(visible) is
  trivial (bounded item count); it consumes the live `Document` selection + the registry.
- **Buffer-local find (⌘F, D12)** — a per-pane find bar over the active buffer reusing `search`'s
  matcher (literal + regex), with next/prev + match count; cancel-on-keystroke; highlights via the
  existing decoration path. No project walk (that is ⌘⇧F from Phase 5).

### 3.6 AccessKit a11y (P6-D8)

Integrate AccessKit through GPUI's accessibility surface: expose **roles + labels** for the core
chrome — editor text area, explorer tree (tree/treeitem + expanded state), tab bar (tablist/tab),
command palette + quick-open (listbox/option), status bar. v1 asserts roles/labels are *present* via
the AccessKit tree in headless tests; full screen-reader interaction parity is deferred to i2.

### 3.7 Fidelity/perf polish (bounded)

A **checklist-bounded** pass, not open-ended: (a) a fidelity diff vs `design-reference/` for the
chrome touched this phase (status bar, find bar) captured as a short punch-list; (b) re-confirm the
O(visible) gates still hold with the status bar + find bar active; (c) the 16.6 ms hard-floor manual
ProMotion check. No new perf gating is introduced here (the deterministic work/materialization probes
are Phase 5.1's concern and are independent of this phase).

## 4. Definition of Done

1. `cargo xtask check` green (fmt + clippy + test + preflight); CI green, **including a wasm fixture
   build** (the `wasm32-wasip2` target added to CI) and `extension` added to `PURE_CRATES` coverage.
2. `crates/extension` created **charter-first** (`AGENTS.md` before source); preflight LAYERS/
   INTERNAL_DEPS already reserve the L3 slot — the charter's "Allowed dependencies" matches.
3. `lini.wit` v0 frozen and committed; a **compatibility test** pins the world; the generated API
   reference page is in the book.
4. The **`word-count` example** flows through the real pipeline: manifest parsed → contribution
   registered → activated `onLanguage:markdown` → reads text via the host → sets a status-bar item
   showing the live count → **denied `fs:write`** (asserted). Built as a component in CI from
   `extensions/word-count/`.
5. Sandbox limits enforced and tested deterministically: a spinning guest is **epoch-interrupted**
   within `MAX_ACTIVATION_DEADLINE`; an over-cap guest is **memory-denied**.
6. Built-ins-as-contributions: bundled **themes + the built-in command set** load through the registry
   (`ThemeSet`/`CommandRegistry` populated from it); a regression test asserts the same themes/commands
   are present as before.
7. **Status bar** renders cursor pos + language + contributed items; **⌘F** finds/among the active
   buffer with next/prev + count; both covered by integration tests.
8. **AccessKit** roles+labels present for editor/explorer/tabs/palette/status-bar, asserted headlessly.
9. A Phase-6 DoD integration gate (mirroring `integration_phase5.rs`) asserts items 4–8; keystone tasks
   (the WIT host, capability gating, activation, the sandbox limits) get the adversarial `[REVIEW]`.

## 5. Non-goals / explicitly deferred

- **Third-party install / marketplace flow, rich/web views, quick-picks** → i3 (§7.7).
- **Language services via LSP, semantic tokens** → i2 (§7.7).
- **Settings/keybinding GUI (D14)** → i2 (P6-D5).
- **`net` allowlist + fuel** fully wired → typed + surfaced now, enforced when a consumer needs them.
- **set-selection, multi-buffer extension edits, injections** → post-v1.
- **Linux/Windows, AI, collaboration/CRDT** → i4.

## 6. Testing strategy

`extension` is a PURE_CRATE: headless ≥90% coverage on the manifest parser, registry/dedup/precedence,
capability grant logic, and activation matching (independent oracles, deterministic — no unseeded
clock; the epoch timer is injected/advanced manually in tests). A wasmtime **integration test** loads
the built `word-count` component and asserts the full activation→read→status-item path, the `fs:write`
denial, the epoch-interrupt, and the memory cap. Workbench tests cover the status bar, ⌘F, and the
AccessKit tree. The WIT compatibility test guards the frozen v0 surface.

## 7. Risks & mitigations

- **wasmtime / wit-bindgen / component-model toolchain churn** → pin wasmtime + wit-bindgen as **one
  locked unit** (like the `notify`/grammar pins); a compat test catches drift; the host is wrapped
  behind `extension`'s own thin API so the runtime stays swappable.
- **CI must build a wasm component** → add the `wasm32-wasip2` target + a `cargo xtask` step that
  builds the fixture; keep the example tiny so build time is bounded.
- **Keeping `extension` GPU-free at L3** → the editor/workspace seam is read-only service traits
  defined in `extension` and implemented in `workbench`; preflight enforces no `gpui`/upward edge.
- **Epoch-interrupt determinism in tests** → drive the epoch deadline manually (inject the timer), not
  wall-clock, so the interrupt test is deterministic.
- **Scope creep into a marketplace** → §5 non-goals are firm; v1 proves the pipeline with one local
  example, nothing more.
- **AccessKit ↔ GPUI integration maturity** → scope v1 to roles+labels present (asserted), defer
  interaction parity; if GPUI's a11y surface is insufficient, document the gap and ship the subset.

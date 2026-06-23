# Phase 5 — Search, Commands & Customization — Design Spec

**Status:** DESIGN (for review). Successor to Phase 4 (workspace/explorer/files, merged). Grounded in
the umbrella spec (`2026-06-20-lini-core-ide-design.md` §5, §6.2, §6.3, §6.4, §7.4–7.5, §9.1, §10
lines 463–466), the Phase-3/Phase-4 deferrals it discharges (multi-theme switching → Phase 5,
umbrella line 448; data-driven `commands`/keymap → Phase 5, Phase-4 spec D10; "watcher-primitive
home revisited in Phase 5", Phase-4 spec §8), the `design-reference/` React prototype
(`src/app/{CommandPalette,SearchView,SettingsView}.tsx` as behavior reference), and a 5-survey
Phase-5 grounding pass (2026-06-22).

**Goal (one sentence):** Make the Phase-4 capabilities *discoverable and configurable* — project-wide
content search + a fuzzy Quick-Open/symbol finder, an everything-is-a-command registry with
data-driven keymaps and a command palette, and a fully layered config with hot-reload and live theme
switching — all off-thread, headless-testable, and within the 120 Hz budget.

---

## 1. Scope

**In (the umbrella §10 Phase-5 gate: "search parity/ranking; palette, rebinding, live theme/keymap
reload"):**
- `lini-search` (L2, new): a headless content-search engine (ripgrep crates) + a pure fuzzy matcher
  (`nucleo`) for files / symbols / command titles. Off-thread, debounced, streamed, cancel-on-keystroke.
- `lini-commands` (L2, new): an everything-is-a-command registry (`id`/`title`/`handler`/`when`),
  data-driven TOML keymaps layered default→user, and a `when`-clause evaluator over a small reactive
  context-key set. **Retires the hardcoded `keymap.rs`** (Phase-4 D10).
- `lini-config` (L1, evolve from themes-only): bundled defaults → user → workspace layered TOML,
  deep-merged (workspace wins), typed schema + friendly validation, `notify` hot-reload, themes-as-data
  → **live theme + keymap reload** (discharges the Phase-3 deferral); ship ≥1 alternate (light) theme.
- `lini-syntax` (L2, additive): tree-sitter `tags` symbol extraction (the only new query surface) feeding
  symbol search + Quick-Open. **No LSP.**
- `lini-workbench` (L5) surfaces: a streamed content-search panel; a fuzzy overlay powering Quick-Open
  (⌘P) and the command palette (⌘K); live theme/keymap reload wired through config hot-reload; the
  explorer/editor keybindings migrated onto the data-driven keymap.
- `lini` (bin): mount the palette, Quick-Open, search panel, and layered config/theme load so all of it
  is reachable end-to-end.

**Out (kept as seams, deferred):** buffer-local find/replace overlay (⌘F in the editor — Phase 6;
Phase 5 is project-wide find-in-files only, **D12**); the `extension`/contribution **registry** + WASM
host (`lini.wit`, wasmtime, capabilities — Phase 6; Phase 5 builds only the contribution *shape* the
registry plugs into, **D13**); a graphical settings / keybinding-editor UI (Phase 6+; Phase 5 ships the
config + keymap **engine** and TOML files only, **D14**); status bar, breadcrumbs, notifications/toasts,
minimap (Phase 6 / i2); git/SCM, LSP completions/diagnostics, integrated terminal, multi-cursor gestures
(post-v1); injection/fold/indent/textobject queries (`syntax` stays single-layer — only `tags` is added).

---

## 2. Settled decisions (D1–D14)

**D1 — Two new charter-first crates (slots pre-reserved) + an evolved L1 crate.** The `search` and
`commands` slots are **already reserved** in the Constitution layering law (`AGENTS.md`: `L2 search ->
core, fs   commands -> core, config`) and in `xtask` (`preflight.rs` `INTERNAL_DEPS`/`LAYERS`,
`coverage.rs`) — so, exactly as in Phase 4, **no Constitution edit is needed**; `cargo xtask new-crate`
scaffolds each charter-first (`AGENTS.md` before source). `lini-config` (L1 → core) **evolves** from its
Phase-3 themes-only shape into the full layered loader. The reserved arrows are honored as-is:
`lini-search` L2 → core, fs; `lini-commands` L2 → core, config; `editor` gains `commands`; `workbench`
(L5) gains `search` + `commands` + the evolved `config` (all already in the reserved workbench dep set).

**D2 — `lini-search` content scan uses ripgrep's native walk (perf #1); `fs` supplies candidates + types.**
The content searcher takes a root `&Path` and drives the ripgrep crate-set (`grep`, `grep-searcher`,
`grep-regex`, `ignore`, `regex`) directly — gitignore-aware parallel walk, literal/SIMD prefilter, mmap.
Routing a project-wide scan through the object-safe single-file `FileSystemProvider` would forfeit the
exact performance this phase exists to deliver, so the bulk scan is **deliberately** native (documented in
the `search` charter). The reserved `search -> fs` arrow is used for what it is good at: enumerating the
**candidate file list** for the fuzzy file finder / Quick-Open (from the `fs` `Workspace` tree) and
sharing path/error types — not the per-file content read. The content engine is tested over **temp-dir
fixtures** (as `LocalFs` is); the **fuzzy matcher** (`nucleo`) is pure over *injected candidate strings*
(paths, symbol names, command titles) — fully headless and proptestable, no disk.

**D3 — Cancellation = epoch supersession (reuse the syntax pattern).** Every query (content or fuzzy)
runs on `cx.background_executor()`, is **debounced** per keystroke, and carries a monotonically
increasing epoch; results install on the UI thread **only if** the epoch is still current — the exact
`spawn_reparse`/`install_if_current` discipline from `lini-syntax`, so a superseded query can never paint
stale results. Content results **stream** (incremental install of result batches, cancel-on-keystroke /
cancel-on-drop). No UI state is mutated off-thread.

**D4 — Symbols via tree-sitter `tags` queries, additive in `lini-syntax`.** `lini-syntax` gains a
`symbols(snapshot, lang) -> Vec<Symbol>` surface backed by per-grammar `tags.scm` queries — the **only**
new query surface; the engine stays single-layer (no injections/folds/indent). v1 ships `tags` for the
subset of the 11 bundled grammars with upstream tags queries (Rust + the well-supported set); the rest
are a documented per-grammar seam, not a blocker. `search` does **not** depend on `syntax`: the workbench
reads a file → `Snapshot` → `syntax::symbols` → feeds the symbol strings into `search`'s fuzzy matcher.

**D5 — Everything is a command; keymaps are data; `keymap.rs` is retired.** `lini-commands` owns a
`CommandRegistry` of `Command { id, title, handler, when }`. Keybindings move out of the hardcoded
`workbench::default_keymap()`/editor/explorer keymaps into **layered TOML** (bundled default → user),
loaded through `lini-config`. The migration is a **single, test-covered step** that preserves every
existing binding (a snapshot test asserts the data-driven keymap resolves to the same actions the
hardcoded one did) — this discharges Phase-4 D10.

**D6 — `when`-clauses over a small reactive context-key set.** A `ContextKeys` value (e.g.
`editorFocused`, `explorerFocused`, `hasSelection`, `paletteOpen`, `searchPanelFocused`) is updated by
the views as focus/selection change; the keymap resolver and the palette filter candidates by evaluating
each command's `when` against it. The evaluator is a tiny boolean expression over named keys (pure,
proptestable) — **not** a general expression language.

**D7 — Full layered `lini-config`: defaults → user → workspace, deep-merged (workspace wins).** Bundled
defaults, then user (`~/Library/Application Support/lini/`), then workspace (`.lini/`), deep-merged so
workspace overrides user overrides defaults. Typed schema with **friendly, non-fatal validation**:
unknown keys warn, malformed TOML degrades to the lower layer and surfaces a non-fatal error — **never
`panic`/`unwrap`** (workspace lints). Themes are **pure data** mapping tree-sitter scopes + UI roles →
**design tokens** (no hardcoded hex); ship ≥1 alternate (light) theme to exercise switching.

**D8 — Watcher home: `config` owns a narrowly-scoped hot-reload watcher; `fs` keeps the tree watcher.**
The user-config dir lies **outside** the workspace root, so the Phase-4 `fs` workspace-tree watcher
cannot cover it — `config` therefore owns its own `notify` watcher scoped to the config locations
(user dir + workspace `.lini/`), reusing the same debounced-notify + UI-thread-apply pattern. The two
watchers cover **disjoint roots**; the workspace `.lini/` overlap is filtered out of the explorer tree so
config writes don't churn it. (This resolves the umbrella §12 / Phase-4 §8 "watcher-primitive home"
open item: two narrowly-scoped watchers, not one shared primitive — the roots don't overlap enough to
justify the coupling.)

**D9 — Search is gitignore-aware by default, with a per-search toggle.** The content walk honors
`.gitignore` via the `ignore` crate by default (an "include ignored" toggle exists). This intentionally
diverges from the Phase-4 explorer (which ships `NoIgnore`); the divergence and the chosen search default
are stated here, and reconciling the explorer onto gitignore-by-default stays a Phase-4-deferred item
(umbrella line 461), not Phase-5 work.

**D10 — Two surfaces, both state-tested, both off-thread/streamed.** (a) **Content-search panel** —
streamed results grouped by file, click-to-open into the focused pane, matches rendered as decorations,
case/word/regex + include/exclude globs. (b) **Fuzzy overlay** — one reusable picker element powering
**Quick-Open** (⌘P: files + symbols) and the **command palette** (⌘K: command titles, showing bindings,
respecting `when`). Workbench tests assert STATE transitions (query → result rows → activate → open /
run), never pixels.

**D11 — Perf gate: a deterministic `results_realized` probe.** Analogous to Phase-4 `rows_realized` /
Phase-2 `lines_shaped`: the search panel and the fuzzy overlay realize **O(visible)** result rows
regardless of total match count (matches stream into a virtualized list; only visible rows are built).
The probe is the CI gate; per-query wall-clock stays informational (asserted manually on ProMotion).

**D12 — Project find-in-files only; buffer-local ⌘F deferred.** Phase 5 ships workspace-wide
find-in-files (§10's named deliverable). A single-buffer find/replace overlay in the editor is a
documented Phase-6 seam, reusing the same `regex` engine over the open buffer's rope — explicitly **not**
bundled here, to keep the phase focused.

**D13 — Build the contribution *shape*, not the registry.** Commands register through the same
`{ id, title, when }` shape Phase 6's contribution registry will consume; config-as-data and keymap-as-data
are exactly the **data-only contribution** forms §7.5 promises (load instantly, no sandbox). Phase 5
ships the seams; the `extension` crate, `manifest.json`, `lini.wit`, and the WASM host remain Phase 6.

**D14 — No GUI for customization in v1.** Phase 5 ships the config + keymap **engine** and file-based
(TOML) editing — **not** a graphical settings panel or keybinding editor (the reference's
`SettingsView`/`TweaksPanel`). A customization GUI is Phase-6+ polish. "Customization" is scoped to the
engine + minimal functional surfaces; status bar / breadcrumbs / minimap / git stay out (§1).

---

## 3. Crate structure & public-API delta

### 3.1 `lini-search` (L2 → core, fs) — headless engine, two algorithms
- **Content search** (`grep*` + `ignore` + `regex`): `ContentSearch::run(root: &Path, query: &Query,
  opts: SearchOpts, sink) ` streaming `Match { path, line, col, byte_range, line_text }` batches; gitignore
  walk (D9), case/word/regex, include/exclude globs, cancel token. Drives ripgrep natively (D2).
- **Candidate enumeration** (via `fs`): the workspace file list (for fuzzy Quick-Open) comes from the
  `fs` `Workspace` tree / provider walk — the reserved `search -> fs` arrow (D2).
- **Fuzzy matcher** (`nucleo`): `FuzzyMatcher::match(candidates: &[Candidate], pattern: &str) ->
  Vec<Scored>` — pure, generic over opaque candidate strings (files / symbols / command titles), no disk.
- `Query`, `SearchOpts`, `Match`, `Candidate`, `SearchError` (`thiserror`; never panics). The cancel/epoch
  token type so callers (workbench) can supersede (D3).

### 3.2 `lini-syntax` — additive symbol extraction
- `pub fn symbols(snapshot: &Snapshot, lang: LanguageId) -> Vec<Symbol>` backed by per-grammar `tags.scm`
  (D4); `Symbol { name, kind, byte_range, line }`. Languages without a bundled tags query return `[]`
  (documented seam). No other surface changes; the highlight engine is untouched.

### 3.3 `lini-commands` (L2 → core, config) — registry + keymap + when
- `Command { id: CommandId, title: &str, when: WhenClause }` and a `CommandRegistry` (register / lookup /
  list-for-palette). Handlers are workbench-side closures keyed by `CommandId` (the registry stores
  metadata + `when`; the workbench owns dispatch, since handlers touch gpui state).
- `Keymap`: parse layered TOML (`[[binding]] key, command, when`) into `Vec<Binding>`; `resolve(keystroke,
  ContextKeys) -> Option<CommandId>` (last-layer-wins, `when`-filtered).
- `ContextKeys` + a tiny `WhenClause` boolean evaluator (D6). All pure / proptestable.

### 3.4 `lini-config` (L1 → core) — full layered config (evolve)
- `Config::load(defaults, user_dir, workspace_dir) -> (Config, Vec<ConfigWarning>)`: layered TOML deep-merge
  (D7), typed accessors, friendly validation (warnings, never panic). Keeps the existing `Theme` type but
  loads themes **as data** (multiple themes; active-theme selection); adds the keymap + general settings
  tables consumed by `commands`/`workbench`.
- `ConfigWatcher` (D8): `notify` over the config locations → debounced reload → emits a change signal the
  workbench subscribes to (live theme/keymap reload). `ConfigError`/`ConfigWarning` (`thiserror`).

### 3.5 `lini-workbench` (L5) — surfaces + wiring
- **Search panel** (D10a): a virtualizing results `Element` (`results_realized` gate, D11) over streamed
  `Match` batches; grouped-by-file; click-to-open into the focused pane; matches as editor decorations.
- **Fuzzy overlay** (D10b): one picker `Element` driving Quick-Open (files via the `Workspace` tree +
  symbols via `syntax::symbols`) and the palette (commands via the registry, showing resolved bindings,
  `when`-filtered). Off-thread + epoch-superseded (D3).
- **Command dispatch + context keys:** the registry of built-in commands (open palette, quick-open, focus
  search, toggle sidebar, all existing editor/explorer actions); `ContextKeys` updated on focus/selection;
  the data-driven keymap **replaces** `default_keymap()` (D5).
- **Live reload:** subscribe to `ConfigWatcher`; on change, re-resolve the active theme + keymap without
  restart.

### 3.6 `lini` (bin)
- Load layered config at boot (user + workspace) → apply theme + keymap; register built-in commands; mount
  the palette/Quick-Open/search surfaces so they are reachable end-to-end.

---

## 4. Threading & concurrency (D3, D8)
- **Search (content + fuzzy):** `cx.spawn(async move |this, cx| { let r = cx.background_executor()
  .spawn(run_query).await; this.update(cx, |v, cx| v.install_if_current(r, epoch)) })`, debounced per
  keystroke, streamed in batches, epoch-checked on install. Cancel-on-keystroke and cancel-on-drop via the
  search cancel token. The bulk ripgrep walk is itself internally parallel (its own thread pool).
- **Config hot-reload:** `config::ConfigWatcher` runs `notify` on its OS thread over the config dirs (D8);
  events cross to a `cx.spawn` receiver that **debounces**, reloads + re-validates on the background
  executor (pure parse), then installs the new `Config` + emits the change signal on the UI thread. Disjoint
  from the `fs` workspace watcher.
- **No UI state mutated off-thread; no syscall on the UI thread.**

## 5. Testing strategy (umbrella §9.1)
- **`lini-search` (≥90%, headless):** the **fuzzy matcher** is pure → proptest ranking invariants (exact
  prefix beats subsequence; empty pattern returns all; deterministic order on ties). The **content engine**
  is tested over **temp-dir fixtures** with an oracle: its match set equals a full synchronous re-walk +
  regex over the same tree (gitignore on/off, include/exclude, case/word/regex). Cancellation: a superseded
  epoch never installs (modeled like syntax's supersession tests).
- **`lini-commands` (≥90%, headless):** keymap layering (user overrides default), `resolve` under varying
  `ContextKeys`, and the `when` evaluator (proptest boolean identities). A **migration snapshot test**: the
  data-driven default keymap resolves the same (keystroke, context) → action set as the retired
  hardcoded keymaps (D5).
- **`lini-config` (≥90%, headless):** deep-merge precedence proptests (defaults→user→workspace, workspace
  wins; merge is associative/idempotent on no-op layers); malformed-TOML degradation surfaces a warning and
  falls back (no panic); theme-as-data round-trips; the watcher debounce/reload modeled over an `InMemoryFs`
  / injected event stream.
- **`lini-workbench` (gpui state-transition, not pixels):** query → streamed result rows → activate →
  open-in-pane; ⌘P file/symbol pick → open; ⌘K command pick → dispatch (respecting `when`); config change →
  theme + keymap re-applied live. The `results_realized` gate (D11).
- **Integration harness (headless):** find-in-files → open a hit; ⌘P → open a file/symbol; ⌘K → run a
  command; edit a theme/keymap TOML → live reload — the Phase-5 definition-of-done gate.

## 6. Performance (120 Hz)
All search is off-thread, debounced, streamed, cancel-on-keystroke (D3) — a keystroke never blocks on a
walk or a parse. Result surfaces realize **O(visible)** rows via virtualizing Elements, gated by
`results_realized` in CI (D11). Config reload re-parses off-thread and installs an immutable snapshot. The
ripgrep walk's cost is bounded by its own parallel engine + gitignore pruning; the UI thread only installs
already-computed result batches.

## 7. Definition of done (the §10 gate)
`cargo xtask check` green (incl. `lini-search`/`lini-commands`/`lini-config` ≥90% coverage); the
integration harness exercises **search parity/ranking** (content find-in-files + fuzzy Quick-Open over an
oracle), the **command palette** (⌘K runs a `when`-filtered command), **rebinding** (a user-keymap TOML
overrides a default binding), and **live theme/keymap reload** (editing config re-applies without restart).
The hardcoded `keymap.rs` is gone (D5); `results_realized` holds; CI green.

## 8. Risks & open items
- **Cancellation/streaming correctness (`[REVIEW]`)** — the hardest surface: a superseded content query
  must never install stale rows mid-stream. Mitigated by the syntax epoch pattern (D3) + an oracle proptest
  over temp-dirs.
- **Heavy new deps to pin + audit** — the ripgrep crate-set (`grep`, `grep-searcher`, `grep-regex`,
  `ignore`, `regex`) and `nucleo`; pinned in `[workspace.dependencies]` as one locked unit (like the
  grammars/`notify`), walled inside `lini-search` (no leakage below L2).
- **`tags` coverage is uneven** — not all 11 grammars ship upstream tags queries (D4); v1 scopes symbols to
  the supported subset and treats the rest as a per-grammar seam.
- **Keymap migration regressions (`[REVIEW]`)** — retiring `keymap.rs` must not drop a binding; the
  migration snapshot test (D5) is the guard, done as one tracked step.
- **Config validation / degradation** — malformed user/workspace TOML must degrade gracefully (warn + fall
  back), never panic; proptested (D7, §5).
- **Two watchers, disjoint roots (D8)** — `config` + `fs` watchers must not double-fire on `.lini/`;
  resolved by filtering `.lini/` from the explorer tree.
- **gitignore divergence (D9)** — search is gitignore-aware while the explorer is `NoIgnore`; stated as a
  decision; explorer reconciliation stays a Phase-4 deferral, not Phase-5 scope.
- **Scope-creep magnet** — "customization" invites settings UI / status bar / toasts; held out by D14 + §1
  (engine + minimal surfaces only; visual polish → Phase 6).

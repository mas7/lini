# Lini IDE — Native Core Re-foundation Design (v1)

**Date:** 2026-06-20
**Status:** Awaiting review
**Supersedes (runtime only):** the web re-architecture in
[`2026-06-18-lini-ide-rearchitecture-design.md`](./2026-06-18-lini-ide-rearchitecture-design.md).
That React + Vite app is **retained as a design reference**, not the implementation (see §2.2).

## 1. Summary

Lini is being built as a **real, native IDE** — an open-source reference masterpiece. v1 is a fast,
clean **foundation**: a code editor, a file explorer, and search, with Tree-sitter syntax
highlighting, a command palette, a customizable keymap, a themes/settings system, and editor
tabs + split panes. **No** AI, accounts, spaces, collaboration, LSP, git, terminal, or debugging
in v1 — those are explicitly deferred to later iterations, but every seam they need is designed in
now so they are *additive, not a rewrite*.

The five cornerstones, in priority order:

1. **Ultra-high performance** — "to the hardware/memory level."
2. **Exemplary open-source folder structure.**
3. **Best code & design patterns.**
4. **Best-documented, readable code.**
5. **Full extensibility & customization** via a community extension system — with **security**
   (a sandbox) as a first-class concern of this cornerstone.

This design is informed by a deep research pass over VS Code, Zed, Sublime Text, CodeMirror 6,
Monaco, Neovim, JetBrains Fleet, Lapce, and Xi-editor (architecture, buffer data structures,
rendering, extension models, search, and app shells).

## 2. Decisions (the settled forks)

| # | Decision | Choice |
|---|---|---|
| 2.1 | **Runtime / platform** | **Native, GPU-rendered, Rust.** Not web, not Tauri, not Electron. |
| 2.2 | **Existing React/Vite app** | **Archive as `design-reference/`** (visual + behavioral spec; out of the Cargo build). |
| 2.3 | **UI framework (chrome)** | **GPUI** (Zed's framework). The code-editor surface is a **custom** GPU-rendered widget in every case; GPUI governs the chrome (explorer, tabs, panels, palette). |
| 2.4 | **Target platform (v1)** | **macOS only.** `wgpu`/`winit` keep Linux/Windows reachable later; v1 polishes macOS (ProMotion → see 2.9). |
| 2.5 | **v1 feature scope** | editor · explorer · search · Tree-sitter highlighting · command palette + customizable keymap · themes/settings (config files) · editor tabs + split panes. **No** integrated terminal. |
| 2.6 | **Internal architecture** | **Layered Cargo workspace + functional editor core + GPUI imperative shell** ("Approach A"), grafting Zed's proven rope + GPUI integration inside the layered structure. |
| 2.7 | **Buffer** | **`ropey`** (CRLF-safe, O(log n)) behind a `Buffer` abstraction, with a documented escape hatch to a Zed-style sum-tree if profiling demands per-node summaries. |
| 2.8 | **Extension sandbox** | **WASM Component Model (wasmtime + WIT)** — security is a cornerstone. |
| 2.9 | **Frame budget** | **8.33 ms (120 Hz ProMotion)** is the design target; the deterministic CI gate is the **O(visible) lines-shaped bound** (`prepaint_shapes_only_visible_rows`) — wall-clock frametime is *informational* (criterion benches off-CI + a manual ProMotion check), not gated. **16.6 ms (60 Hz) is the hard floor we must never drop below.** |
| 2.10 | **App config format** | **TOML** (settings/themes/keymaps — hand-editable, comments). |
| 2.11 | **Extension manifest format** | **JSON** (VS Code-compatible, to ease porting *declarative* assets). |
| 2.12 | **Bundled languages (v1)** | Rust, TypeScript/JS/TSX, JSON, TOML, Markdown, HTML/CSS, Python, **PHP**. |
| 2.13 | **Minimap** | **Deferred** to iteration 2 (seam kept). |

### Note on 2.10/2.11 (the format split is intentional)

App config is TOML; extension manifests are JSON. JSON manifests make VS Code's *declarative*
assets directly portable — themes, TextMate grammars, snippets, and `contributes` blocks are data
that can largely be reused. *Code* extensions still target our WIT API (their JS does not run in
the WASM sandbox unmodified). This split is deliberate and documented.

### Note on 2.1 vs the research recommendation

The independent research's own top pick was **web-first** (React + CodeMirror 6), chosen for
time-to-ship and lower risk, calling native GPU "the long-horizon performance play." We
deliberately chose native-first because it is the only option that fully honors cornerstone #1, and
because **most of the research's anti-native caution targets *hybrid* JS↔native boundaries** (the
per-keystroke JS↔native call cost that made VS Code abandon its C++ buffer; Xi-editor's "never put
async RPC between the UI and the buffer" regret). **Pure-native Rust sidesteps those entirely** —
the buffer and the UI are the same language on the same thread, no RPC, no serialization boundary.
The genuine cost we accept: largest build, thinner GPUI standalone docs, and we build the editor
surface ourselves. Every *other* research finding applies to native and is adopted below.

## 3. Workspace & crate layering (cornerstone #2)

A Cargo workspace where **each layer is a crate** and the dependency graph points strictly
downward. In Rust this boundary is **compiler-enforced** — an upward import does not compile, so
the architecture cannot silently rot. No lint rule required.

```
lini/
  Cargo.toml                  # workspace manifest + shared lints/deps
  rust-toolchain.toml         # pinned toolchain (reproducible builds)
  .cargo/config.toml          # lints, fast linker
  crates/
    core/        lini-core       L0  base: domain types, errors, IDs/handles, geometry,
                                     position-unit module, latency instrumentation. No internal deps.
    text/        lini-text       L1  rope Buffer · Transaction/ChangeSet · Anchor · COW Snapshot ·
                                     undo history.  PURE, headless.
    fs/          lini-fs         L1  FileSystemProvider trait + local impl · watcher (notify) ·
                                     gitignore walk (ignore) · workspace/project model.
    config/      lini-config     L1  layered TOML settings/themes/keymaps · schema · hot-reload.
    syntax/      lini-syntax     L2  tree-sitter incremental parse · highlight .scm queries ·
                                     token model · theme→style.  PURE.
    search/      lini-search     L2  content search (ripgrep crates) · fuzzy (nucleo) · off-thread.
    commands/    lini-commands   L2  command registry · keybinding + when-clause resolution.
    extension/   lini-extension  L3  contribution registry · capability model · WASM host
                                     (wasmtime/WIT).  Scaffolded in v1.
    editor/      lini-editor     L4  custom GPU editor surface (GPUI): viewport virtualization ·
                                     cursors/selections · decorations · gutter · input→transaction.
    workbench/   lini-workbench  L5  IDE chrome (GPUI): explorer · search panel · tabs · splits ·
                                     status bar · command palette.
  lini/          lini (bin)      L6  app entry: window · app-state wiring · top-level layout ·
                                     theme/keymap bootstrap.
  xtask/                         dev task-runner (preflight, bench, scaffolding, book).
  assets/                        bundled grammars (.wasm/.scm) · default themes · default keymap ·
                                 fonts · icons.
  design-reference/              archived React/Vite app + Storybook + screenshots (out of build).
  docs/book/                     mdBook architecture book.
  docs/superpowers/specs/        design specs (this file).
  docs/workflows/                deterministic task playbooks (see §8).
```

**Dependency layers** (each imports only lower layers; sideways within a layer is discouraged):

```
L0 core
L1 text · fs · config            → core
L2 syntax → core,text   search → core,fs   commands → core,config
L3 extension                     → core, config, commands (+ narrow service traits)
L4 editor                        → core, text, syntax, commands, gpui
L5 workbench                     → core, all services, editor, extension, gpui
L6 lini (bin)                    → workbench, editor, services
```

Only `editor`, `workbench`, and the binary touch GPUI. `text`/`syntax`/`search`/`config` are
GPU-free and unit-testable headlessly. Each crate exposes a small public API; internals stay
private; module-level rustdoc states purpose, invariants, and allowed dependencies.

## 4. Editor core & data flow (cornerstone #3)

**Functional core / imperative shell with a transaction model.** A pure, GPU-free editor core in
`text`/`syntax`; GPUI as the imperative shell that projects it.

### 4.1 Core types (in `text`, pure & headless)

- **`Buffer`** — wraps a `ropey` rope behind our own API. Invariant: never split a CRLF pair at a
  leaf boundary (ropey guarantees this; pinned by tests).
- **`Transaction`** — *the* unit of change. Carries a `ChangeSet` (ordered insert/delete deltas), an
  optional selection update, and metadata (origin: user/paste/extension; undoable?). **Every** edit
  goes through `buffer.apply(tx)`. This single chokepoint drives undo, decoration remapping, and
  change notification.
- **`Anchor`** — a position that survives edits (left/right bias), produced by mapping through
  ChangeSets. Selections, decorations, and folds are anchored — no rescans after edits.
- **`Snapshot`** — a cheap, structure-shared (`Arc`) immutable clone handed to background threads.
  The live buffer keeps editing lock-free.
- **`position` module** — the *single* place that defines and converts byte offset ⟷ UTF-16 code
  unit ⟷ char (scalar) ⟷ grapheme ⟷ tree-sitter `Point`. No other module converts units.

### 4.2 The State/View seam (made explicit — CM6's hardest bug)

| | State (durable, serializable, GPU-free) | View (ephemeral, GPU-coupled) |
|---|---|---|
| Lives in | `text`/`syntax`, held by a GPUI `Model` | `editor`'s GPUI view |
| Holds | rope, selections, decorations (RangeSets), folds, syntax tree + token cache | scroll offset, glyph layout, visible line range, hover/drag |
| Rule | the source of truth | a shallow projection; if it panics, rebuild from State |

### 4.3 Data flow — one keystroke

1. GPUI delivers the key event to the editor view (UI thread).
2. The view resolves it through `commands` (active keymap + when-clause context) → an action.
3. The action builds a `Transaction` and calls `buffer.apply(tx)` on the editor `Model` —
   **synchronously, in-process** (Xi's #1 lesson: never put async/RPC between UI and buffer).
4. `apply` mutates the rope, remaps selections/decorations/anchors through the ChangeSet, records
   undo, emits a change event, and calls `cx.notify()`.
5. The view re-renders in GPUI's **write-then-measure** frame: the write phase emits draw calls for
   visible lines only (viewport virtualization); layout *reads* occur in a separate measure phase —
   no layout thrashing.
6. The change spawns a **cancel-on-drop** background task: a `Snapshot` goes to a worker that runs
   incremental tree-sitter parse + tokenization (visible lines first; parser state snapshotted every
   ~1000 lines), then posts results back to the UI thread to update the token cache and trigger a
   cheap re-paint. A superseded edit drops the task automatically.

### 4.4 Threading model

- **UI thread** owns GPUI, the `Model`s, all buffer edits, rendering.
- **Background pool** owns tree-sitter parsing, search, file I/O, watching, indexing — always
  against snapshots, results marshaled back via GPUI async tasks/channels, every task cancel-on-drop.
- **Extensions** (later) run off-thread in WASM; host calls async. Nothing extension-related touches
  the UI thread or the buffer hot path.

### 4.5 Decorations & undo

All markers — syntax highlights, selection/search highlights, future diagnostics/gutters/inlay
hints — are immutable `RangeSet`s mapped through ChangeSets over the *same* buffer, never parallel
structures (Zed's "one indexed tree, many summaries"). Undo/redo is a transaction history with
time+origin grouping, ChangeSet inversion, and selection restoration.

## 5. Performance strategy (cornerstone #1)

**One hard latency budget organizes everything: 8.33 ms/frame (120 Hz), 16.6 ms hard floor.** Input
latency and cold-start are first-class, CI-measured metrics; regression past threshold fails the
build.

1. **Buffer & edits.** Rope: O(log n) ops; memory ≈ file size, never the ~20× array-of-lines
   blowup. Live edits lock-free; background work on `Arc`-structure-shared COW snapshots; anchors
   remap through ChangeSets (no rescans).
2. **Syntax/tokenization.** Incremental tree-sitter; viewport-first (visible now, off-screen
   deferred); highlighter state snapshotted every ~1000 lines so an edit re-highlights only from the
   nearest snapshot to the viewport; token style bit-packed and themed via a precomputed scope→style
   map so only final style indices reach the renderer; off-thread on a snapshot, cancel-on-keystroke.
3. **Rendering.** Strict viewport virtualization (draw calls for visible lines + margin only; full
   document height tracked for the scrollbar). Lean on GPUI's GPU glyph atlas; do not hand-roll one
   unless profiling proves it is the bottleneck. Write-then-measure; dirty-tracking re-paints only
   what changed.
4. **Large files / long lines (degraded mode ships in v1).** Above ~10–20k chars/line: disable
   soft-wrap, full tokenization, bidi for that line. Above a file-size cap: read-optimized open
   (chunked/no parse, still navigable). Very large files are streamed/memory-mapped at `fs`, never
   slurped into one `String`.
5. **Search.** Content search reuses ripgrep's own crates (`grep`, `grep-searcher`, `grep-regex`,
   `ignore`, `regex`) — SIMD literal prefilter, mmap, parallel gitignore-aware traversal, literal
   prefilter before regex. Fuzzy file/symbol/command finding uses `nucleo`. Off-thread, debounced,
   cancel-on-keystroke, streamed incrementally; scoring weights are named constants.
6. **Startup & memory.** Minimal work before first paint; lazy subsystem/language init via the
   activation model; bit-packed tokens, interned styles, structure-shared snapshots, bounded caches
   with eviction. Cold-start benched in CI.
7. **Async discipline.** Cancel-on-drop everywhere; no async between UI and buffer.
8. **Instrumentation.** A `core` latency module + frametime harness (latency *value types* —
   `DurationNanos`/`LatencyHistogram` — land in Phase 1.5); `criterion` benches (edit throughput,
   large-file open, tokenize, search over a fixed corpus); a perf-budget CI job; a dev-only
   frame-time HUD.

## 6. Subsystems & v1 features (cornerstone scope)

Each surface is built as a **contribution** (§7) so the same mechanism later serves extensions; v1
ships them as built-ins.

- **6.1 Workspace & explorer** (`fs` + `workbench`). `Workspace` over a `FileSystemProvider` trait
  (local now; remote/virtual later is a drop-in). Tree is gitignore-aware (`ignore`), lazy,
  virtualized; a `notify` watcher feeds debounced events that diff into the tree on the UI thread.
  Keyboard-navigable, AccessKit roles, data-driven file-type icons. v1 ops: create/rename/delete/reveal.
- **6.2 Search** (`search` + `workbench`). Two algorithms, two surfaces: content search (ripgrep
  crates → streamed results grouped by file, click-to-open, matches as decorations; case/word/regex/
  include-exclude options) and a fuzzy finder (`nucleo`) powering Quick-Open + the command palette.
  Off-thread, debounced, cancel-on-keystroke. Symbol search uses tree-sitter `tags` queries (no LSP).
- **6.3 Commands & keybindings** (`commands`). Everything is a command (`id`, title, handler, `when`).
  Keymaps are data (TOML), layered default→user, with `when`-clause context keys evaluated against a
  small reactive context-key set that views update. The palette fuzzy-matches titles, shows bindings,
  respects `when`.
- **6.4 Configuration** (`config`). Layered TOML: bundled defaults → user
  (`~/Library/Application Support/lini/`) → workspace (`.lini/`), deep-merged (workspace wins). Typed
  schema with friendly validation (unknown keys warn, never crash). Hot-reload via `notify`. **Themes
  are pure data** mapping tree-sitter scopes + UI roles → **design tokens**, reusing the token names
  from `design-reference/`. No hardcoded hex anywhere.
- **6.5 Syntax & highlighting** (`syntax`). Bundled tree-sitter grammars (statically linked, curated
  set for v1). Highlight `.scm` queries map nodes → scopes; theme maps scopes → bit-packed styles.
  Language detection by extension/filename/first-line via a `Language` registry as data (adding a
  language is a data+asset change with a playbook). LSP semantic-token tier is a left-open seam.
- **6.6 Editor surface** (`editor`). Custom GPU view: line rendering, multi-cursor-ready cursors,
  selections, current-line highlight, gutter (line numbers + fold markers), soft-wrap, smooth
  scrolling, find-in-file. **Tabs & splits** (`workbench`): a `Pane` = tab strip + active editor;
  panes compose into a horizontal/vertical split tree. The same file in two splits is **one shared
  buffer `Model`, two views**. Minimap deferred (seam kept).
- **6.7 Status bar & side bar** (`workbench`). Status bar: cursor position, language, encoding,
  indentation (git/diagnostics are seams). Side bar v1: explorer + search toggles.

## 7. Extensibility & customization (cornerstone #5, incl. security)

**Guiding rule:** extensions supply **data + async handlers, never markup**, and the internal view
tree is **never** exposed (GPUI's equivalent of VS Code's "no DOM access" law). v1 ships no
third-party extensions but builds the whole machinery now and dogfoods it — every built-in feature
is itself a contribution.

- **7.1 Contribution model.** An extension (built-in or third-party) is a directory with a
  `manifest.json` declaring what it `contributes`: commands, keybindings, menus, settings (typed
  schema), languages, grammars, themes, icon-themes, views, and **activation events**. The host
  registers contributions at startup but **instantiates code only on activation** (`onCommand`,
  `onLanguage`, `onView`, `workspaceContains`). **Data-only** extensions (themes, grammars, keymaps,
  snippets) carry no code, load instantly, need no sandbox — and v1's built-in languages/themes are
  exactly these.
- **7.2 One versioned host contract.** The entire plugin surface is a single, semver'd **`lini.wit`**
  (WASM Component-Model WIT world). Host *imports* the capabilities a guest may call; guest *exports*
  activation + handlers. Surfaces: commands, workspace (read/watch via `fs`), editor (read text,
  get/set selection, apply edits *as transactions*, add *decorations* — mediated, never raw view
  access), languages (later), and strictly declarative UI (host-rendered views/trees, status-bar
  items, quick-picks, notifications).
- **7.3 Sandbox & security (default-deny).** Code extensions run as WASM components (wasmtime), each
  in its own store, **off the UI thread**, host calls async. Capabilities (`process:exec`,
  `fs:read`/`fs:write` path globs, `net` origin allowlist) are default-deny, explicit opt-in,
  surfaced at install, with loud warnings on wildcard grants. Per-instance **epoch interruption +
  fuel + memory caps** mean a runaway/leaking extension cannot hang a keystroke or OOM the editor.
- **7.4 Composition & live reconfiguration.** Named precedence tiers (fallback/default/extend/
  override) + dedup, not numeric weights (CM6). Compartments let theme/language/keymap swap live
  (hot-reload) without restarting the extension world.
- **7.5 Customization a user gets in v1 (no code).** Themes, keymaps (with `when`-clauses), settings
  (typed TOML), icon themes, snippets — all data, all hot-reloaded. The editor is fully themeable,
  re-bindable, and configurable without a recompile on day one.
- **7.6 Mediated rich-UI escape hatch.** Extensions needing custom UI get sanctioned surfaces only —
  a declarative `TreeView`, status-bar items, quick-picks, notifications, and a sandboxed
  web-view-equivalent *later*. Never raw GPUI elements. Decided now, before the first plugin exists.
- **7.7 v1 vs deferred.** **v1:** contribution registry + `manifest.json` format; built-ins loaded
  *as* contributions; `lini.wit` v0 frozen; wasmtime host scaffolded with one example dev extension
  end-to-end; capability model defined. **Deferred (i2+):** full third-party language features (via
  LSP), rich/web views, semantic tokens, install/marketplace flow.

## 8. Project governance & agent guardrails

Three layers: **documents** (the rules), the **Prime Directive** (the protocol), and **mechanical
enforcement** (so it cannot rot). The goal: any contributor — especially an AI agent — either
produces on-pattern work or **halts**.

### 8.1 Document hierarchy

1. **Root `AGENTS.md` — the Constitution.** Top-level law: the layering DAG (downward-only,
   compiler-enforced); naming conventions; error-handling style (`thiserror` in libraries, `anyhow`
   only at the binary edge, no `unwrap()` in non-test code outside documented invariants); the Rust
   "no magic values" rule (named `const`s / config tokens); concurrency rules (synchronous buffer on
   UI thread, heavy work off-thread on snapshots, cancel-on-drop); the State/View seam; testing +
   rustdoc requirements; Conventional Commits (scope = crate name); the **Prime Directive** (§8.2);
   and an **index** mapping every per-crate `AGENTS.md` and every workflow playbook.
2. **Per-crate `crates/<X>/AGENTS.md` — the local charter** (fixed template): **Purpose** (owns / does
   not own); **Public API contract**; **Allowed dependencies** (mirrors `Cargo.toml`); **Invariants**
   (e.g. `text`: "never split a CRLF pair"; `position`: "all unit conversions live here"; `editor`:
   "no buffer mutation except via `Transaction`"); **Patterns to follow** / **Anti-patterns to
   refuse**; **How to extend** (links to playbooks); **Tests**.
3. **Per-workflow playbooks `docs/workflows/<verb>.md`** — deterministic, file-by-file recipes with
   exact edit order and required tests. v1 set: `add-a-command`, `add-a-language`, `add-a-theme`,
   `add-a-setting`, `add-a-keybinding`, `add-a-workbench-panel`, `add-a-decoration-kind`,
   `add-an-extension-contribution-point`, `add-a-crate` (meta: scaffold + `AGENTS.md` + wire
   layering), `evolve-the-wit-contract`. Each ends with a checklist: tests added, `AGENTS.md` updated
   if the API changed, docs updated, preflight green.

### 8.2 The Prime Directive (top of root `AGENTS.md`)

> Before creating or modifying any file under `crates/<X>/`, you MUST read `crates/<X>/AGENTS.md`
> and the relevant `docs/workflows/*.md`. If the crate's `AGENTS.md` is missing, or it contradicts
> the task, or no workflow covers the task — **STOP**. Do not improvise, do not invent a pattern, do
> not proceed. Surface the gap and ask. **Consistency outranks progress.**

### 8.3 Mechanical enforcement

- **`cargo xtask preflight`** fails CI if: any `crates/` member lacks an `AGENTS.md`; any `AGENTS.md`
  is missing a required section (template-validated); any playbook referenced in the index does not
  exist; or a crate's declared allowed-deps diverge from its actual `Cargo.toml` (doc↔reality drift).
  Optionally: any `pub` item missing rustdoc.
- **Compiler-enforced layering** — free from the crate DAG; preflight asserts the `Cargo.toml` graph
  matches the declared layers.
- **Optional Claude Code `PreToolUse` hook** (settings.json) — intercepts `Write`/`Edit`; if the
  target is under `crates/<X>/` and that crate's `AGENTS.md` was not read this session, it **blocks**
  the edit and points to the guide. Wired in v1 (Phase 0).
- **CI gates:** `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`, coverage ≥90% (pure
  crates), `cargo public-api` drift, `xtask preflight`, `docs-reviewed:` stale-doc gate, perf-budget
  bench, mdBook build, conventional-commits check.

*(Phase 0.5/1 subset now enforced: the layering dependency-graph guard, no-`unwrap`/`expect` and
`missing_docs` workspace lints, `commit-lint`, and the ≥90% coverage gate (active: `core` and
`text` are covered). `cargo public-api` API-drift and the `docs-reviewed:` trailer remain Phase 1+.)*

### 8.4 Documentation update policy & create-first rule

**Governance docs are a precondition and a co-deliverable, never an afterthought.**

- **A) Create-first.** A governed artifact may not exist without its doc. Creating a crate ⇒ its
  `AGENTS.md` is the **first file** authored (`add-a-crate` step 1); preflight fails if a crate has
  source but no charter. A task with no matching playbook ⇒ if it is a new *recurring* pattern, the
  playbook is written **first** (and reviewed), then followed; if it is a true one-off that fits no
  pattern, **STOP** and surface. "Missing doc" is never a state you build *past*.
- **B) Docs follow code in the same change.** When a child change alters what a doc describes, the
  doc changes in the same commit/PR: public API → "Public API contract"; dependency added/removed →
  "Allowed dependencies" (+ the DAG if it crosses a layer); new/retired invariant or pattern →
  "Invariants"/"Patterns"/"Anti-patterns"; new contribution point or WIT change → bump `lini.wit`
  version + update the contract doc + the `add-an-extension-contribution-point` playbook;
  cross-cutting law → root `AGENTS.md`.
- **C) Mechanical enforcement of the policy.** `preflight` checks docs↔`Cargo.toml` dep drift.
  **API-drift detection** via `cargo public-api`: each crate's public surface is snapshotted to a
  committed file; if it changes but neither the snapshot nor the charter's API section is updated,
  preflight fails. **Stale-doc CI gate**: if `crates/<X>/src/` changes in a PR but
  `crates/<X>/AGENTS.md` does not, CI requires a `docs-reviewed:` commit trailer — skipping a doc
  update is always a conscious choice. Each playbook's closing checklist makes "update the relevant
  `.md`" a literal step. Optional `PostToolUse` hook queues an `AGENTS.md` review reminder after a
  crate's source is edited.

  *(Phase 0.5 note: `preflight` API-drift (`cargo public-api`) and the `docs-reviewed:` stale-doc
  gate remain Phase 1+; the dep-drift check, layering guard, workspace lints, `commit-lint`, and
  coverage gate land in Phase 0.5/1.)*
- **D) The cascade (parent ⟵ child).** Changes propagate upward: a crate change affecting the DAG or
  a global rule updates the root `AGENTS.md` index/DAG; a WIT change updates the contract doc +
  version. Preflight's index check guarantees the root index lists exactly the crates and playbooks
  that exist.

Net effect: the `.md` files are a **living, CI-verified reflection of their children** — created
first, updated in lockstep, provably in sync with reality.

## 9. Testing, documentation, tooling & CI (cornerstone #4)

### 9.1 Testing (tests double as documentation; everything deterministic)

- **Pure crates** (`core`, `text`, `syntax`, `search`, `config`, `commands`) — headless unit tests,
  **≥90% coverage**. `proptest` on the buffer: random edit sequences asserting rope invariants, CRLF
  integrity, anchor/position round-trips, exact undo/redo restoration.
- **`syntax`** — golden token/scope spans per bundled language + incremental-parse tests.
- **`search`** — fixture corpus: content-match parity, golden fuzzy ranking, cancellation.
- **`fs`** — temp-dir fixtures + mock provider; gitignore cases.
- **`editor`/`workbench`** — GPUI test-context interaction tests asserting **state transitions**
  (not pixels).
- **Integration** — a headless/offscreen harness driving open folder → open file → edit → highlight
  → search → palette → split.
- **Performance** — the deterministic **O(visible) lines-shaped gate** (`prepaint_shapes_only_visible_rows`)
  is the hard CI assertion that per-frame work does not scale with document size; `criterion` benches +
  the frametime harness are *informational* (wall-clock is flaky on shared runners, validated manually on
  ProMotion) and are NOT run in CI; 100 MB-file / 50k-char-line fixtures pin degraded mode.

### 9.2 Documentation

`rustdoc` on every `pub` item (preflight-enforced), comments explaining the *why* + doctests. An
**mdBook architecture book** (`docs/book/`): the DAG, each subsystem's invariants (buffer CRLF,
position units, State/View seam, latency budget, tokenizer pipeline, extension contract), and the
governance system. The extension API is the one versioned `lini.wit` + a generated reference.
Per-crate `AGENTS.md` double as contributor docs. The book builds in CI.

### 9.3 Tooling (`cargo xtask` — no Make/shell sprawl)

`xtask preflight`, `xtask check` (fmt+clippy+test+preflight — the one-command CI mirror),
`xtask bench`, `xtask new-crate <name>` (scaffolds crate + its `AGENTS.md` + wires the workspace —
automating create-first), `xtask new-language`/`new-theme` (from playbooks), `xtask book`. Pinned
`rust-toolchain.toml` + `.cargo/config.toml` for reproducible builds.

### 9.4 CI (all green before merge, macOS runner)

`fmt --check` · `clippy -D warnings` · `cargo test` · coverage ≥90% (pure crates) · `cargo
public-api` drift · `xtask preflight` · `docs-reviewed:` stale-doc gate · perf-budget bench ·
mdBook build · conventional-commits check.

*(Phase 0.5/1 subset active: `fmt --check`, `clippy -D warnings` (incl. no-`unwrap`/`expect`,
`missing_docs`), `cargo test`, `xtask preflight` (with layering guard), coverage gate (active:
`core` and `text` covered), `commit-lint`, and mdBook build. `cargo public-api` drift,
`docs-reviewed:` gate, and perf-budget bench remain Phase 1+.)*

## 10. Build phases / roadmap

Core-first; each phase ends **runnable + reviewed**. v1 = Phases 0–6; each phase later gets its own
spec→plan→implement cycle, with this spec as the umbrella.

- **Phase 0 — Foundation & governance scaffold.** Archive React → `design-reference/`; init the
  Cargo workspace, `rust-toolchain.toml`, `.cargo/config`. Author root `AGENTS.md` (Constitution +
  Prime Directive + index), the per-crate template, the workflow playbooks, `xtask preflight`, CI,
  the `PreToolUse` hook. **Gate:** preflight + CI green on the correct empty skeleton — governance
  exists before any feature code.
- **Phase 1 — `core` + `text`.** Types, errors, `position` (latency *value types* land in Phase 1.5);
  rope `Buffer`, `Transaction`/`ChangeSet`, `Anchor`, `Snapshot`, undo. **Gate:** buffer
  property-tested, headless, ≥90%.
- **Phase 2 — GPUI shell + minimal editor surface.** ✓ **DELIVERED.** Window opens; `editor`
  renders one buffer with viewport virtualization (O(visible rows) per frame), cursor, multi-range
  selection, keyboard editing (19 actions + default keymap), scroll-wheel + Page-Up/Down + caret
  auto-scroll. Gate held: deterministic lines-shaped assertion (≤16 visible rows shaped regardless
  of file size) passes in CI; 120 Hz confirmed manually on ProMotion. Deferred to later phases:
  syntax highlighting (Phase 3), file explorer/tabs (Phase 4), mouse selection, IME (Phase 2.5).
- **Phase 3 — Syntax highlighting.** ✓ **LANDED.** `syntax` (L2) + `config` (L1): 11 grammar
  crates covering 12 `LanguageId` variants (Rust, TypeScript, Tsx, JavaScript, Python, Go, C, Json,
  Markdown, Php, Html, Css — `tree-sitter-typescript` covers both TS and TSX), off-thread
  incremental parse on `Snapshot`s (cancellable via generation supersession), viewport-bounded
  highlight (16 KB chunk + match-limit 64), multi-run `TextRun` shaping in `editor`, degraded mode
  (>4 MiB or >32 KiB line). `EditorSyntax` (scheduling + shaping seam) lives in `editor`; the
  engine is in `syntax`. **Deferred:** injections (multi-layer), multi-theme switching (Phase 5).
  **Gate held:** golden highlights per language; `prepaint_shapes_only_visible_rows` re-confirmed
  ≤16 with syntax active.
- **Phase 4 — Workspace, explorer, files.** ✓ **LANDED.** `fs` (L1): object-safe `FileSystemProvider`
  trait, `InMemoryFs`/`LocalFs` (`std::fs` + `notify` watcher + `trash`), pure arena `Workspace` with
  `flatten()` → `VisibleRow`s and an idempotent oracle-proptested `apply_events` diff. `workbench`
  (L5): a custom virtualizing explorer `Element` (O(visible) rows), keyboard nav + name-filter +
  mutations (create/rename/delete/reveal) with op↔watcher dedup, a `BufferStore` (one
  `Entity<Document>` per canonical path), `Pane` tab strips, a recursive `SplitView` (two views over
  one buffer), the `Workbench` root (explorer→pane wiring, composed `default_keymap`, off-thread
  Cmd-S save, live watcher pump), and the bin mounting it over a `LocalFs` workspace. **Gate met:**
  the open-folder→open→edit→split→save integration gate + per-task adversarial review on the
  keystones (tree diff, explorer virtualization, mutation dedup, split tree). **Deferred:** sticky
  folder headers (need an O(visible) ancestor-spine index), gitignore-by-default (`NoIgnore` for v1),
  inline rename/new-file widget, chunked large-file streaming.
- **Phase 5 — Search + commands + customization.** ✓ **LANDED.** `search` (L2): ripgrep-native
  `ContentSearch` (gitignore-aware, epoch-superseded, batch-streaming sink, deterministic sequential
  walk) + pure `nucleo` `FuzzyMatcher` + `file_candidates` enumeration over the loaded `Workspace`
  tree. `syntax::symbols`: additive `tags.scm` document-symbol extraction for 7 grammars (Rust, JS,
  Python, Go, C, PHP, TypeScript/TSX via a vendored augmented query); Json/Markdown/Html/Css return
  `[]`. `config` (L1): full `Config::load` deep-merge (bundled defaults → user → workspace TOML),
  friendly validation (`ConfigWarning`, never panics), `ThemeSet` multi-theme registry with bundled
  dark and light ("Daylight") themes, `Config::user_keymap_toml()` resolving the `KeymapSelector`,
  and `ConfigWatcher` hot-reload (debounced, cancel-on-drop). `commands` (L2): `CommandRegistry`
  (metadata-only, no closures), `WhenClause` evaluator over a `ContextKeys` snapshot, and a
  data-driven layered `Keymap` (TOML, last-layer-wins) with a bundled default migrating every
  hardcoded Phase-4 binding plus the new ⌘P/⌘K/⌘⇧F overlay. `workbench` surfaces: streamed
  content-search panel (`results_realized` epoch gate), reusable `FuzzyOverlay` powering Quick-Open
  ⌘P (files + symbols) and command palette ⌘K (when-filtered), `ContextKeys` updated by views on
  focus/selection change, data-driven keymap replacing all hardcoded bindings
  (`default_keymap_with_user` — bundled default + user layer), and live theme + keymap reload
  (`apply_reloaded_config` driven by the `ConfigWatcher` pump). Binary boot wiring: layered config
  load → user-keymap resolution → `bind_keys` → `Workbench::new` → `apply_reloaded_config` →
  file-watcher + config-watcher pumps started once.
  **Gate met:** search parity/ranking (ripgrep-native, deterministic oracle proptests); palette
  when-filter (WhenClause proptest, De Morgan's laws); rebinding end-to-end (user TOML layer parsed
  and registered at boot, live-reload re-applies); live theme/keymap reload (`ConfigWatcher` signal
  → `apply_reloaded_config` one authoritative path for boot and reload).
  **Deferred:** buffer-local ⌘F find-in-file → Phase 6 (D12); settings/keybinding GUI → Phase 6
  (D14); uneven tags-symbol coverage across grammars — Json/Markdown/Html/Css return `[]` (D4,
  grammar crates ship no `tags.scm`); progressive search-result streaming (today: await-then-drain
  via `results_realized` gate — results-as-found is a tracked follow-up); Quick-Open enumerates the
  currently-loaded (expanded) tree only — unloaded directories contribute no candidates.
- **Phase 5.1 — Review remediation.** ✓ **LANDED.** Closed the 90 findings from the Phases 1–5
  post-review (grade A−). Both HIGH defects resolved: the `when`-clause recursive-descent parser's
  unbounded stack growth on adversarial input is bounded by `MAX_WHEN_DEPTH = 64` (returning the
  typed `WhenParseError::TooDeep` rather than aborting); the two UI-thread allocation breaches in
  the picker (per-frame label clones) and the corpus (per-keystroke deep-clone) are eliminated via
  `Arc<[Candidate]>` refcount bumps and a view-owned `Rc<[PickerRow]>` borrowed by the element for
  the visible window only. WS-C adds the `bytes_shaped` work probe (editor `prepaint` ≤
  `visible_rows × MAX_LINE_BYTES`) and the three O(visible)-independence materialization probes
  (`picker_materialized`/`corpus_materialized`/`group_materialized`), plus degraded long-line
  shaping (a line past `MAX_LINE_BYTES` shapes a bounded prefix without panicking — caret/selection
  clamped to that prefix). WS-C also instruments cold-start (the `lini_core::coldstart` module with
  `ColdStartTimer`/`Milestone` records milestones up to first-paint). WS-D fixes the
  `compose`/`map_pos` cursor-projection correctness bug (an off-by-one in multi-edit anchor remapping
  exposed by proptest) and the quick_open epoch guard (the old `_epoch` field was inert; replaced
  with a live `EpochCell::install_if_current` gate matching the search panel). WS-E adds the
  `editor::diag` logging facade (`diag::info!/warn!/error!` macros, `diag::taken_logs()` drain) so
  all diagnostic output routes through one testable channel rather than bare `eprintln!` calls in
  view code. WS-F extracts the `workbench::virtualization` basis (shared `VirtualList` logic for
  explorer and overlay), collapses the two reload twins into a single `reconcile_config` path (the
  binary's config-watcher pump and tests drive the same method — no Window required), and removes the
  dead epoch scaffolding. WS-A additionally hardens the fs disk seam (`validate_child_name` rejects
  separator/`..`/NUL/absolute/multi-component names with `FsError::InvalidPath`), bounds the content-
  search compiled-regex size (named `MAX_REGEX_SIZE`/`MAX_DFA_SIZE` consts), bounds the undo history
  (`MAX_UNDO_ENTRIES`), the arena (`MAX_ARENA_NODES`), and the `flatten` recursion (iterative
  worklist), adds `Selection::new` validation, and confines keymap `Path` to the config dir. The
  in-crate Phase-5.1 DoD gate (`crates/workbench/src/integration_phase5_1.rs`, 7 tests) asserts the
  headline remediations end-to-end and runs in the normal `cargo xtask check`. **Gate held:**
  `cargo xtask check` green; pure-crate coverage ≥ 90% (core 97.42 %, text 97.22 %, fs 91.09 %,
  config 97.19 %, syntax 97.23 %, search 96.91 %, commands 99.49 %).
- **Phase 6 — Extension host + polish.** ✓ **LANDED.** `extension` (L3, GPU-free):
  manifest/registry/activation/capability/limits/host, with a frozen `lini.wit@0.1.0` (compat-pinned,
  guard-tested), a default-deny `GrantSet` for host imports, and a wasmtime sandbox enforcing an
  epoch-interrupt deadline plus a linear-memory cap. The `word-count` example runs through the REAL
  pipeline (activate → `read-text` → `set-status-item` = "5 words", `fs` denied) — **proven headlessly
  in `crates/extension/tests/host_integration.rs`** against the components built by
  `cargo xtask build-fixtures`; sandbox limits are proven by the `spin-and-grow` fixture (epoch
  interrupt + memory cap). Built-ins are contributions too: the bundled themes (dark + light) and the
  command set are loaded *through* the registry with a zero-drift gate vs the pre-change oracle.
  `workbench` chrome: a status bar (cursor position, language label, host-contributed
  `set-status-item` items), buffer-local ⌘F find-in-file (next/prev + match count), and AccessKit
  roles + labels across the chrome surfaces. **Gate:** `integration_phase6` (items 6–8: built-ins-as-
  contributions, status bar + ⌘F, a11y roles) + `host_integration` (items 4–5: the word-count
  pipeline + sandbox limits through the real host). **Deferred (post-v1):** a LIVE extension-host
  mount in the GUI (extensions are proven headlessly, not yet run in the running editor);
  marketplace / third-party install flow; rich / web views; a `net` allowlist + fuel metering fully
  wired; `set-selection` and multi-buffer edits.

**After v1:** **i2** minimap · LSP (autocomplete/diagnostics/semantic tokens) · git gutter/status;
**i3** integrated terminal · full third-party extension API + rich/web views + install flow; **i4**
the original design's deferred surfaces (AI, spaces, collaboration via an opt-in CRDT layer over the
rope) · Linux/Windows.

## 11. Risks & mitigations (from the research)

- **Premature native/WASM rewrite of hot paths** can be *slower* than staying in one language (VS
  Code abandoned its C++ buffer). → We are pure-native Rust with no JS↔native boundary; keep the
  editing hot path entirely in Rust; reserve WASM for *extensions*, not the buffer.
- **Async/RPC between UI and buffer** (Xi's #1 regret). → Buffer edits are synchronous on the UI
  thread; only LSP/search/I/O/plugins are isolated.
- **Exposing the view tree to extensions.** → Declarative contributions + mediated surfaces only;
  decided before the first plugin.
- **In-process / UI-thread extensions.** → Off-thread WASM, async host calls, resource limits.
- **Position-unit confusion.** → One `position` module; units never leak.
- **Long lines / huge files.** → Degraded mode + file-size guard ship in v1.
- **Naive search.** → ripgrep crates (prefilter) + `nucleo` on background threads + cancel-on-keystroke from v1.
- **Over-broad capability grants** (`*`). → Default-deny, narrow grants, loud wildcard warnings.
- **Premature CRDT / distributed core.** → Deferred to an opt-in layer over the rope until real
  multi-user collaboration is an actual requirement.
- **CR/LF correctness in the buffer.** → `ropey` enforces never-split-CRLF; pinned by tests.
- **GPUI standalone maturity / docs.** → Pin a version; wrap behind our own thin UI layer in `editor`
  so the framework stays swappable and our patterns stay clean.

## 12. Open items for implementation planning

- Exact GPUI pin/source and the thin wrapper boundary in `editor`.
- The `lini.wit` v0 surface (the minimal stable API the example extension exercises).
- The degraded-mode thresholds (named constants): long-line char cap, file-size cap.
- The default theme(s) and the token-name mapping carried over from `design-reference/`.
- The default keymap (macOS conventions).
- AccessKit integration depth for v1 (tree, tabs, palette, editor).

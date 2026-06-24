# `lini-config` — Charter (AGENTS.md)

## Purpose

The layered configuration loader **and** the theme model (L1). It owns three things:

1. **Layered config** — deep-merge bundled defaults → user (`~/Library/Application Support/lini/`) →
   workspace (`.lini/`) TOML so **workspace overrides user overrides defaults** on every leaf, then
   deserialize the merged table into a typed `Config` with **friendly, non-fatal validation**
   (warnings, never `panic`/`unwrap`). It exposes typed accessors for the general-settings table, the
   `active_theme` name, the resolved active `Theme`, the full `ThemeSet`, and the keymap selector
   that `commands`/`workbench` consume.
2. **The theme model** — `Theme` (a style table + a scope→`StyleId` index), `ResolvedStyle`, `Rgba`,
   longest-dotted-prefix scope resolution. It owns the `StyleId → concrete style` mapping; it is
   parser- and grammar-agnostic.
3. **Multi-theme registry (`ThemeSet`)** — holds multiple parsed themes keyed by name. Two bundled
   themes are always present: `"dark"` (VS Code dark baseline) and `"light"` (Daylight warm-light
   palette from the design-reference). User- or workspace-supplied `[themes.<name>]` entries in
   config are parsed and merged in at load time; malformed entries produce a `ConfigWarning` and are
   skipped, never panicking. `Config::active_theme()` returns the selected theme name;
   `Config::theme()` resolves it to a `&Theme`, falling back to the bundled dark theme (and emitting
   a `ConfigWarning::MissingTheme` at load time) if the name is missing.

It does NOT interpret settings values or parse keymaps (those are downstream / later Phase-5 tasks).
It DOES own a narrowly-scoped hot-reload watcher (`ConfigWatcher`, D8) over the config **locations**
— the only other I/O beyond the thin `load_from_dirs` bootstrap read. The watcher's debounce/coalesce
logic is a **pure** function; the `notify` thread is a thin effectful shim. The watcher only *signals*
a change; the reload + re-validate + install happens caller-side, off-thread.

## Public API contract

### Layered config

- `merge(base: &mut toml::Table, over: toml::Table)` — the pure deep-merge primitive: tables merge
  **recursively**; scalars and arrays **replace** wholesale (the over-layer wins). Pure, total, never
  panics. Applying it left-to-right is the layering law.
- `Config::load(defaults: &str, user: Option<&str>, workspace: Option<&str>) -> (Config, Vec<ConfigWarning>)`
  — the pure, headless core: parse each layer to a `toml::Table`, deep-merge them, deserialize into a
  typed `Config` with friendly validation. Does no I/O; never panics.
- `Config::load_from_dirs(defaults: &str, user_dir: Option<&Path>, workspace_dir: Option<&Path>) -> Result<(Config, Vec<ConfigWarning>), ConfigError>`
  — the thin `std::fs` wrapper: reads `config.toml` (`CONFIG_FILE_NAME`) from each dir and feeds the
  contents to `load`. A **missing** file is an absent layer (not an error); a file that exists but
  cannot be read is `ConfigError::Io`.
- `Config` accessors: `active_theme() -> &str` (default `"dark"`, see `DEFAULT_ACTIVE_THEME`),
  `settings() -> &toml::Table` (the general-settings section, passed through verbatim),
  `keymap() -> &KeymapSelector`. `Config: Default` yields the typed defaults.
- `KeymapSelector` — `Default` (built-in keymap) | `Path(PathBuf)` (external file) | `Inline(toml::Table)`.
- `GeneralSettings` — an optional strongly-typed serde view of `[settings]` with an `extra` flatten map
  capturing forward-compatible keys (downstream convenience; the canonical accessor is `settings()`).
- `ConfigError` (thiserror) — the I/O surface: `Io { path, source }` (a `load_from_dirs` read failed)
  and `Watch { path, message }` (a `ConfigWatcher` setup failed — never a panic).

### Hot-reload watcher (D8)

- `coalesce<T: Timestamp, E, I: IntoIterator<Item = (T, E)>>(events, window: Duration) -> Vec<ChangeSignal>`
  — the **pure**, clock-injected debounce core: consecutive events within `window` (`<= window`) are
  one burst → one signal; a gap `> window` starts a new burst. Never reads the clock; an empty stream
  yields none, a single event yields one. The associated payload `E` is ignored (a reload re-reads
  every layer anyway).
- `Timestamp` — the clock abstraction (`since(earlier) -> Duration`, saturating). `Instant` impls it
  for production; `VirtualMillis(u64)` impls it for headless tests (inject a virtual clock — no real
  sleeps).
- `ChangeSignal` — the opaque "config changed" notification (no path/kind: a reload is all-layer).
- `ChangeStream` — the cancel-on-drop receiver (`recv`/`try_recv`/`recv_timeout`), shaped exactly like
  `lini-fs`'s `WatchStream` so the workbench pumps it identically (Task 19, like `start_file_watcher`).
- `ConfigWatcher::watch(paths: &[PathBuf]) -> Result<(ConfigWatcher, ChangeStream), ConfigError>` —
  the effectful wiring: a `notify` watcher over `paths` on its **own OS thread**, debouncing via the
  same `DEBOUNCE_WINDOW` quiet-period the pure core models, forwarding one `ChangeSignal` per burst.
  Cancel-on-drop: dropping the `ConfigWatcher` tears down the `notify` watcher and ends the thread.
- `watch_existing(paths) -> Result<Option<(ConfigWatcher, ChangeStream)>, ConfigError>` — convenience
  for boot: skips not-yet-existing locations (e.g. a workspace with no `.lini/` yet); `Ok(None)` when
  none exist (not an error).
- `DEBOUNCE_WINDOW: Duration` — the named quiet-period window (75 ms, editor-standard 50–100 ms band).
- `ConfigWarning` (thiserror, `Clone + Eq`) — non-fatal findings: `LayerParse` (a layer's TOML failed
  to parse → skipped), `UnknownKey` (an unrecognized top-level key → ignored), `TypeMismatch` (a known
  key of the wrong type → degraded to default), `MissingTheme` (the active-theme name is not in the
  set → dark fallback), `UserThemeParse` (a `[themes.<name>]` entry failed to parse → skipped).

### Theme model

- `Rgba { r, g, b, a }` (8-bit channels) — `Rgba::rgb(r,g,b)` and `Rgba::parse(literal, scope) -> Result<Rgba, ThemeError>`.
- `ResolvedStyle { color, bold, italic, underline }` — derives `Default`.
- `Theme` with `resolve(scope: &str) -> StyleId` (longest-dotted-prefix, dot-boundary checked so `key`
  != `keyword`), `style(StyleId) -> &ResolvedStyle`, `style_count() -> usize`.
- `ThemeBuilder::new(default_style)` → `intern`, `scope`, `build`.
- `default_dark_theme() -> Theme` — the bundled dark theme (`themes/dark.toml`), parse error on the
  embedded constant is a documented-invariant `expect` (pinned by a unit test).
- `default_light_theme() -> Theme` — the bundled light ("Daylight") theme (`themes/light.toml`),
  same invariant as `default_dark_theme`.
- `ThemeError` (thiserror) for TOML parse / malformed color failures.

### Multi-theme registry

- `ThemeSet` — holds a `BTreeMap<String, Theme>`. `ThemeSet::bundled()` (crate-internal) pre-loads
  `"dark"` and `"light"`; `ThemeSet::empty()` (`pub`) returns a set with NO themes, for the
  `lini-extension` contribution bridge that supplies them itself (so the bundled themes are not
  double-loaded). `insert(name: String, theme: Theme)` (`pub`) inserts/overwrites a theme by name —
  the same seam the user-`[themes]` loader and the contribution bridge populate through.
  `themes() -> &BTreeMap<String, Theme>` exposes all entries. `resolve(name) -> (&Theme,
  Option<ConfigWarning>)` returns the named theme or the bundled dark fallback + `MissingTheme`.
- `parse_theme(&str) -> Result<Theme, ThemeError>` (`pub`, re-exported from the crate root) — the
  ONE theme-table parser shared by the bundled-theme constructors, the user-`[themes]` loader, and
  the `lini-extension` contribution bridge (a scope is a `"#rrggbb"` string or a
  `{ fg, bold, italic, underline }` table). Sharing it keeps the contribution path and the
  user-`[themes]` path on one parser + one warning shape.
- `THEME_NAME_DARK` / `THEME_NAME_LIGHT` — named constants for the bundled theme keys.
- `Config::themes() -> &BTreeMap<String, Theme>` — all themes in the active `ThemeSet`.
- `Config::theme() -> &Theme` — the resolved active theme (silent fallback to dark at call time;
  `MissingTheme` warning is emitted at load time by `Config::load`).
- `ConfigWarning::MissingTheme { name }` — the named active theme is not in the set; dark used.
- `ConfigWarning::UserThemeParse { name, message }` — a user-supplied `[themes.<name>]` entry
  failed to parse; it is skipped.

## Allowed dependencies

- `lini-core` (L0 — `StyleId`)
- `toml` (TOML parsing), `serde` (with `derive`, for the typed schema), `thiserror` (errors)
- `notify` (the `ConfigWatcher` hot-reload watcher, D8 — the same pinned unit `lini-fs` uses; `notify`
  is NOT the `lini-fs` crate, so this is no layering violation — `config` stays L1 → core)
- dev: `proptest`, `tempfile` (the `load_from_dirs` fixtures + the watcher integration test)

## Invariants

- **Layering law:** `merge` makes the over-layer win on every leaf; tables recurse, scalars/arrays
  replace. `load` applies it `defaults → user → workspace`, so workspace wins.
- **Never panics / never aborts:** a malformed layer degrades to the lower already-merged layers + one
  `ConfigWarning`; an unknown key is dropped + a warning; a type-mismatched known key falls back to its
  default + a warning. A malformed user-supplied theme is skipped + `UserThemeParse`. A missing
  active-theme name falls back to dark + `MissingTheme`. `load` ALWAYS returns a usable `Config`. No
  `unwrap`/`expect` outside tests.
- A **missing** config file is an absent layer, not an error; only an unreadable existing file errors.
- **Headless:** the pure `load` core does no I/O; only `load_from_dirs` reads, and it reads its OWN
  bootstrap config files (the config dirs live outside the workspace provider's root). `lini-config` is
  L1 → core and CANNOT depend on `lini-fs`.
- Theme model: index 0 of every `Theme` is `StyleId::DEFAULT`'s style; `resolve` is total
  (longest-dotted-prefix with a dot-boundary check); bundled themes are embedded `&str` constants.
- **Watcher (D8):** the debounce/coalesce core is **pure** (clock injected via `Timestamp`; never
  reads the clock) and the `notify` thread is a thin effectful shim — one signal per quiescent burst,
  cancel-on-drop, typed `ConfigError::Watch` on setup failure (never a panic). The config + `fs`
  watchers cover **disjoint roots**; the workspace `.lini/` overlap is the **explorer's** concern to
  filter out of its tree, NOT this crate's — `ConfigWatcher` just watches the roots it is handed.
- A `ThemeSet` built via `bundled()` (the `Config` path) is always non-empty: it inserts both
  `"dark"` and `"light"` unconditionally. The `pub` `empty()` constructor is the deliberate
  exception — the `lini-extension` contribution bridge starts empty and `insert`s every contributed
  theme (`dark`/`light` included) before any `resolve`, restoring the dark-fallback invariant.
  The `[themes]` top-level TOML key is a recognized key (no `UnknownKey` warning) and is processed
  after `from_merged` by `load_user_themes`.

## Patterns

`merge` is a recursive table walk. `Config::from_merged` deserializes the merged table **per known key**
(not all-or-nothing) so one bad value degrades only that key. Unknown top-level keys warn but known keys
still apply; keys inside `[settings]` are deliberately opaque pass-through data (not warned). `Theme`
holds `styles: Vec<ResolvedStyle>` + `scopes: BTreeMap<String, StyleId>`; resolution is an
`rfind('.')`-driven prefix walk with a boundary check.

## Anti-patterns

- Do NOT depend on `lini-fs`, `syntax`, `text`, or GPUI; `config` knows nothing about grammars or the
  workspace provider — it reads its own bootstrap files directly.
- Do NOT `panic`/`unwrap`/`expect` on user input — degrade to a default + a `ConfigWarning`.
- Do NOT interpret settings values, parse keymaps, or resolve themes-as-data here (downstream / later
  Phase-5 tasks); expose only the typed selectors.
- Do NOT read theme files from disk at runtime — all bundled themes are embedded via `include_str!`.

## How to extend

New bundled themes: add a `themes/<name>.toml` file (same scope/role key structure as `dark.toml`),
embed it with `include_str!` in `default_theme.rs`, add a `default_<name>_theme()` constructor, and
insert it in `ThemeSet::bundled()`. See `docs/workflows/add-a-theme.md` for full guidance.

New typed config keys: add a match arm in `Config::from_merged` (with a `TypeMismatch` degrade) and
a proptest.

**Extension/contribution bridge (Phase 6, built-ins-as-contributions):** `ThemeSet::insert` and
`ThemeSet::empty` are `pub`, and `parse_theme` is re-exported at the crate root (`pub use`),
specifically so `lini-extension` can populate a `ThemeSet` from registry THEME contributions without
double-loading the bundled pair. The `testing` Cargo feature (feature-gated `ThemeSet::bundled_for_test()`)
exposes the bundled set for cross-crate no-drift oracle tests. The bundled-set path
(`ThemeSet::bundled()`) remains `pub(crate)` for `lini_config`'s own non-registry callers and MUST
NOT be made `pub`. Do not widen these further without updating `crates/extension/AGENTS.md`.

## Tests

Deep-merge precedence proptests (workspace > user > defaults on every leaf; empty over-layer = identity;
disjoint layers union). Friendly-validation units: a malformed layer degrades + exactly one warning,
never panics; unknown-key warns but known keys deserialize; type-mismatch degrades + warns; a
fully-specified merged table round-trips to the expected typed `Config`. Theme model: longest-dotted-
prefix proptest, bundled dark + light parse/resolve (every canonical scope resolved in both),
`StyleId`↔style round-trip. Multi-theme: `ThemeSet::bundled` contains both themes; `Config::theme()`
returns the selected theme; a `Config` with an unknown active-theme emits exactly one `MissingTheme`
warning and falls back to dark; user-theme override round-trip; malformed user theme warns + skips.
Watcher (D8): the pure `coalesce` core modeled over an injected event stream + virtual clock — a
burst of N events within the window collapses to ONE signal, gaps `> window` produce distinct signals,
empty → none, single → one, exact-window boundary stays one burst; a signal-count proptest against a
gap-counting oracle. One temp-dir integration test (gated, real short sleep) that a real write yields
a debounced signal and that dropping the watcher stops the thread; a `notify` setup failure surfaces
`ConfigError::Watch`, never a panic. Coverage ≥90%, the pure part headless.

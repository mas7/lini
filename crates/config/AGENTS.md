# `lini-config` — Charter (AGENTS.md)

## Purpose

The layered configuration loader **and** the theme model (L1). It owns two things:

1. **Layered config** — deep-merge bundled defaults → user (`~/Library/Application Support/lini/`) →
   workspace (`.lini/`) TOML so **workspace overrides user overrides defaults** on every leaf, then
   deserialize the merged table into a typed `Config` with **friendly, non-fatal validation**
   (warnings, never `panic`/`unwrap`). It exposes typed accessors for the general-settings table, the
   `active_theme` name, and the keymap selector that `commands`/`workbench` consume.
2. **The theme model** — `Theme` (a style table + a scope→`StyleId` index), `ResolvedStyle`, `Rgba`,
   longest-dotted-prefix scope resolution, and one bundled default dark theme (embedded TOML). It owns
   the `StyleId → concrete style` mapping; it is parser- and grammar-agnostic.

It does NOT interpret settings values, parse keymaps, resolve themes-as-data / multi-theme selection,
or run the hot-reload watcher (those are downstream / later Phase-5 tasks). It is pure and headless:
the only I/O is the thin `load_from_dirs` bootstrap read of its own config files.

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
- `ConfigError` (thiserror) — the `load_from_dirs` I/O surface (`Io { path, source }`).
- `ConfigWarning` (thiserror, `Clone + Eq`) — non-fatal findings: `LayerParse` (a layer's TOML failed
  to parse → skipped), `UnknownKey` (an unrecognized top-level key → ignored), `TypeMismatch` (a known
  key of the wrong type → degraded to default).

### Theme model (unchanged)

- `Rgba { r, g, b, a }` (8-bit channels) — `Rgba::rgb(r,g,b)` and `Rgba::parse(literal, scope) -> Result<Rgba, ThemeError>`.
- `ResolvedStyle { color, bold, italic, underline }` — derives `Default`.
- `Theme` with `resolve(scope: &str) -> StyleId` (longest-dotted-prefix, dot-boundary checked so `key`
  != `keyword`), `style(StyleId) -> &ResolvedStyle`, `style_count() -> usize`.
- `ThemeBuilder::new(default_style)` → `intern`, `scope`, `build`.
- `default_dark_theme() -> Theme` — the bundled dark theme (`themes/dark.toml`), parse error on the
  embedded constant is a documented-invariant `expect` (pinned by a unit test).
- `ThemeError` (thiserror) for TOML parse / malformed color failures.

## Allowed dependencies

- `lini-core` (L0 — `StyleId`)
- `toml` (TOML parsing), `serde` (with `derive`, for the typed schema), `thiserror` (errors)
- dev: `proptest`, `tempfile` (the `load_from_dirs` fixtures)

## Invariants

- **Layering law:** `merge` makes the over-layer win on every leaf; tables recurse, scalars/arrays
  replace. `load` applies it `defaults → user → workspace`, so workspace wins.
- **Never panics / never aborts:** a malformed layer degrades to the lower already-merged layers + one
  `ConfigWarning`; an unknown key is dropped + a warning; a type-mismatched known key falls back to its
  default + a warning. `load` ALWAYS returns a usable `Config`. No `unwrap`/`expect` outside tests.
- A **missing** config file is an absent layer, not an error; only an unreadable existing file errors.
- **Headless:** the pure `load` core does no I/O; only `load_from_dirs` reads, and it reads its OWN
  bootstrap config files (the config dirs live outside the workspace provider's root). `lini-config` is
  L1 → core and CANNOT depend on `lini-fs`.
- Theme model: index 0 of every `Theme` is `StyleId::DEFAULT`'s style; `resolve` is total
  (longest-dotted-prefix with a dot-boundary check); the bundled theme is an embedded `&str`.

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
- Do NOT read theme files from disk at runtime — the default theme is embedded.

## How to extend

New bundled themes / the TOML schema: see `docs/workflows/add-a-theme.md`. New typed config keys: add a
match arm in `Config::from_merged` (with a `TypeMismatch` degrade) and a proptest.

## Tests

Deep-merge precedence proptests (workspace > user > defaults on every leaf; empty over-layer = identity;
disjoint layers union). Friendly-validation units: a malformed layer degrades + exactly one warning,
never panics; unknown-key warns but known keys deserialize; type-mismatch degrades + warns; a
fully-specified merged table round-trips to the expected typed `Config`. Theme model: longest-dotted-
prefix proptest, bundled-theme parse/resolve, `StyleId`↔style round-trip. Coverage ≥90%, headless.

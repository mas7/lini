# `lini-config` — Charter (AGENTS.md)

## Purpose

The themes-only theme model (L1): `Theme` (a style table + a scope→`StyleId` index), `ResolvedStyle`,
`Rgba`, longest-dotted-prefix scope resolution, and one bundled default dark theme (embedded TOML).
It owns the `StyleId → concrete style` mapping; it is parser- and grammar-agnostic. It does NOT own
user/layered settings, multiple themes, live reload, keymaps, or any UI (all Phase 5).

## Public API contract

- `Rgba { r, g, b, a }` (8-bit channels) — a parsed `#rrggbb`/`#rrggbbaa` color; `Rgba::rgb(r,g,b)`
  and `Rgba::parse(literal, scope) -> Result<Rgba, ThemeError>`.
- `ResolvedStyle { color: Rgba, bold: bool, italic: bool, underline: bool }` — derives `Default`.
- `Theme` with `resolve(scope: &str) -> lini_core::StyleId` (longest-dotted-prefix, dot-boundary
  checked so `key` != `keyword`) and `style(StyleId) -> &ResolvedStyle`; `capture_names(...)`-free
  (the editor builds the HighlightMap, passing `Theme::resolve` as the resolver).
- `ThemeBuilder::new(default_style) -> ThemeBuilder` — accumulates de-duplicated styles;
  `intern(ResolvedStyle) -> StyleId`, `scope(&str, StyleId)`, `build() -> Theme`.
- `Theme` additionally exposes `style_count() -> usize` (the number of distinct resolved styles).
- `default_dark_theme() -> Theme` — the bundled dark theme embedded as `themes/dark.toml`; covers
  the canonical Helix-baseline scope set (spec §7). Parsed via `toml::Table`; parse error on the
  embedded constant is a documented-invariant `expect` (pinned by a unit test, never a runtime input).
- `parse_theme(src: &str) -> Result<Theme, ThemeError>` — parses an arbitrary TOML theme string;
  used in tests and (future) user-supplied themes.
- `ThemeError` (thiserror) for TOML parse / malformed color failures.

## Allowed dependencies

- `lini-core` (L0 — `StyleId`)
- `toml` (theme parsing), `thiserror` (errors)
- dev: `proptest`

## Invariants

- Index 0 of every `Theme`'s style table is `StyleId::DEFAULT`'s `ResolvedStyle` (the foreground
  fallback); `style(StyleId::DEFAULT)` always returns it.
- `resolve` does longest-dotted-prefix with a dot-boundary check: a scope matches a key only at a
  dot boundary, so `keyword` does NOT match a `key` entry (copy Zed `SyntaxTheme::highlight_id`).
- Pure and headless: no GPUI, no I/O at runtime (the bundled theme is an embedded `&str`).
- Total: an unknown scope resolves to `StyleId::DEFAULT`, never panics.

## Patterns

`Theme` holds `styles: Vec<ResolvedStyle>` (indexed by `StyleId`) + `scopes: BTreeMap<String,
StyleId>`. Distinct resolved styles are de-duplicated to a `StyleId` at load. Resolution is a
`rfind('.')`-driven prefix walk with a boundary check.

## Anti-patterns

- Do NOT add user/layered settings, multiple themes, or live reload (Phase 5 `config`).
- Do NOT depend on `syntax`, `text`, or GPUI; `config` knows nothing about grammars.
- Do NOT read theme files from disk at runtime — the default theme is embedded.

## How to extend

New bundled themes / the TOML schema: see `docs/workflows/add-a-theme.md`.

## Tests

proptest the longest-dotted-prefix resolution (`function.builtin.static` → `function.builtin` →
`function`; `key` != `keyword`); unit-test that the bundled theme parses and resolves the canonical
scope set; `StyleId`↔style round-trip. Coverage ≥90%, headless.

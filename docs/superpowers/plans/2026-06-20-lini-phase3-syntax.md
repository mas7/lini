# Lini Phase 3 — Syntax Highlighting Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Render tree-sitter syntax colors in the visible viewport — parsed incrementally off-thread on Snapshots (cancel-on-keystroke by version), highlighted viewport-first via a raw QueryCursor, fed as multiple TextRuns per line into the existing EditorElement — without dropping below 120Hz.

**Architecture:** A new pure `syntax` crate (L2) + a themes-only `config` crate (L1); `StyleId` in `core` keeps `syntax` theme-agnostic; the `editor` (L4) joins them. Off-thread parse on gpui's background executor; the per-line token cache drives multi-TextRun shaping.

**Tech Stack:** Rust 2021, tree-sitter 0.26 (ABI 15) + 11 grammar crates, ropey, gpui (editor only), proptest, criterion.

---

## File Structure

| File | Tasks that touch it | Create / Modify |
|---|---|---|
| `crates/core/src/lib.rs` | 1 (`StyleId` re-export) | Modify |
| `crates/core/src/style.rs` | 1 (`StyleId`) | **Create** (task 1) |
| `crates/core/AGENTS.md` | 1 (Public API contract) | Modify |
| `crates/config/Cargo.toml` | 2 (scaffold), 3–4 (deps) | **Create** (task 2) |
| `crates/config/AGENTS.md` | 2–4 (charter), 16 (finalize) | **Create** (task 2) |
| `crates/config/src/lib.rs` | 2 (module tree), 3–4 (re-exports) | **Create** (task 2) |
| `crates/config/src/theme.rs` | 3 (`Rgba`/`ResolvedStyle`/`Theme`/`resolve`/`style`) | **Create** (task 3) |
| `crates/config/src/default_theme.rs` | 4 (`default_dark_theme()`) | **Create** (task 4) |
| `crates/config/themes/dark.toml` | 4 (embedded TOML) | **Create** (task 4) |
| `crates/text/src/buffer.rs` | 5 (`Snapshot::chunk_at_byte`) | Modify |
| `crates/text/src/rope_ops.rs` | 5 (`chunk_at_byte` over `&Rope`) | Modify |
| `crates/text/AGENTS.md` | 5 (Public API contract) | Modify |
| `crates/syntax/Cargo.toml` | 6 (scaffold + tree-sitter dep), 7 (rust grammar), 15 (10 grammars) | **Create** (task 6) |
| `crates/syntax/AGENTS.md` | 6–10 (charter), 16 (finalize) | **Create** (task 6) |
| `crates/syntax/src/lib.rs` | 6 (module tree), 7–10/15 (re-exports) | **Create** (task 6) |
| `crates/syntax/src/language.rs` | 7 (`LanguageId`/registry/grammar adapter), 15 (10 grammars) | **Create** (task 7) |
| `crates/syntax/src/edit.rs` | 8 (`input_edit_from_change`) | **Create** (task 8) |
| `crates/syntax/src/parse.rs` | 9 (`Syntax`/`reparse`) | **Create** (task 9) |
| `crates/syntax/src/highlight.rs` | 10 (`HighlightMap`/`highlight`/`TokenCache`/`TokenRun`) | **Create** (task 10) |
| `crates/syntax/src/degraded.rs` | 14 (byte/line thresholds) | **Create** (task 14) |
| `crates/editor/Cargo.toml` | 11 (`syntax`+`config` deps) | Modify |
| `crates/editor/src/syntax_state.rs` | 11 (editor-held parse state + off-thread spawn) | **Create** (task 11) |
| `crates/editor/src/view.rs` | 11 (drive parse on edit), 13 (theme/lang from binary) | Modify |
| `crates/editor/src/document.rs` | 11 (expose `ChangeSet` from `apply`/last edit if needed) | Modify (if needed) |
| `crates/editor/src/element.rs` | 12 (multi-`TextRun` prepaint + INT-1 fix) | Modify |
| `crates/editor/AGENTS.md` | 11–12 (charter), 16 (finalize) | Modify |
| `crates/editor/benches/frametime.rs` | 14 (real prepaint+paint frametime bench; rename microbenches) | Modify |
| `crates/lini/src/main.rs` | 13 (load theme + language by extension) | Modify |
| `crates/lini/AGENTS.md` | 13 (theme/language wiring) | Modify |
| `xtask/src/preflight.rs` | 2 (`config` row in `CRATE_DEPS`/`LAYERS`), 6 (`syntax` row + `config`→`editor` arrow) | Modify |
| `AGENTS.md` (root) | 1/2/6 (index gains `config`/`syntax`; `editor` arrow gains `config`), 16 (reconciled) | Modify |
| `Cargo.toml` (workspace) | 6 (`tree-sitter` + rust grammar), 15 (10 grammars) | Modify |
| `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` | 16 (§10 Phase-3 status) | Modify |
| `docs/book/src/architecture.md` | 16 (`syntax`/`config` crates land) | Modify |
| `README.md` | 16 (status → Phase 3) | Modify |
| `.github/workflows/ci.yml` | 16 (11-grammar build-time note / cache) | Modify |

---

## Prerequisites & cross-cutting notes

**Read first (binding contract):** the approved spec
`docs/superpowers/specs/2026-06-20-lini-phase3-syntax-design.md` (§4 crates/layering, §5–§10 engine,
§11 public-API delta, §13 definition of done, §16 plan shape) and the research brief
`docs/superpowers/research/2026-06-20-tree-sitter-syntax-brief.md` (the CURRENT tree-sitter 0.26 API
shapes). When the two disagree, the **spec governs the what**; the **brief governs the exact
tree-sitter signature**.

**tree-sitter 0.26 API shapes used verbatim across tasks** (from the brief — confirm against
`docs.rs/tree-sitter/0.26` in the first task that touches each):

```rust
// Grammar consumption (modern LanguageFn const, NOT the legacy fn language()):
let lang: tree_sitter::Language = tree_sitter::Language::from(tree_sitter_rust::LANGUAGE);
parser.set_language(&lang)?;                          // -> Result<(), LanguageError>

// Incremental edit (singular; loop for multiple):
old_tree.edit(&tree_sitter::InputEdit {
    start_byte, old_end_byte, new_end_byte,          // usize
    start_position, old_end_position, new_end_position, // tree_sitter::Point { row, column } (0-based)
});

// Rope/chunked parse with cancellation (the removed parse_with is replaced by parse_with_options):
//   pub fn parse_with_options<T: AsRef<[u8]>, F: FnMut(usize, Point) -> T>(
//       &mut self, callback: &mut F, old_tree: Option<&Tree>, options: Option<ParseOptions<'_>>,
//   ) -> Option<Tree>
// callback(byte_offset, position) -> &[u8] (the rope chunk at byte_offset; empty slice = EOF).
// ParseOptions { progress_callback: Option<&mut dyn FnMut(&ParseState) -> ControlFlow<()>> };
//   return ControlFlow::Break(()) to abort -> parse_with_options returns None.
//   NOTE: set_timeout_micros / set_cancellation_flag are GONE in 0.26 — do NOT use them.

// Viewport highlight (raw QueryCursor; NOT tree-sitter-highlight):
let mut cursor = tree_sitter::QueryCursor::new();
cursor.set_byte_range(viewport);        // Range<usize>
cursor.set_match_limit(MATCH_LIMIT);    // bounded per-frame work
let mut matches = cursor.captures(&query, tree.root_node(), text_provider);
```

**Const-naming adapter quirks** (brief §2 — handled in task 7's `grammar()` adapter, extended in 15):
language const is `LANGUAGE` except TypeScript (`LANGUAGE_TYPESCRIPT` / `LANGUAGE_TSX`), PHP
(`LANGUAGE_PHP` / `LANGUAGE_PHP_ONLY`), markdown (`tree-sitter-md`, split `LANGUAGE` /
`INLINE_LANGUAGE`); highlights-query const is `HIGHLIGHTS_QUERY` (rust/json/python/go/ts/html/css)
vs `HIGHLIGHT_QUERY` singular (js/c). Markdown is `tree-sitter-md`, **not** `tree-sitter-markdown`.

**Charter-first / create-first hook:** every new crate is scaffolded with `cargo xtask new-crate
<name>`, which writes `crates/<name>/AGENTS.md` from the template FIRST (so the create-first hook is
satisfied before any source edit). The author then fills the charter (removing the "Copy this file
to" banner) before adding source. After the charter exists, commit messages may mention
`crates/<name>/` freely. `cargo xtask preflight` flags an unfilled template.

**Lints honored in every task:** no `unwrap()`/`expect()` in non-test code (errors via `thiserror`
`Result`; `anyhow` only at the binary edge); rustdoc on every `pub` item; named `const`s for
behavioral literals (no magic values). Test modules carry
`#![allow(clippy::unwrap_used, clippy::expect_used)]` as the existing crates do.

**Run commands.** Per task: `cargo test -p <crate>` (the task's tests), then the workspace gate
`cargo xtask check` (fmt + clippy + test + preflight) before the Commit step. Each Commit step is a
Conventional Commit (scope = crate name) whose body ends EXACTLY with:
`Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>`.

**Build order rationale (spec §16):** prove the pipeline end-to-end on **Rust only** (tasks 1–14),
then fan out the other 10 grammars (task 15), then reconcile docs/CI (task 16).

---

## Task 1 — `core::StyleId`

**Files:** `crates/core/src/style.rs` (create), `crates/core/src/lib.rs`, `crates/core/AGENTS.md`.

Add the pure value type that keeps `syntax` theme-agnostic (spec §4, §11; D6): `syntax` maps grammar
captures → `StyleId`; `config` maps `StyleId` → color. `StyleId` is a plain `u32` newtype with
`DEFAULT = 0` = unstyled.

### Steps

- [ ] **1.1 Failing test first.** Create `crates/core/src/style.rs` with only the test module so it
  fails to compile (the type does not exist yet):

```rust
//! `StyleId` — the theme-agnostic style handle (spec §4, D6).

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_zero_and_roundtrips() {
        assert_eq!(StyleId::DEFAULT, StyleId(0));
        assert_eq!(StyleId::DEFAULT.get(), 0);
        let s = StyleId(7);
        assert_eq!(s.get(), 7);
        assert_ne!(s, StyleId::DEFAULT);
    }
}
```

Run `cargo test -p lini-core style` → expected: **compile error** (`StyleId` not found). That is the
red step.

- [ ] **1.2 Implement `StyleId`.** Prepend to `crates/core/src/style.rs`:

```rust
/// A theme-agnostic handle to a resolved text style. `syntax` produces `StyleId`s (capture →
/// `StyleId` via an injected resolver); `config` maps each `StyleId` to a concrete style. Keeping
/// this in `core` means `syntax` never depends on `config` (spec D6 — the layering refinement).
///
/// `StyleId::DEFAULT` (= 0) means "unstyled": the editor paints it with its foreground color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StyleId(pub u32);

impl StyleId {
    /// The unstyled / default style. Index 0 of any theme's style table is reserved for it.
    pub const DEFAULT: StyleId = StyleId(0);

    /// The raw index into a theme's style table.
    pub fn get(self) -> u32 {
        self.0
    }
}

impl Default for StyleId {
    /// `StyleId::DEFAULT` (unstyled).
    fn default() -> Self {
        StyleId::DEFAULT
    }
}
```

- [ ] **1.3 Re-export from `core`.** Add to `crates/core/src/lib.rs` (after the `position` block):

```rust
pub mod style;
pub use style::StyleId;
```

- [ ] **1.4 Update the core charter.** In `crates/core/AGENTS.md`, under **## Public API contract**,
  add a sentence: `StyleId(u32)` (+ `StyleId::DEFAULT` = 0 = unstyled) — a theme-agnostic style
  handle; `syntax` produces them, `config` resolves them (spec D6). No new dependency (still L0).

- [ ] **1.5 Run + commit.** `cargo test -p lini-core` (green) then `cargo xtask check` (green).
  Commit:

```
feat(core): add StyleId value type for theme-agnostic styling

A plain u32 newtype (StyleId::DEFAULT = 0 = unstyled) so syntax maps
grammar captures -> StyleId and config maps StyleId -> color, keeping
syntax theme-agnostic (Phase 3 spec D6). No new dependency.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 2 — Scaffold `config` (L1) charter-first + governance

**Files:** `crates/config/{Cargo.toml,AGENTS.md,src/lib.rs}` (via `new-crate`),
`xtask/src/preflight.rs`, `AGENTS.md` (root).

`config` is the themes-only L1 crate (spec §4, D1; full layered settings stay Phase 5). This task
only scaffolds it, fills the charter, and wires governance so `config → core` is allowed.

### Steps

- [ ] **2.1 Scaffold charter-first.** From the repo root:

```
cargo xtask new-crate config
```

Expected: creates `crates/config/{Cargo.toml,src/lib.rs,AGENTS.md}` (charter from the template) and
inserts `- config — crates/config/AGENTS.md` under the root `AGENTS.md` "Crate index". `cargo xtask
preflight` now FAILS with a "template" violation for `config` — that is the create-first pressure;
fill the charter in 2.2.

- [ ] **2.2 Author the `config` charter** (replaces the template — remove the "Copy this file to"
  banner). Write `crates/config/AGENTS.md`:

```markdown
# `lini-config` — Charter (AGENTS.md)

## Purpose

The themes-only theme model (L1): `Theme` (a style table + a scope→`StyleId` index), `ResolvedStyle`,
`Rgba`, longest-dotted-prefix scope resolution, and one bundled default dark theme (embedded TOML).
It owns the `StyleId → concrete style` mapping; it is parser- and grammar-agnostic. It does NOT own
user/layered settings, multiple themes, live reload, keymaps, or any UI (all Phase 5).

## Public API contract

- `Rgba { r, g, b, a }` (8-bit channels) — a parsed `#rrggbb`/`#rrggbbaa` color.
- `ResolvedStyle { color: Rgba, bold: bool, italic: bool, underline: bool }`.
- `Theme` with `resolve(scope: &str) -> lini_core::StyleId` (longest-dotted-prefix, dot-boundary
  checked so `key` != `keyword`) and `style(StyleId) -> &ResolvedStyle`; `capture_names(...)`-free
  (the editor builds the HighlightMap, passing `Theme::resolve` as the resolver).
- `default_dark_theme() -> Theme` — the bundled dark theme parsed from embedded TOML.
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
```

- [ ] **2.3 Convert the manifest.** Replace `crates/config/Cargo.toml`:

```toml
[package]
name = "lini-config"
version = "0.0.0"
edition.workspace = true
license.workspace = true

[lints]
workspace = true

[dependencies]
lini-core = { path = "../core" }
toml = { workspace = true }
thiserror = { workspace = true }

[dev-dependencies]
proptest = { workspace = true }
```

- [ ] **2.4 Module tree.** Replace `crates/config/src/lib.rs`:

```rust
//! `lini-config` — the themes-only theme model. See `AGENTS.md` for this crate's charter.

mod theme;
pub use theme::{Rgba, ResolvedStyle, Theme, ThemeError};

mod default_theme;
pub use default_theme::default_dark_theme;
```

(`theme.rs` and `default_theme.rs` are created in tasks 3–4; this will not compile until then, so do
NOT run a build between this step and task 3 — or stub the two modules with empty files and fill them
in tasks 3–4. Prefer: create empty `theme.rs`/`default_theme.rs` now with just the `pub`-item
skeletons so `cargo check -p lini-config` parses.)

- [ ] **2.5 Governance — add `config` to preflight.** In `xtask/src/preflight.rs`:
  - `CRATE_DEPS` already contains `("config", &["core"])` (line ~265) and `LAYERS` already contains
    `("config", 1)` (line ~321). **Verify** they are present; if so, no edit needed beyond confirming.
    (The Phase-0 governance tables pre-listed every planned crate. If `config` is absent, add
    `("config", &["core"])` to `CRATE_DEPS` and `("config", 1)` to `LAYERS`.)
  - Add a preflight unit test asserting `config → core` is allowed and a forbidden edge is flagged.
    Append to the `tests` module in `preflight.rs`:

```rust
    #[test]
    fn config_may_depend_on_core_only() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "config", &["core"]); // L1 -> L0 allowed
        let vs = check_layering_only(root);
        assert!(
            !vs.iter().any(|v| v.0.contains("crate `config`") && v.0.contains("not allowed")),
            "config->core should be allowed, got {vs:?}"
        );
    }
```

- [ ] **2.6 Run + commit.** `cargo xtask preflight` (expect `preflight: ok` once the charter is
  filled), `cargo test -p xtask`, `cargo check -p lini-config`. Commit:

```
feat(config): scaffold the themes-only config crate (L1)

Charter-first scaffold of crates/config -> core for Phase 3 theming.
Adds the manifest (toml + thiserror), the module tree, and a preflight
test that config -> core is the only allowed internal edge.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 3 — `config`: theme model

**Files:** `crates/config/src/theme.rs`.

The theme model: `Rgba`, `ResolvedStyle`, `Theme` (`Vec<ResolvedStyle>` style table +
`BTreeMap<String, StyleId>` scope index), `resolve` (longest-dotted-prefix, dot-boundary checked),
`style`. Proptest the prefix resolution (spec §7, §12; brief §7).

### Steps

- [ ] **3.1 Failing test first.** Create `crates/config/src/theme.rs` with the resolution tests
  before the impl:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::StyleId;

    /// A tiny hand-built theme: keyword (1), keyword.control (2), function (3).
    fn fixture() -> Theme {
        let mut b = ThemeBuilder::new(ResolvedStyle::default());
        let kw = b.intern(ResolvedStyle { color: Rgba::rgb(0xc5, 0x86, 0xc0), ..Default::default() });
        let kwc = b.intern(ResolvedStyle { color: Rgba::rgb(0x56, 0x9c, 0xd6), bold: true, ..Default::default() });
        let func = b.intern(ResolvedStyle { color: Rgba::rgb(0xdc, 0xdc, 0xaa), ..Default::default() });
        b.scope("keyword", kw);
        b.scope("keyword.control", kwc);
        b.scope("function", func);
        b.build()
    }

    #[test]
    fn longest_dotted_prefix_resolves() {
        let t = fixture();
        // exact + child fall back to longest dotted prefix.
        assert_eq!(t.resolve("keyword.control"), t.resolve("keyword.control"));
        assert_ne!(t.resolve("keyword.control"), t.resolve("keyword"));
        assert_eq!(t.resolve("keyword.control.conditional"), t.resolve("keyword.control"));
        assert_eq!(t.resolve("function.builtin"), t.resolve("function"));
        // unknown -> DEFAULT.
        assert_eq!(t.resolve("nonsense"), StyleId::DEFAULT);
    }

    #[test]
    fn dot_boundary_prevents_substring_match() {
        let t = fixture();
        // "key" must NOT match the "keyword" entry — only a dot boundary counts.
        assert_eq!(t.resolve("key"), StyleId::DEFAULT);
    }

    #[test]
    fn style_roundtrips_styleid() {
        let t = fixture();
        let id = t.resolve("keyword.control");
        assert!(t.style(id).bold);
        assert_eq!(t.style(StyleId::DEFAULT), &ResolvedStyle::default());
    }

    proptest::proptest! {
        #[test]
        fn resolve_is_total_and_prefix_consistent(scope in "[a-z]{1,8}(\\.[a-z]{1,8}){0,4}") {
            let t = fixture();
            let id = t.resolve(&scope);                  // never panics
            // The child of any resolvable scope resolves to the same id (longest-prefix is stable).
            let child = format!("{scope}.x");
            proptest::prop_assert_eq!(t.resolve(&child), id);
        }
    }
}
```

Run `cargo test -p lini-config theme` → **compile error** (red).

- [ ] **3.2 Implement the model.** Prepend to `crates/config/src/theme.rs`:

```rust
//! The theme model: colors, resolved styles, and the scope → `StyleId` index (spec §7).

use lini_core::StyleId;
use std::collections::BTreeMap;

/// Errors building a theme from TOML.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ThemeError {
    /// The embedded/parsed TOML was not valid.
    #[error("theme TOML is invalid: {0}")]
    Toml(String),
    /// A color literal was not `#rrggbb` or `#rrggbbaa`.
    #[error("invalid color literal {literal:?} for scope {scope:?}")]
    Color {
        /// The offending color string.
        literal: String,
        /// The scope it was attached to.
        scope: String,
    },
}

/// An 8-bit-per-channel RGBA color parsed from a `#rrggbb` / `#rrggbbaa` literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rgba {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel (`0xff` = opaque).
    pub a: u8,
}

impl Rgba {
    /// An opaque color from RGB channels.
    pub fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 0xff }
    }

    /// Parse a `#rrggbb` or `#rrggbbaa` literal. `scope` is only used to build a precise error.
    pub fn parse(literal: &str, scope: &str) -> Result<Self, ThemeError> {
        let hex = literal.strip_prefix('#').unwrap_or(literal);
        let err = || ThemeError::Color { literal: literal.to_string(), scope: scope.to_string() };
        let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2).ok_or_else(err)?, 16).map_err(|_| err());
        match hex.len() {
            6 => Ok(Self { r: byte(0)?, g: byte(2)?, b: byte(4)?, a: 0xff }),
            8 => Ok(Self { r: byte(0)?, g: byte(2)?, b: byte(4)?, a: byte(6)? }),
            _ => Err(err()),
        }
    }
}

/// A concrete style a `StyleId` resolves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResolvedStyle {
    /// Foreground color.
    pub color: Rgba,
    /// Bold weight.
    pub bold: bool,
    /// Italic slant.
    pub italic: bool,
    /// Underline decoration.
    pub underline: bool,
}

/// A theme: a style table indexed by `StyleId` + a scope → `StyleId` index.
#[derive(Debug, Clone)]
pub struct Theme {
    styles: Vec<ResolvedStyle>,
    scopes: BTreeMap<String, StyleId>,
}

impl Theme {
    /// Resolve a tree-sitter capture scope (e.g. `keyword.control`) to a `StyleId` via longest
    /// dotted-prefix fallback, dot-boundary checked so `key` does not match `keyword`. An unknown
    /// scope resolves to `StyleId::DEFAULT`.
    pub fn resolve(&self, scope: &str) -> StyleId {
        let mut probe = scope;
        loop {
            if let Some(&id) = self.scopes.get(probe) {
                return id;
            }
            // Strip the last `.segment`; the remaining `probe` is a strict dotted prefix, so the
            // boundary check is implicit (we only ever look up whole dot-delimited prefixes).
            match probe.rfind('.') {
                Some(dot) => probe = &probe[..dot],
                None => return StyleId::DEFAULT,
            }
        }
    }

    /// The concrete style for a `StyleId` (index 0 = the default/foreground style).
    pub fn style(&self, id: StyleId) -> &ResolvedStyle {
        self.styles.get(id.get() as usize).unwrap_or(&self.styles[0])
    }

    /// The number of styles in the table (for tests / cache sizing).
    pub fn style_count(&self) -> usize {
        self.styles.len()
    }
}

/// Accumulates de-duplicated styles into a `StyleId` table while building a `Theme`. `StyleId(0)` is
/// always the supplied default style.
pub struct ThemeBuilder {
    styles: Vec<ResolvedStyle>,
    scopes: BTreeMap<String, StyleId>,
}

impl ThemeBuilder {
    /// Start a builder with `default_style` interned at `StyleId::DEFAULT`.
    pub fn new(default_style: ResolvedStyle) -> Self {
        Self { styles: vec![default_style], scopes: BTreeMap::new() }
    }

    /// Intern a style, returning its `StyleId` (de-duplicating identical styles).
    pub fn intern(&mut self, style: ResolvedStyle) -> StyleId {
        if let Some(i) = self.styles.iter().position(|s| *s == style) {
            return StyleId(i as u32);
        }
        let id = StyleId(self.styles.len() as u32);
        self.styles.push(style);
        id
    }

    /// Map a scope string to an interned `StyleId`.
    pub fn scope(&mut self, scope: &str, id: StyleId) {
        self.scopes.insert(scope.to_string(), id);
    }

    /// Finalize the theme.
    pub fn build(self) -> Theme {
        Theme { styles: self.styles, scopes: self.scopes }
    }
}
```

> NOTE (the boundary check): because we only ever `scopes.get(probe)` on whole dotted prefixes
> (`keyword.control` → `keyword`), `key` is never a probe of `keyword`, so `dot_boundary_prevents_
> substring_match` passes without a separate check. The test pins this; keep it.

- [ ] **3.3 Run + commit.** `cargo test -p lini-config` (green), `cargo xtask check`. Commit:

```
feat(config): theme model with longest-dotted-prefix scope resolution

Rgba/ResolvedStyle/Theme + a ThemeBuilder that interns de-duplicated
styles into a StyleId table; resolve() walks dotted prefixes (key !=
keyword) and falls back to StyleId::DEFAULT. Proptested.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 4 — `config`: bundled dark theme

**Files:** `crates/config/src/default_theme.rs`, `crates/config/themes/dark.toml`.

An embedded TOML default dark theme parsed into a `Theme` via `default_dark_theme()`, covering the
canonical scope set (spec §7: Helix baseline). Maps `design-reference` token names onto the canonical
set.

### Steps

- [ ] **4.1 Author the embedded TOML.** Create `crates/config/themes/dark.toml`. Dotted keys quoted;
  a bare `"#rrggbb"` is fg-only, a table is `{ fg = "#..", bold = true }`. Cover the canonical scopes
  (spec §7):

```toml
# Lini bundled dark theme (Phase 3). Canonical Helix-baseline scope set (spec §7).
# A bare string = fg only; a table = { fg, bold, italic, underline }.
keyword = "#c586c0"
"keyword.control" = { fg = "#c586c0" }
"keyword.operator" = "#c586c0"
function = "#dcdcaa"
"function.builtin" = "#dcdcaa"
"function.method" = "#dcdcaa"
"function.macro" = { fg = "#dcdcaa", italic = true }
type = "#4ec9b0"
"type.builtin" = "#4ec9b0"
string = "#ce9178"
"string.escape" = "#d7ba7d"
comment = { fg = "#6a9955", italic = true }
"comment.line" = { fg = "#6a9955", italic = true }
"comment.block.doc" = { fg = "#6a9955", italic = true }
constant = "#569cd6"
"constant.builtin" = "#569cd6"
"constant.numeric" = "#b5cea8"
variable = "#9cdcfe"
"variable.parameter" = "#9cdcfe"
"variable.member" = "#9cdcfe"
punctuation = "#d4d4d4"
"punctuation.delimiter" = "#d4d4d4"
"punctuation.bracket" = "#ffd700"
operator = "#d4d4d4"
namespace = "#4ec9b0"
attribute = "#9cdcfe"
tag = "#569cd6"
label = "#c8c8c8"
constructor = "#4ec9b0"
```

- [ ] **4.2 Failing test first.** Create `crates/config/src/default_theme.rs` with tests before impl:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::StyleId;

    #[test]
    fn bundled_theme_parses_and_resolves_canonical_scopes() {
        let t = default_dark_theme();
        for scope in ["keyword", "keyword.control", "function.builtin", "type", "string.escape",
                      "comment.block.doc", "constant.numeric", "variable.parameter",
                      "punctuation.bracket", "operator", "namespace", "tag", "constructor"] {
            assert_ne!(t.resolve(scope), StyleId::DEFAULT, "{scope} should resolve to a real style");
        }
        // comment is italic per the TOML table form.
        assert!(t.style(t.resolve("comment")).italic);
        // a child falls back to its dotted parent.
        assert_eq!(t.resolve("keyword.control.conditional"), t.resolve("keyword.control"));
    }
}
```

Run `cargo test -p lini-config default_theme` → **compile error** (red).

- [ ] **4.3 Implement the parser.** Prepend to `crates/config/src/default_theme.rs`:

```rust
//! The bundled default dark theme (embedded TOML → `Theme`).

use crate::theme::{ResolvedStyle, Rgba, Theme, ThemeBuilder, ThemeError};

/// The embedded dark theme source (parsed once on call).
const DARK_TOML: &str = include_str!("../themes/dark.toml");

/// Parse the bundled dark theme. Panics only on a malformed *bundled* theme — which is a build-time
/// invariant covered by the unit test, never a runtime input — so the binary edge uses the
/// `Result`-returning [`parse_theme`] for any externally-sourced TOML later.
pub fn default_dark_theme() -> Theme {
    #[allow(clippy::expect_used, reason = "the bundled theme is a build-time constant, pinned by a unit test")]
    parse_theme(DARK_TOML).expect("bundled dark theme must parse")
}

/// Parse a theme from TOML. Each entry is either a `"#rrggbb"` string (fg only) or a table
/// `{ fg, bold, italic, underline }`. Returns `ThemeError` on malformed TOML or a bad color.
fn parse_theme(src: &str) -> Result<Theme, ThemeError> {
    let table: toml::Table = src.parse().map_err(|e: toml::de::Error| ThemeError::Toml(e.to_string()))?;
    let mut b = ThemeBuilder::new(ResolvedStyle::default());
    for (scope, value) in &table {
        let style = parse_style(scope, value)?;
        let id = b.intern(style);
        b.scope(scope, id);
    }
    Ok(b.build())
}

/// Parse one scope's value (string fg, or a table with optional modifiers).
fn parse_style(scope: &str, value: &toml::Value) -> Result<ResolvedStyle, ThemeError> {
    match value {
        toml::Value::String(s) => Ok(ResolvedStyle { color: Rgba::parse(s, scope)?, ..Default::default() }),
        toml::Value::Table(t) => {
            let color = match t.get("fg").and_then(|v| v.as_str()) {
                Some(s) => Rgba::parse(s, scope)?,
                None => Rgba::default(),
            };
            let flag = |k: &str| t.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
            Ok(ResolvedStyle { color, bold: flag("bold"), italic: flag("italic"), underline: flag("underline") })
        }
        _ => Err(ThemeError::Color { literal: value.to_string(), scope: scope.to_string() }),
    }
}
```

> VERIFY: `toml = "1.1"` (workspace) — confirm `toml::Table`, `toml::Value::{String,Table}`, and
> `str::parse::<toml::Table>()` exist in 1.1 (they do in 0.8+; the workspace pins 1.1). If the
> `toml` API differs, adjust `parse_theme` accordingly (the shape — parse to a table, branch on
> value kind — is stable).

- [ ] **4.4 Run + commit.** `cargo test -p lini-config` (green), `cargo xtask check`. Commit:

```
feat(config): bundle a default dark theme (embedded TOML)

themes/dark.toml covers the canonical Helix-baseline scope set;
default_dark_theme() parses it into a Theme (string = fg, table =
{ fg, bold, italic, underline }). Pinned by a parse+resolve test.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 5 — `text::Snapshot::chunk_at_byte`

**Files:** `crates/text/src/rope_ops.rs`, `crates/text/src/buffer.rs`, `crates/text/AGENTS.md`.

Add `chunk_at_byte(byte) -> (&str, usize)` (the chunk + its start byte) so `syntax`'s parser callback
can feed the rope chunk-by-chunk without slurping the whole file (spec §5, §11). ropey 1.6.1's
`Rope::chunk_at_byte(byte) -> (&str, usize, usize, usize)` returns `(chunk, chunk_byte_idx,
chunk_char_idx, chunk_line_idx)` — we keep the chunk and the byte index, drop the rest.

### Steps

- [ ] **5.1 Failing test first.** Add to the `tests` module in `crates/text/src/buffer.rs`:

```rust
    #[test]
    fn chunk_at_byte_returns_chunk_and_start() {
        let b = Buffer::new("hello world");
        let snap = b.snapshot();
        let (chunk, start) = snap.chunk_at_byte(0);
        assert!(start == 0);
        assert!(chunk.starts_with("hello")); // a small doc is one chunk
        // The chunk at byte 6 contains byte 6, and start <= 6 < start + chunk.len().
        let (chunk6, start6) = snap.chunk_at_byte(6);
        assert!(start6 <= 6 && 6 < start6 + chunk6.len());
    }

    proptest::proptest! {
        #[test]
        fn chunks_concatenate_to_text_and_contain_their_byte(
            doc in "[a-zé€😀\n ]{0,400}", probe in 0usize..400
        ) {
            let b = Buffer::new(&doc);
            let snap = b.snapshot();
            // 1) Walking chunk-by-chunk from 0 reconstructs the whole text.
            let mut acc = String::new();
            let mut at = 0usize;
            while at < snap.len_bytes() {
                let (chunk, start) = snap.chunk_at_byte(at);
                proptest::prop_assert!(start <= at);
                acc.push_str(&chunk[at - start..]);
                at = start + chunk.len();
            }
            proptest::prop_assert_eq!(acc, doc.clone());
            // 2) For any in-range byte, the returned chunk contains it.
            if probe < snap.len_bytes() {
                let (chunk, start) = snap.chunk_at_byte(probe);
                proptest::prop_assert!(start <= probe && probe < start + chunk.len());
            }
        }
    }
```

Run `cargo test -p lini-text chunk_at_byte` → **compile error** (red).

- [ ] **5.2 Implement over `&Rope`.** Add to `crates/text/src/rope_ops.rs`:

```rust
/// The rope chunk containing `byte`, with the chunk's start byte. For a one-past-the-end `byte`
/// ropey returns the last chunk (we clamp to `len_bytes` first, matching the other total accessors).
/// Used by `syntax`'s parser callback to feed the rope chunk-by-chunk (no whole-document `String`).
pub(crate) fn chunk_at_byte(rope: &Rope, byte: usize) -> (&str, usize) {
    let byte = byte.min(rope.len_bytes());
    let (chunk, chunk_byte_idx, _chunk_char_idx, _chunk_line_idx) = rope.chunk_at_byte(byte);
    (chunk, chunk_byte_idx)
}
```

- [ ] **5.3 Expose on `Snapshot`.** Add to `crates/text/src/buffer.rs` `impl Snapshot` (after
  `byte_slice`):

```rust
    /// The rope chunk containing `byte`, plus that chunk's start byte (total; clamps). The chunk is
    /// a borrowed `&str`; concatenating the chunks from 0 reconstructs the text. Feeds the
    /// tree-sitter chunked parse callback without materializing the whole document.
    pub fn chunk_at_byte(&self, byte: usize) -> (&str, usize) {
        crate::rope_ops::chunk_at_byte(&self.rope, byte)
    }
```

- [ ] **5.4 Update the text charter.** In `crates/text/AGENTS.md` under **## Public API contract**,
  add: `Snapshot::chunk_at_byte(byte) -> (&str, usize)` (chunk + its start byte; total/clamping) —
  the zero-copy accessor for `syntax`'s parser callback (spec §5, §11).

- [ ] **5.5 Run + commit.** `cargo test -p lini-text` (green), `cargo xtask check`. Commit:

```
feat(text): add Snapshot::chunk_at_byte for the parser callback

(&str, usize) = the rope chunk containing `byte` + its start byte, over
ropey's chunk_at_byte (total/clamping). Lets syntax feed tree-sitter
chunk-by-chunk with no whole-document String. Proptested (chunks
concatenate to text; the chunk at a byte contains it).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 6 — Scaffold `syntax` (L2) charter-first + governance

**Files:** `crates/syntax/{Cargo.toml,AGENTS.md,src/lib.rs}` (via `new-crate`),
`xtask/src/preflight.rs`, `AGENTS.md` (root), `Cargo.toml` (workspace).

Scaffold the parse/highlight engine crate; add `syntax → core,text` (already an AGENTS.md arrow) to
governance; and apply spec **D6** — ADD `config` to the `editor` arrow (the one Constitution change
this phase needs). Pin `tree-sitter = "0.26"` in the workspace.

### Steps

- [ ] **6.1 Scaffold charter-first.** `cargo xtask new-crate syntax`. Fill the charter (remove the
  banner) — `crates/syntax/AGENTS.md`:

```markdown
# `lini-syntax` — Charter (AGENTS.md)

## Purpose

The pure, headless syntax engine (L2): the language registry + bundled grammars + highlight queries;
per-buffer incremental tree-sitter parsing on `Snapshot`s; the off-thread, `Send` reparse + viewport
highlight; the per-line token cache; the `HighlightMap` builder. It is **theme-agnostic** — it maps
grammar captures to `lini_core::StyleId` via an injected resolver, never importing `config`. It owns
NO scheduling (the editor spawns the reparse), NO gpui, NO theme/color knowledge, NO injections
(single-layer; injections deferred — spec D7).

## Public API contract

- `LanguageId` (an enum of the bundled languages) and `language_for_path(path: &Path) ->
  Option<LanguageId>` (extension → language).
- `grammar(LanguageId) -> (tree_sitter::Language, &'static str)` — the language + its highlights
  query source (the const-naming adapter).
- `Syntax { tree, language, parsed_version }` (the per-buffer state) with `tree()`, `language()`,
  `edit(&InputEdit)`, `set_tree(Tree, version)`.
- `input_edit_from_change(change, before, after) -> Vec<tree_sitter::InputEdit>`.
- `reparse(text: &Snapshot, old: Option<&Tree>, lang, cancelled: &dyn Fn() -> bool) -> Option<Tree>`
  — the pure, `Send` function the editor spawns off-thread.
- `HighlightMap(Arc<[StyleId]>)` with `build(capture_names, resolve)` + `get`.
- `highlight(tree, text, viewport, &HighlightMap) -> TokenCache`; `TokenCache` (per visible row:
  `Vec<TokenRun>`), `TokenRun { style: StyleId, len: u32 }`.
- Degraded-mode thresholds (`should_highlight(snapshot) -> bool`).
- `SyntaxError` (thiserror) for grammar load / query compile failures.

## Allowed dependencies

- `lini-core` (L0 — `StyleId`, `Point`)
- `lini-text` (L1 — `Snapshot`, `ChangeSet`, `chunk_at_byte`, `byte_to_point`)
- `tree-sitter` (0.26, ABI 15) + the bundled grammar crates (one locked unit — never floated)
- dev: `proptest`

## Invariants

- Pure & `Send`: `reparse`/`highlight` take a `Snapshot` (never the live buffer) and contain no
  gpui, no I/O, no clock. Cancellation is a `&dyn Fn() -> bool` closure (the editor checks a
  generation counter), wired through `ParseOptions::progress_callback -> ControlFlow::Break`.
- `InputEdit` is minted from the SAME `ChangeSet` applied to the text (byte AND row/col from
  `Snapshot::byte_to_point`), so the offsets cannot drift (a mismatch silently corrupts the tree).
- The parser reads the rope chunk-by-chunk via `Snapshot::chunk_at_byte` — never a whole-document
  `String`.
- Viewport-first: `highlight` uses a raw `QueryCursor::set_byte_range(viewport)` +
  `set_match_limit(MATCH_LIMIT)`, NOT `tree-sitter-highlight`.
- `HighlightMap` is built ONCE per (grammar, theme); `get(capture_id)` is O(1), `DEFAULT` past end.
- Single-layer only (a `Vec<Layer>` of one); injections deferred (spec D7).
- tree-sitter core + every grammar are pinned together; ABI compatibility is integration-tested.

## Patterns

Raw `QueryCursor` over an incrementally-`edit`ed `Tree`. The const-naming adapter papers over grammar
inconsistencies (`LANGUAGE` vs `LANGUAGE_TYPESCRIPT`/`_PHP`; `HIGHLIGHTS_QUERY` vs `HIGHLIGHT_QUERY`).
A `TextProvider` over the rope chunks feeds `QueryCursor::captures`.

## Anti-patterns

- Do NOT import `config` or any color/theme type — `syntax` is theme-agnostic (spec D6).
- Do NOT use `tree-sitter-highlight` (no viewport / no incremental — research §3).
- Do NOT use `set_timeout_micros`/`set_cancellation_flag` (removed in 0.26) — use the progress
  callback.
- Do NOT call gpui, read files, or read a clock; the editor owns scheduling.
- Do NOT slurp the whole document into a `String` to parse.

## How to extend

New languages: `docs/workflows/add-a-language.md` (add the crate + a registry row + a golden test).
New themes are a `config` concern, not here.

## Tests

Golden highlight tests per language (known snippet → expected `(StyleId/capture, span)` runs over a
viewport); the keystone proptest **incremental reparse == full reparse**; `input_edit_from_change`
correctness vs the applied `ChangeSet`; `HighlightMap` build/get; degraded-mode threshold;
always-cancelled `reparse` → `None`. Coverage ≥90%, headless.
```

- [ ] **6.2 Pin `tree-sitter` + the rust grammar in the workspace.** Append to `Cargo.toml`
  `[workspace.dependencies]` (after the gpui block). Pin core + grammars together as one locked unit
  (spec D5, brief §2/§8). The other 10 grammars are added in task 15.

```toml
# Syntax highlighting (Phase 3). tree-sitter core + grammars are pinned as ONE locked unit (ABI 15,
# accepts 13-15); NEVER float a grammar via `cargo update` (an ABI mismatch panics at set_language).
# Grammars vendor generated C compiled by their build.rs + cc (needs a C compiler — CI already has
# one for gpui). The other 10 grammars land in task 15, pinned to versions confirmed ABI-compatible.
tree-sitter      = "0.26"
tree-sitter-rust = "0.24"   # VERIFY the latest ABI-15 build at implementation time
```

> VERIFY at implementation time: the exact `tree-sitter-rust` version whose vendored grammar is built
> for ABI 13–15 against `tree-sitter 0.26`. Run `cargo tree -p lini-syntax` after adding it and parse
> a snippet (task 9.x) to confirm no `LanguageError::Version` panic. The brief says modern crates
> export `LANGUAGE: LanguageFn` + `HIGHLIGHTS_QUERY` — re-confirm the rust crate's const names.

- [ ] **6.3 Manifest + module tree.** Replace `crates/syntax/Cargo.toml`:

```toml
[package]
name = "lini-syntax"
version = "0.0.0"
edition.workspace = true
license.workspace = true

[lints]
workspace = true

[dependencies]
lini-core = { path = "../core" }
lini-text = { path = "../text" }
tree-sitter = { workspace = true }
tree-sitter-rust = { workspace = true }

[dev-dependencies]
proptest = { workspace = true }
```

Replace `crates/syntax/src/lib.rs`:

```rust
//! `lini-syntax` — the pure, headless syntax engine. See `AGENTS.md` for this crate's charter.

mod language;
pub use language::{grammar, language_for_path, LanguageId, SyntaxError};

mod edit;
pub use edit::input_edit_from_change;

mod parse;
pub use parse::{reparse, Syntax};

mod highlight;
pub use highlight::{highlight, HighlightMap, TokenCache, TokenRun};

mod degraded;
pub use degraded::should_highlight;
```

(Stub each module with its `pub` skeleton so `cargo check -p lini-syntax` parses before tasks 7–10/14
fill them.)

- [ ] **6.4 Governance — `syntax` row + the `config → editor` arrow (spec D6).** In
  `xtask/src/preflight.rs`:
  - `CRATE_DEPS` already has `("syntax", &["core", "text"])` and `("editor", &["core", "text",
    "syntax", "commands"])`. **Edit the `editor` row to add `"config"`**:
    `("editor", &["core", "text", "syntax", "config", "commands"])`. (`LAYERS` already lists
    `("syntax", 2)` and `("editor", 4)`.)
  - Add a preflight test that `editor → config` is now allowed and `syntax → config` is still
    forbidden (syntax stays theme-agnostic):

```rust
    #[test]
    fn editor_may_depend_on_config_but_syntax_may_not() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "text", &["core"]);
        crate_with_dep(root, "config", &["core"]);
        crate_with_dep(root, "syntax", &["core", "text"]);
        crate_with_dep(root, "editor", &["core", "text", "syntax", "config"]); // D6: config allowed
        let vs = check_layering_only(root);
        assert!(
            !vs.iter().any(|v| v.0.contains("crate `editor`") && v.0.contains("not allowed")),
            "editor->config should be allowed (spec D6), got {vs:?}"
        );
        // syntax must NOT be allowed to depend on config (theme-agnostic).
        crate_with_dep(root, "syntax", &["core", "text", "config"]);
        let vs2 = check_layering_only(root);
        assert!(
            vs2.iter().any(|v| v.0.contains("crate `syntax`") && v.0.contains("config") && v.0.contains("not allowed")),
            "syntax->config must be forbidden, got {vs2:?}"
        );
    }
```

- [ ] **6.5 Update the root Constitution arrow (spec D6).** In `AGENTS.md` "The layering law" block,
  change the `editor` line to:
  `L4 editor                        -> core, text, syntax, config, commands, gpui`
  and add a one-line note under the block: *Phase 3 (D6): `config` joins `editor`'s allowed set —
  the editor renders themed text; `StyleId` in `core` keeps `syntax` theme-agnostic so there is no
  `syntax↔config` edge.*

- [ ] **6.6 Run + commit.** `cargo xtask preflight` (`preflight: ok`), `cargo test -p xtask`,
  `cargo check -p lini-syntax`. Commit:

```
feat(syntax): scaffold the syntax engine crate + wire the config->editor arrow

Charter-first scaffold of crates/syntax -> core,text with tree-sitter
0.26 + tree-sitter-rust pinned as one locked unit. Applies spec D6:
config joins editor's allowed deps (preflight + Constitution), while
syntax stays theme-agnostic (a forbidden syntax->config edge is tested).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 7 — `syntax`: language registry (Rust only first)

**Files:** `crates/syntax/src/language.rs`.

`LanguageId`, `language_for_path`, and the `grammar()` const-naming adapter — Rust only for now
(spec §9, §16; brief §2). Test the Rust language loads (no ABI panic) + extension mapping.

### Steps

- [ ] **7.1 Failing test first.** Create `crates/syntax/src/language.rs` with tests before impl:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use std::path::Path;

    #[test]
    fn rust_extension_maps_to_rust() {
        assert_eq!(language_for_path(Path::new("foo/bar.rs")), Some(LanguageId::Rust));
        assert_eq!(language_for_path(Path::new("noext")), None);
        assert_eq!(language_for_path(Path::new("foo.unknown")), None);
    }

    #[test]
    fn rust_grammar_loads_without_abi_panic() {
        let (lang, query_src) = grammar(LanguageId::Rust);
        // set_language must accept the grammar (no LanguageError::Version) ...
        let mut parser = tree_sitter::Parser::new();
        parser.set_language(&lang).expect("rust grammar ABI-compatible with tree-sitter 0.26");
        // ... and its highlights query must compile.
        let query = tree_sitter::Query::new(&lang, query_src).expect("rust highlights query compiles");
        assert!(query.capture_names().len() > 0);
    }
}
```

Run `cargo test -p lini-syntax language` → **compile error** (red).

- [ ] **7.2 Implement the registry.** Prepend to `crates/syntax/src/language.rs`:

```rust
//! The language registry: extension → `LanguageId` → `(Language, highlights query)`. The const
//! adapter papers over grammar-crate naming inconsistencies (spec §9; brief §2).

use std::path::Path;

/// Errors from the language layer (grammar load / query compile).
#[derive(Debug, thiserror::Error)]
pub enum SyntaxError {
    /// A grammar's ABI is incompatible with the pinned tree-sitter core.
    #[error("grammar for {language:?} is ABI-incompatible: {source}")]
    Abi {
        /// Which language failed.
        language: LanguageId,
        /// The underlying tree-sitter error.
        #[source]
        source: tree_sitter::LanguageError,
    },
    /// A highlights query failed to compile.
    #[error("highlights query for {language:?} failed to compile: {source}")]
    Query {
        /// Which language failed.
        language: LanguageId,
        /// The underlying tree-sitter error.
        #[source]
        source: tree_sitter::QueryError,
    },
}

/// A bundled language. The fan-out task (15) adds the other 10 variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LanguageId {
    /// Rust.
    Rust,
}

/// Map a path's extension to a bundled language, or `None` if unrecognized.
pub fn language_for_path(path: &Path) -> Option<LanguageId> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("rs") => Some(LanguageId::Rust),
        _ => None,
    }
}

/// The tree-sitter `Language` + its highlights-query source for `id`. The const adapter selects the
/// right (possibly oddly-named) consts per grammar crate (spec §9; brief §2).
pub fn grammar(id: LanguageId) -> (tree_sitter::Language, &'static str) {
    match id {
        LanguageId::Rust => (
            tree_sitter::Language::from(tree_sitter_rust::LANGUAGE),
            tree_sitter_rust::HIGHLIGHTS_QUERY,
        ),
    }
}
```

> VERIFY: `tree_sitter_rust::LANGUAGE` (a `LanguageFn`) and `tree_sitter_rust::HIGHLIGHTS_QUERY`
> (`&str`) — confirm these const names on the pinned `tree-sitter-rust` version. If the crate exports
> `language()` (legacy) instead, use `tree_sitter::Language::from(tree_sitter_rust::language())` or
> the crate's documented const. The test `rust_grammar_loads_without_abi_panic` is the gate.

- [ ] **7.3 Run + commit.** `cargo test -p lini-syntax language` (green), `cargo xtask check`. Commit:

```
feat(syntax): language registry with the Rust grammar + const adapter

LanguageId/language_for_path + grammar() returning (Language,
highlights_query) via the const-naming adapter; Rust loads without an
ABI panic and its query compiles (tested). SyntaxError carries ABI +
query-compile failures. Other languages land in the fan-out task.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 8 — `syntax`: InputEdit minting

**Files:** `crates/syntax/src/edit.rs`.

`input_edit_from_change(change, before, after) -> Vec<tree_sitter::InputEdit>` using
`Snapshot::byte_to_point` for the `Point` offsets, so byte AND row/col come from the same change
applied to the text (spec §5; research §1 — drift silently corrupts the tree).

### Steps

- [ ] **8.1 Failing test first.** Create `crates/syntax/src/edit.rs` with tests before impl:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::{Buffer, Origin, Transaction};

    /// Apply `range`-replace `text` to `before` and return (before_snap, after_snap, change).
    fn edit(src: &str, range: std::ops::Range<usize>, text: &str)
        -> (lini_text::Snapshot, lini_text::Snapshot, lini_text::ChangeSet)
    {
        let mut b = Buffer::new(src);
        let before = b.snapshot();
        let tx = Transaction::edit(b.len_bytes(), range, text, Origin::Type).unwrap();
        let change = b.apply(tx).unwrap();
        (before, b.snapshot(), change)
    }

    #[test]
    fn insert_yields_matching_input_edit() {
        let (before, after, change) = edit("foo\nbar", 4..4, "X"); // insert at row1 col0
        let edits = input_edit_from_change(&change, &before, &after);
        assert_eq!(edits.len(), 1);
        let e = &edits[0];
        assert_eq!(e.start_byte, 4);
        assert_eq!(e.old_end_byte, 4);
        assert_eq!(e.new_end_byte, 5);
        assert_eq!(e.start_position, tree_sitter::Point { row: 1, column: 0 });
        assert_eq!(e.new_end_position, tree_sitter::Point { row: 1, column: 1 });
    }

    proptest::proptest! {
        #[test]
        fn input_edit_byte_offsets_bracket_the_change(
            src in "[a-z\n]{0,40}", text in "[a-z\n]{0,5}", at in 0usize..40
        ) {
            let len = src.len();
            let at = at.min(len);
            // snap to a char boundary (ascii here, so always a boundary; kept for clarity).
            let (before, after, change) = edit(&src, at..at, &text);
            let edits = input_edit_from_change(&change, &before, &after);
            // For a pure insert: exactly one edit, start==old_end==at, new_end==at+text.len().
            if !text.is_empty() {
                proptest::prop_assert_eq!(edits.len(), 1);
                let e = &edits[0];
                proptest::prop_assert_eq!(e.start_byte, at);
                proptest::prop_assert_eq!(e.old_end_byte, at);
                proptest::prop_assert_eq!(e.new_end_byte, at + text.len());
                // points agree with the snapshots' byte_to_point.
                let sp = before.byte_to_point(e.start_byte);
                proptest::prop_assert_eq!(e.start_position.row, sp.row);
                proptest::prop_assert_eq!(e.start_position.column, sp.col);
            }
        }
    }
}
```

Run `cargo test -p lini-syntax edit` → **compile error** (red).

- [ ] **8.2 Implement.** Prepend to `crates/syntax/src/edit.rs`:

```rust
//! Minting `tree_sitter::InputEdit`s from a `text::ChangeSet`, at the single conversion site (spec
//! §5). Byte AND row/col both come from the same change applied to the text, so they cannot drift.

use lini_text::{ChangeSet, Snapshot};

/// Convert a `ChangeSet` (applied to `before`, yielding `after`) into the `tree_sitter::InputEdit`s
/// tree-sitter needs to interpolate the old tree before reparsing. The `Point` offsets are taken
/// from each snapshot's `byte_to_point` so they describe the SAME edit as the byte offsets — a
/// mismatch would silently corrupt the tree.
///
/// Phase-3 edits are single contiguous replacements (one `Transaction`), so this returns a 1-element
/// vec for a non-empty change and an empty vec for a no-op. The `Vec` return shape accommodates a
/// future multi-section change without an API break.
pub fn input_edit_from_change(
    change: &ChangeSet,
    before: &Snapshot,
    after: &Snapshot,
) -> Vec<tree_sitter::InputEdit> {
    let (start, old_end, new_end) = changed_byte_range(change, before, after);
    if start == old_end && old_end == new_end {
        return Vec::new(); // a no-op change (no bytes inserted or removed)
    }
    let to_point = |snap: &Snapshot, byte: usize| {
        let p = snap.byte_to_point(byte);
        tree_sitter::Point { row: p.row, column: p.col }
    };
    vec![tree_sitter::InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: to_point(before, start),
        old_end_position: to_point(before, old_end),
        new_end_position: to_point(after, new_end),
    }]
}

/// The `(start_byte, old_end_byte, new_end_byte)` of a single contiguous change. Derived from the
/// common prefix/suffix of `before`/`after` bounded by the change's old/new lengths so it is exact
/// for the single-replacement edits Phase 3 produces.
fn changed_byte_range(change: &ChangeSet, before: &Snapshot, after: &Snapshot) -> (usize, usize, usize) {
    let old_len = change.old_len();
    let new_len = change.new_len();
    debug_assert_eq!(old_len, before.len_bytes());
    debug_assert_eq!(new_len, after.len_bytes());
    // Common prefix length.
    let mut start = 0usize;
    let max_prefix = old_len.min(new_len);
    while start < max_prefix {
        let (cb, sb) = before.chunk_at_byte(start);
        let (ca, sa) = after.chunk_at_byte(start);
        if cb.as_bytes()[start - sb] != ca.as_bytes()[start - sa] {
            break;
        }
        start += 1;
    }
    // Common suffix length (not overlapping the prefix).
    let mut suffix = 0usize;
    let max_suffix = max_prefix - start;
    while suffix < max_suffix {
        let bi = old_len - 1 - suffix;
        let ai = new_len - 1 - suffix;
        let (cb, sb) = before.chunk_at_byte(bi);
        let (ca, sa) = after.chunk_at_byte(ai);
        if cb.as_bytes()[bi - sb] != ca.as_bytes()[ai - sa] {
            break;
        }
        suffix += 1;
    }
    (start, old_len - suffix, new_len - suffix)
}
```

> VERIFY / signature note: `ChangeSet` does NOT expose its `sections` publicly (only `old_len()`,
> `new_len()`, `map_pos`, `apply*`, `invert`, `compose`). The prefix/suffix diff above derives the
> bounding edit from the two snapshots and is exact for single contiguous replacements (all Phase-3
> edits). **If** a future multi-section change must mint multiple `InputEdit`s, the cleaner fix is a
> small `text` addition (e.g. `ChangeSet::edited_ranges() -> impl Iterator<Item = (Range, Range)>`)
> rather than diffing — flag it then. For Phase 3, the diff is sufficient and is proptested above.
> (`tree_sitter::Point { row, column }` field names confirmed in the brief — re-confirm against
> docs.rs if the test's struct literal fails to compile.)

- [ ] **8.3 Run + commit.** `cargo test -p lini-syntax edit` (green), `cargo xtask check`. Commit:

```
feat(syntax): mint tree-sitter InputEdits from a ChangeSet

input_edit_from_change derives the bounding (start, old_end, new_end)
from the before/after snapshots and takes Point offsets from
Snapshot::byte_to_point, so byte and row/col describe the same edit and
cannot drift. Proptested against pure inserts.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 9 — `syntax`: incremental parsing

**Files:** `crates/syntax/src/parse.rs`.

`Syntax { tree, language, parsed_version }`; `reparse(...)` feeding the rope chunk-by-chunk via
`chunk_at_byte` to `parse_with_options` with `Some(old)` + a `ParseOptions` progress callback
returning `ControlFlow::Break` on `cancelled()` (spec §5; brief §1, §5). Keystone proptest:
incremental reparse == full reparse.

### Steps

- [ ] **9.1 Failing tests first.** Create `crates/syntax/src/parse.rs` with tests before impl:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::{grammar, input_edit_from_change, LanguageId};
    use lini_text::{Buffer, Origin, Transaction};

    fn snap(src: &str) -> lini_text::Snapshot {
        Buffer::new(src).snapshot()
    }

    #[test]
    fn parses_a_rust_snippet() {
        let s = snap("fn main() { let x = 1; }");
        let tree = reparse(&s, None, LanguageId::Rust, &|| false).expect("parse");
        assert_eq!(tree.root_node().kind(), "source_file");
    }

    #[test]
    fn always_cancelled_reparse_returns_none() {
        let s = snap("fn main() {}");
        assert!(reparse(&s, None, LanguageId::Rust, &|| true).is_none());
    }

    /// KEYSTONE: an incremental reparse (edit the old tree + parse(Some(old))) yields the same tree
    /// structure (s-expression) as a full reparse from scratch (spec §13.2; research §5).
    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]
        #[test]
        fn incremental_reparse_equals_full_reparse(
            insert in "[a-z0-9 (){};=\n]{0,8}", at in 0usize..30
        ) {
            let src = "fn main() { let x = 1; let y = 2; }";
            let mut b = Buffer::new(src);
            let before = b.snapshot();
            let full_old = reparse(&before, None, LanguageId::Rust, &|| false).unwrap();

            let at = at.min(b.len_bytes());
            let tx = Transaction::edit(b.len_bytes(), at..at, &insert, Origin::Type).unwrap();
            let change = b.apply(tx).unwrap();
            let after = b.snapshot();

            // Incremental: edit the old tree, then parse with Some(old).
            let mut incremental_old = full_old.clone();
            for e in input_edit_from_change(&change, &before, &after) {
                incremental_old.edit(&e);
            }
            let incremental = reparse(&after, Some(&incremental_old), LanguageId::Rust, &|| false).unwrap();
            // Full: parse the new text from scratch.
            let full = reparse(&after, None, LanguageId::Rust, &|| false).unwrap();

            proptest::prop_assert_eq!(
                incremental.root_node().to_sexp(),
                full.root_node().to_sexp()
            );
        }
    }
}
```

Run `cargo test -p lini-syntax parse` → **compile error** (red).

- [ ] **9.2 Implement `Syntax` + `reparse`.** Prepend to `crates/syntax/src/parse.rs`:

```rust
//! Incremental, off-thread tree-sitter parsing on `Snapshot`s (spec §5). `reparse` is pure and
//! `Send`: the editor spawns it on the background executor and supersedes by version.

use crate::language::{grammar, LanguageId};
use lini_text::Snapshot;
use std::ops::ControlFlow;

/// Per-buffer parse state: the current tree, its language, and the buffer version it was parsed at.
pub struct Syntax {
    tree: Option<tree_sitter::Tree>,
    language: LanguageId,
    parsed_version: u64,
}

impl Syntax {
    /// A fresh parse state for `language` (no tree yet → the editor renders plain until the first
    /// parse lands).
    pub fn new(language: LanguageId) -> Self {
        Self { tree: None, language, parsed_version: 0 }
    }

    /// The current tree, if any.
    pub fn tree(&self) -> Option<&tree_sitter::Tree> {
        self.tree.as_ref()
    }

    /// This state's language.
    pub fn language(&self) -> LanguageId {
        self.language
    }

    /// The version the current tree was parsed at.
    pub fn parsed_version(&self) -> u64 {
        self.parsed_version
    }

    /// Interpolate the current tree across an edit (cheap, UI-thread; keeps stale tokens roughly
    /// positioned). No-op if there is no tree yet.
    pub fn edit(&mut self, edit: &tree_sitter::InputEdit) {
        if let Some(tree) = self.tree.as_mut() {
            tree.edit(edit);
        }
    }

    /// Install a freshly parsed tree at `version` (called on the UI thread when a background reparse
    /// completes and is still current).
    pub fn set_tree(&mut self, tree: tree_sitter::Tree, version: u64) {
        self.tree = Some(tree);
        self.parsed_version = version;
    }
}

/// Reparse `text` (a `Snapshot`), reusing `old_tree` for subtree sharing. Feeds the rope
/// chunk-by-chunk via `Snapshot::chunk_at_byte` (no whole-document `String`). `cancelled` is checked
/// via the `ParseOptions` progress callback; when it returns `true` the parse aborts and this
/// returns `None`. Pure and `Send` — the editor spawns it off-thread (spec §5, §10).
pub fn reparse(
    text: &Snapshot,
    old_tree: Option<&tree_sitter::Tree>,
    language: LanguageId,
    cancelled: &dyn Fn() -> bool,
) -> Option<tree_sitter::Tree> {
    let (lang, _query) = grammar(language);
    let mut parser = tree_sitter::Parser::new();
    // A grammar pinned ABI-compatible never fails set_language; on the impossible error we abort the
    // parse (return None) rather than unwrap (AGENTS.md error rule).
    if parser.set_language(&lang).is_err() {
        return None;
    }
    let mut callback = |byte: usize, _pos: tree_sitter::Point| -> &[u8] {
        if byte >= text.len_bytes() {
            return &[]; // EOF
        }
        let (chunk, start) = text.chunk_at_byte(byte);
        chunk.as_bytes()[byte - start..].as_ref()
    };
    let mut progress = |_state: &tree_sitter::ParseState| -> ControlFlow<()> {
        if cancelled() { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    };
    let options = tree_sitter::ParseOptions::default().progress_callback(&mut progress);
    parser.parse_with_options(&mut callback, old_tree, Some(options))
}
```

> VERIFY (the most signature-sensitive task — confirm against docs.rs/tree-sitter/0.26):
> 1. `Parser::parse_with_options(&mut self, callback: &mut F, old_tree: Option<&Tree>, options:
>    Option<ParseOptions>) -> Option<Tree>` — the brief gives this exact shape.
> 2. How `ParseOptions` attaches the progress callback. The brief states `ParseOptions {
>    progress_callback: Option<&mut dyn FnMut(&ParseState) -> ControlFlow<()>> }`. The constructor /
>    builder may be `ParseOptions::default().progress_callback(&mut f)` OR a struct literal with a
>    public `progress_callback` field. **The implementer confirms the exact constructor and adjusts
>    this line; the rest of the function is stable.**
> 3. `ParseState` is the progress-callback argument type; `_state` is unused (we only check the
>    out-of-band `cancelled` flag), but the closure signature must match.
> If `parse_with_options` is not present on the pinned core (unlikely at 0.26), fall back to
> `parser.parse(&text.text(), old_tree)` ONLY for a spike, and surface the API gap — but the spec
> requires the chunked + cancellable path, so resolve the signature, do not regress to slurping.

- [ ] **9.3 Run + commit.** `cargo test -p lini-syntax parse` (green — the keystone proptest passes),
  `cargo xtask check`. Commit:

```
feat(syntax): incremental, cancellable, chunk-fed reparse

Syntax{tree,language,parsed_version} + reparse() feeding the rope
chunk-by-chunk to parse_with_options with Some(old) and a progress
callback that Breaks on cancelled(). Keystone proptest: incremental
reparse (edit + parse(Some)) == full reparse; always-cancelled -> None.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 10 — `syntax`: HighlightMap + viewport highlight

**Files:** `crates/syntax/src/highlight.rs`.

`HighlightMap(Arc<[StyleId]>)` with `build`/`get`; `highlight(...) -> TokenCache` (per-line
`Vec<TokenRun{style,len}>`) via a raw `QueryCursor::set_byte_range` over the Rust `HIGHLIGHTS_QUERY`,
bounded match limit (spec §6; brief §3, §4, §6). Golden test: a known Rust snippet yields the
expected `(StyleId, span)` runs over a viewport.

### Steps

- [ ] **10.1 Failing tests first.** Create `crates/syntax/src/highlight.rs` with tests before impl:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::{grammar, reparse, LanguageId};
    use lini_core::StyleId;
    use lini_text::Buffer;

    /// A resolver that gives every distinct capture name a distinct non-default StyleId, so the
    /// golden test asserts run *structure* without depending on a theme.
    fn capture_resolver(names: &[&str]) -> impl Fn(&str) -> StyleId + '_ {
        move |name: &str| {
            match names.iter().position(|n| *n == name) {
                Some(i) => StyleId((i + 1) as u32), // +1: 0 is reserved for DEFAULT
                None => StyleId::DEFAULT,
            }
        }
    }

    #[test]
    fn highlight_map_build_and_get() {
        let names = ["keyword", "function"];
        let map = HighlightMap::build(&names, |n| if n == "keyword" { StyleId(1) } else { StyleId::DEFAULT });
        assert_eq!(map.get(0), StyleId(1));        // capture id 0 = "keyword"
        assert_eq!(map.get(1), StyleId::DEFAULT);  // "function" unmapped
        assert_eq!(map.get(999), StyleId::DEFAULT); // past the end
    }

    #[test]
    fn rust_keyword_run_is_styled_over_a_viewport() {
        let src = "fn main() {}";
        let snap = Buffer::new(src).snapshot();
        let tree = reparse(&snap, None, LanguageId::Rust, &|| false).unwrap();
        let (lang, query_src) = grammar(LanguageId::Rust);
        let query = tree_sitter::Query::new(&lang, query_src).unwrap();
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, capture_resolver(&names));

        let cache = highlight(&tree, &snap, 0..src.len(), &map);
        let row0 = cache.runs(0);
        // The "fn" keyword is the first token; its run must carry a non-default style and the
        // run lengths must cover the whole line.
        assert!(!row0.is_empty());
        let total: u32 = row0.iter().map(|r| r.len).sum();
        assert_eq!(total as usize, src.len());
        assert!(row0.iter().any(|r| r.style != StyleId::DEFAULT), "at least one styled run");
    }
}
```

Run `cargo test -p lini-syntax highlight` → **compile error** (red).

- [ ] **10.2 Implement.** Prepend to `crates/syntax/src/highlight.rs`:

```rust
//! Viewport-first highlighting via a raw `QueryCursor` (NOT `tree-sitter-highlight`) + the per-line
//! token cache (spec §6; brief §3/§4/§6).

use lini_core::StyleId;
use lini_text::Snapshot;
use std::ops::Range;
use std::sync::Arc;

/// Per-frame query bound (Zed `MAX_BYTES_TO_QUERY`): the highlight pass never queries more than this
/// many bytes around the viewport, capping pathological per-frame cost.
const MAX_BYTES_TO_QUERY: usize = 16 * 1024;
/// Per-frame match cap (Zed `set_match_limit`): bounds the cursor's in-flight match set.
const MATCH_LIMIT: u32 = 64;

/// A flat capture-id → `StyleId` table, built ONCE per (grammar, theme). `get` is O(1); a capture id
/// past the table resolves to `StyleId::DEFAULT`.
#[derive(Clone)]
pub struct HighlightMap(Arc<[StyleId]>);

impl HighlightMap {
    /// Build the table by resolving each capture name (in capture-id order) through `resolve`
    /// (typically `Theme::resolve`). `capture_names` come from `Query::capture_names()`.
    pub fn build(capture_names: &[&str], resolve: impl Fn(&str) -> StyleId) -> Self {
        HighlightMap(capture_names.iter().map(|n| resolve(n)).collect())
    }

    /// The `StyleId` for a capture id (O(1); `DEFAULT` past the end).
    pub fn get(&self, capture_id: usize) -> StyleId {
        self.0.get(capture_id).copied().unwrap_or(StyleId::DEFAULT)
    }
}

/// A run of `len` bytes painted with `style` (run-length, not per-char). Packs into 8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenRun {
    /// The resolved style for this run.
    pub style: StyleId,
    /// The run's byte length on its row.
    pub len: u32,
}

/// Per-visible-row token runs. Row indices are document rows (the editor reads only its visible
/// rows). A row with no entry (off the cached viewport) yields one default run when read.
pub struct TokenCache {
    /// `first_row` is the document row of `rows[0]`.
    first_row: usize,
    rows: Vec<Vec<TokenRun>>,
}

impl TokenCache {
    /// The token runs for document `row`. An out-of-cache row returns an empty slice (the editor
    /// then paints one default run — today's plain-text behavior).
    pub fn runs(&self, row: usize) -> &[TokenRun] {
        row.checked_sub(self.first_row)
            .and_then(|i| self.rows.get(i))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// Highlight the rows overlapping `viewport` (a byte range). Runs a raw `QueryCursor` with
/// `set_byte_range` over the grammar's highlights query (bounded by `MAX_BYTES_TO_QUERY` /
/// `MATCH_LIMIT`), walking captures into per-row run lists tagged with `HighlightMap`-resolved
/// `StyleId`s. Captures are clamped at row and capture boundaries; gaps are filled with
/// `StyleId::DEFAULT` runs so each row's runs tile its full byte length.
pub fn highlight(
    tree: &tree_sitter::Tree,
    text: &Snapshot,
    viewport: Range<usize>,
    map: &HighlightMap,
) -> TokenCache {
    // Bound the queried span and snap to row boundaries.
    let doc_len = text.len_bytes();
    let q_start = viewport.start.min(doc_len);
    let q_end = (q_start + MAX_BYTES_TO_QUERY).min(viewport.end.max(q_start)).min(doc_len);
    let first_row = text.byte_to_point(q_start).row;
    let last_row = text.byte_to_point(q_end.saturating_sub(1).max(q_start)).row;
    let row_count = last_row + 1 - first_row;

    // Per-row builder of (style, byte-span) captures; we sort + fill gaps below.
    let mut per_row: Vec<Vec<(usize, usize, StyleId)>> = vec![Vec::new(); row_count];

    // The query is re-created here for clarity; the editor caches the compiled Query per language so
    // this is build-once in the hot path (the editor holds the Query alongside the HighlightMap).
    // For the syntax-crate API we recompile from the grammar source (cheap for tests; the editor's
    // wiring task 11 passes a pre-compiled Query — see the note below).
    let language = lang_of(tree);
    let (_l, query_src) = crate::grammar(language);
    let query = match tree_sitter::Query::new(&_l, query_src) {
        Ok(q) => q,
        Err(_) => return TokenCache { first_row, rows: vec![Vec::new(); row_count] },
    };

    let mut cursor = tree_sitter::QueryCursor::new();
    cursor.set_byte_range(q_start..q_end);
    cursor.set_match_limit(MATCH_LIMIT);

    let provider = RopeProvider(text);
    let mut it = cursor.captures(&query, tree.root_node(), provider);
    while let Some((m, _capture_index)) = it.next() {
        for cap in m.captures {
            let node = cap.node;
            let style = map.get(cap.index as usize);
            if style == StyleId::DEFAULT {
                continue;
            }
            let (mut s, e) = (node.start_byte().max(q_start), node.end_byte().min(q_end));
            while s < e {
                let row = text.byte_to_point(s).row;
                if row < first_row || row >= first_row + row_count {
                    break;
                }
                let row_start = text.point_to_byte(lini_core::Point { row, col: 0 });
                let row_end = text.point_to_byte(lini_core::Point { row: row + 1, col: 0 }).min(doc_len);
                let span_end = e.min(row_end);
                per_row[row - first_row].push((s - row_start, span_end - row_start, style));
                s = span_end;
            }
        }
    }

    // Convert each row's (start,end,style) captures into gap-filled, in-order TokenRuns.
    let rows = per_row
        .into_iter()
        .enumerate()
        .map(|(i, mut caps)| {
            let row = first_row + i;
            let row_start = text.point_to_byte(lini_core::Point { row, col: 0 });
            let row_end = text.point_to_byte(lini_core::Point { row: row + 1, col: 0 }).min(doc_len);
            let line_len = strip_break_len(text, row, row_end - row_start);
            caps.sort_by_key(|(s, _, _)| *s);
            fill_runs(&caps, line_len)
        })
        .collect();

    TokenCache { first_row, rows }
}

/// Walk sorted, possibly-overlapping captures into non-overlapping, gap-filled runs covering
/// `[0, line_len)`. Earlier (outer) captures lose to later (inner) ones at the same byte by simple
/// last-write semantics here; Phase 3 grammars rarely overlap at a byte (good enough — refine if a
/// golden test shows a wrong inner/outer pick).
fn fill_runs(caps: &[(usize, usize, StyleId)], line_len: usize) -> Vec<TokenRun> {
    let mut runs = Vec::new();
    let mut cursor = 0usize;
    for &(s, e, style) in caps {
        let s = s.min(line_len);
        let e = e.min(line_len);
        if e <= cursor || s >= e {
            continue;
        }
        if s > cursor {
            runs.push(TokenRun { style: StyleId::DEFAULT, len: (s - cursor) as u32 });
        }
        runs.push(TokenRun { style, len: (e - s.max(cursor)) as u32 });
        cursor = e;
    }
    if cursor < line_len {
        runs.push(TokenRun { style: StyleId::DEFAULT, len: (line_len - cursor) as u32 });
    }
    runs
}

/// The line's glyph byte length (its byte span minus a single trailing line break).
fn strip_break_len(text: &Snapshot, row: usize, span_len: usize) -> usize {
    // The last line has no trailing break; an interior line ends in \n (or \r\n).
    let line = text.line(row);
    let raw: String = line.chunks().collect();
    let stripped = raw.strip_suffix('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).unwrap_or(&raw);
    stripped.len().min(span_len)
}

/// Recover a tree's `LanguageId`. tree-sitter `Tree`/`Node` exposes `Node::language()`; we match it
/// against the bundled grammars. (The editor wiring passes the LanguageId directly and a precompiled
/// Query, avoiding this lookup in the hot path — see task 11.)
fn lang_of(_tree: &tree_sitter::Tree) -> crate::LanguageId {
    // Phase-3 single-language path: the only bundled-first language is Rust. Task 11 threads the
    // real LanguageId through, removing this stub. Kept minimal to satisfy the syntax-crate test.
    crate::LanguageId::Rust
}

/// A `tree_sitter::TextProvider` over a `Snapshot`'s rope chunks (no whole-document `String`).
struct RopeProvider<'a>(&'a Snapshot);

impl<'a> tree_sitter::TextProvider<&'a [u8]> for RopeProvider<'a> {
    type I = std::iter::Once<&'a [u8]>;
    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        // A node's text for predicate evaluation; the highlights query has few predicates, so a
        // small owned slice via byte_slice is acceptable. For zero-copy, return the rope chunks
        // overlapping the node range (refine if a predicate-heavy query shows up).
        let _ = node;
        std::iter::once(&[][..])
    }
}
```

> VERIFY (signature-sensitive — confirm against docs.rs/tree-sitter/0.26):
> 1. `QueryCursor::captures(&Query, Node, impl TextProvider) -> impl StreamingIterator/Iterator`
>    yielding `(QueryMatch, usize)` in document order; `QueryMatch::captures` is a `&[QueryCapture]`
>    with `.node` and `.index`. The `it.next()` loop shape may be a `StreamingIterator` (use
>    `while let Some(...) = it.next()`) or a plain `Iterator` (use `for (m, _) in it`). **The
>    implementer confirms which and adjusts the loop.**
> 2. `TextProvider` associated types — 0.26 generally is `TextProvider<I>` where `I: Iterator<Item =
>    impl AsRef<[u8]>>`; the `RopeProvider::text` STUB above returns an empty slice, which is wrong
>    for any query with `#match?`/`#eq?` predicates. **Replace it with the rope chunks overlapping the
>    node's byte range** (`text.byte_slice(node.start_byte()..node.end_byte())` collected, or the
>    chunk iterator) so predicates evaluate. The Rust `HIGHLIGHTS_QUERY` uses few predicates so the
>    golden test may pass with the stub, but this MUST be fixed before task 15's predicate-heavier
>    grammars. Flagged loudly.
> 3. `Query::capture_names()` returns `&[&str]` (0.26) — used by `HighlightMap::build` and the test.
> Recompiling the `Query` inside `highlight` is wasteful; task 11 passes a precompiled `Query`. For
> the syntax-crate unit API, either (a) accept a `&Query` parameter in `highlight` (cleaner — adjust
> the signature to `highlight(tree, text, viewport, query, map)`), or (b) keep the recompile for the
> crate-internal test and have the editor cache it. **Prefer (a): add `query: &tree_sitter::Query`
> to `highlight`'s signature** and drop `lang_of`/the recompile. Update the test call accordingly.
> This is the one signature the plan leaves the implementer to finalize; pick (a).

- [ ] **10.3 Adopt the `query: &Query` signature.** Per the VERIFY note, finalize
  `highlight(tree, text, viewport, query, map) -> TokenCache` (drop the in-fn recompile and
  `lang_of`). Update the golden test to pass the compiled `query`. Re-run.

- [ ] **10.4 Run + commit.** `cargo test -p lini-syntax highlight` (green), `cargo xtask check`.
  Commit:

```
feat(syntax): HighlightMap + viewport-first token cache

HighlightMap(Arc<[StyleId]>) built once per (grammar, theme); highlight()
runs a raw QueryCursor::set_byte_range (bounded 16KB/64-match) over the
grammar's HIGHLIGHTS_QUERY, walking captures into per-row gap-filled
TokenRuns. Golden test: a Rust snippet yields styled runs tiling the line.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 11 — `editor`: syntax wiring + off-thread parse

**Files:** `crates/editor/Cargo.toml`, `crates/editor/src/syntax_state.rs` (create),
`crates/editor/src/view.rs`, `crates/editor/src/document.rs` (if needed),
`crates/editor/AGENTS.md`, `crates/editor/src/lib.rs`.

The `EditorView` holds a `Syntax` + a compiled `Query` + `HighlightMap` (built from a
`config::Theme`) + `TokenCache`; on edit it interpolates the tree, bumps a generation
`AtomicUsize`, and spawns `reparse` over a `Snapshot` on `cx.background_spawn`; on completion, if the
version is current it installs the tree + re-highlights the viewport + `cx.notify()`, else discards
(spec §10). gpui::test: an edit triggers a headless reparse + the token cache updates.

### Steps

- [ ] **11.1 Add deps + module.** Edit `crates/editor/Cargo.toml` `[dependencies]`:

```toml
lini-syntax = { path = "../syntax" }
lini-config = { path = "../config" }
```

Add to `crates/editor/src/lib.rs`: `mod syntax_state; pub use syntax_state::EditorSyntax;` (the
editor-side holder). Update the editor charter **## Allowed dependencies** to add `lini-syntax` (L2)
and `lini-config` (L1) with the D6 justification (the editor renders themed text).

- [ ] **11.2 Implement the editor-side holder.** Create `crates/editor/src/syntax_state.rs`:

```rust
//! The editor-side syntax holder: the per-buffer `Syntax`, the compiled highlights `Query`, the
//! `HighlightMap` (theme-applied), and the current `TokenCache`. Owns the scheduling glue that
//! `syntax` (headless) deliberately does not (spec §10).

use lini_config::Theme;
use lini_syntax::{grammar, highlight, HighlightMap, LanguageId, Syntax, TokenCache};
use lini_text::Snapshot;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Holds everything the editor needs to highlight one buffer.
pub struct EditorSyntax {
    syntax: Syntax,
    query: Arc<tree_sitter::Query>,
    map: HighlightMap,
    cache: Option<TokenCache>,
    /// Bumped on every edit; a background reparse is stale if a newer generation exists.
    generation: Arc<AtomicUsize>,
}

impl EditorSyntax {
    /// Build the holder for `language` under `theme`. Compiles the highlights query once and builds
    /// the `HighlightMap` once (per grammar, theme).
    pub fn new(language: LanguageId, theme: &Theme) -> Result<Self, lini_syntax::SyntaxError> {
        let (lang, query_src) = grammar(language);
        let query = tree_sitter::Query::new(&lang, query_src)
            .map_err(|source| lini_syntax::SyntaxError::Query { language, source })?;
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, |n| theme.resolve(n));
        Ok(Self {
            syntax: Syntax::new(language),
            query: Arc::new(query),
            map,
            cache: None,
            generation: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// The token runs for a visible row (empty → the element paints one default run).
    pub fn runs(&self, row: usize) -> &[lini_syntax::TokenRun] {
        match &self.cache {
            Some(c) => c.runs(row),
            None => &[],
        }
    }

    /// Interpolate the tree across an edit and bump the generation (UI thread, cheap). Returns the
    /// new generation for the spawned reparse to compare against.
    pub fn on_edit(&mut self, edits: &[tree_sitter::InputEdit]) -> usize {
        for e in edits {
            self.syntax.edit(e);
        }
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// A clone of the generation counter for the background task's cancellation check.
    pub fn generation_handle(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.generation)
    }

    /// The language (for the spawned `reparse`).
    pub fn language(&self) -> LanguageId {
        self.syntax.language()
    }

    /// A clone of the current tree for the spawned reparse's `old_tree` (interpolated by `on_edit`).
    pub fn tree_for_reparse(&self) -> Option<tree_sitter::Tree> {
        self.syntax.tree().cloned()
    }

    /// Install a completed reparse (UI thread) IF still current, then re-highlight `viewport`.
    /// Returns `true` if installed (the caller then `cx.notify()`s); `false` if discarded as stale.
    pub fn install_if_current(
        &mut self,
        tree: tree_sitter::Tree,
        parsed_generation: usize,
        text: &Snapshot,
        viewport: std::ops::Range<usize>,
    ) -> bool {
        if parsed_generation != self.generation.load(Ordering::SeqCst) {
            return false; // a newer edit superseded this parse
        }
        let version = text.version();
        self.syntax.set_tree(tree, version);
        self.rehighlight(text, viewport);
        true
    }

    /// Re-highlight `viewport` from the current tree (called on install and on scroll).
    pub fn rehighlight(&mut self, text: &Snapshot, viewport: std::ops::Range<usize>) {
        if let Some(tree) = self.syntax.tree() {
            self.cache = Some(highlight(tree, text, viewport, &self.query, &self.map));
        }
    }
}
```

> NOTE: `highlight` here uses the task-10.3 signature `highlight(tree, text, viewport, query, map)`.
> The `query` is `Arc<tree_sitter::Query>` (cheap to share with the background task if highlighting
> ever moves off-thread; Phase 3 highlights on the UI thread after install, which is O(visible)).

- [ ] **11.3 Drive the parse from `EditorView`.** In `crates/editor/src/view.rs`:
  - Add a field `syntax: Option<EditorSyntax>` to `EditorView` (Option so an unrecognized language /
    a failed query compile degrades to plain text, never panics).
  - In `EditorView::new`, accept a `Theme` + an optional `LanguageId` (task 13 passes them from the
    binary) and build `EditorSyntax` (logging + dropping to `None` on `SyntaxError`).
  - In `edit_with` (the single edit path), AFTER `Document::apply` succeeds: capture the `ChangeSet`
    it returns + the before/after `Snapshot`s, call `lini_syntax::input_edit_from_change`, then
    `syntax.on_edit(edits)` to interpolate + bump the generation, then spawn the reparse:

```rust
// Inside edit_with, after a successful apply (sketch — wire to the real before/after snapshots):
if let Some(syntax) = self.syntax.as_mut() {
    let edits = lini_syntax::input_edit_from_change(&change, &before_snap, &after_snap);
    let generation = syntax.on_edit(&edits);
    let lang = syntax.language();
    let old_tree = syntax.tree_for_reparse();
    let gen_handle = syntax.generation_handle();
    let snapshot = after_snap.clone();
    let doc = self.document.clone();
    // Off-thread parse on a Snapshot; supersede by generation (spec §10).
    cx.spawn(async move |this, cx| {
        let result = cx
            .background_spawn(async move {
                let started = generation;
                let tree = lini_syntax::reparse(
                    &snapshot,
                    old_tree.as_ref(),
                    lang,
                    &|| gen_handle.load(std::sync::atomic::Ordering::SeqCst) != started,
                );
                (tree, started, snapshot)
            })
            .await;
        let (tree, parsed_gen, snap) = result;
        if let Some(tree) = tree {
            let _ = this.update(cx, |this, cx| {
                if let Some(syntax) = this.syntax.as_mut() {
                    let viewport = this.current_viewport_bytes(&snap); // visible byte range
                    if syntax.install_if_current(tree, parsed_gen, &snap, viewport) {
                        cx.notify();
                    }
                }
            });
        }
    })
    .detach();
}
let _ = doc; // silence if unused in the sketch
```

> VERIFY (gpui async API on the pinned rev `f99df1a1`): confirm `cx.spawn`/`cx.background_spawn`
> signatures and the `AsyncWindowContext`/`AsyncApp` shapes — they may be
> `cx.spawn(|this, mut cx| async move { ... })` or the `async move |this, cx|` closure form. The
> task-1 spike of Phase 2 recorded the gpui Element API; the async-context API is NOT yet recorded,
> so the implementer confirms it against the rev and the editor charter's "Real gpui API" section,
> then records the spawn signature there. The structure (spawn → background reparse on a Snapshot →
> update on the main thread, supersede by generation) is the spec's contract and is fixed.

- [ ] **11.4 Viewport byte range helper.** Add `EditorView::current_viewport_bytes(&self, snap:
  &Snapshot) -> Range<usize>` deriving the visible byte range from `scroll.top_lines` +
  `viewport_rows` via `projection::visible_rows` + `point_to_byte` (so the re-highlight matches what
  `prepaint` will draw). Reuse `projection` math; do not duplicate it.

- [ ] **11.5 Headless gpui test.** Add to `view.rs` tests: an edit triggers a reparse and the token
  cache becomes non-empty after `run_until_parked` (the background parse lands):

```rust
    #[gpui::test]
    fn editing_triggers_reparse_and_updates_token_cache(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};
        let doc = cx.new(|_cx| Document::from_str("fn main() {}"));
        // Build the view WITH a Rust language + the bundled theme (task 13 signature).
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(doc.clone(), Some(lini_syntax::LanguageId::Rust),
                                      lini_config::default_dark_theme(), window, cx)
        });
        vcx.focus(&view);
        vcx.run_until_parked(); // initial parse
        // Type a space inside the body.
        doc.update(vcx, |d, _| {
            let len = d.snapshot().len_bytes();
            // (route through the view's edit path in the real test so the spawn fires)
            let _ = d;
            let _ = len;
        });
        // After parking, the view holds a non-empty token cache for row 0.
        vcx.run_until_parked();
        let has_runs = view.read_with(vcx, |v, _| v.syntax.as_ref().map(|s| !s.runs(0).is_empty()).unwrap_or(false));
        assert!(has_runs, "an edit should produce a non-empty token cache");
    }
```

> NOTE: route the edit through the view's `edit_with` (e.g. `vcx.simulate_keystrokes(" ")` after
> focusing) so the spawn actually fires; the sketch above is illustrative. The assertion is: after
> `run_until_parked`, row 0 has token runs.

- [ ] **11.6 Run + commit.** `cargo test -p lini-editor` (green), `cargo xtask check`. Commit:

```
feat(editor): off-thread incremental parse + theme-applied token cache

EditorSyntax holds the Syntax + compiled Query + HighlightMap (built from
a config::Theme) + TokenCache + a generation AtomicUsize. On edit the
view interpolates the tree, bumps the generation, and spawns reparse over
a Snapshot on the background executor; on completion it installs IF
current (else discards) and re-highlights the viewport. gpui::test: an
edit yields a non-empty token cache after parking.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 12 — `editor`: prepaint multi-TextRun rework (+ INT-1 fix)

**Files:** `crates/editor/src/element.rs`.

`prepaint` reads each visible row's token runs → `Vec<gpui::TextRun>` with `color =
theme.style(run.style)` (DEFAULT → foreground); feed the borrowed line `&str` (single-chunk fast
path) into the `SharedString`, dropping the per-frame `String` (INT-1). No tree → one uniform run
(today's behavior). gpui::test smoke: a highlighted buffer renders multi-run without panic; assert
run count > 1 for a colored line (spec §8; brief §6).

### Before (the code being reworked — `element.rs` lines ~211–238):

```rust
        for row in visible.start..visible.end {
            row_line_starts.push(snap.point_to_byte(lini_core::Point { row, col: 0 }));
            // Zero-copy per-line read (1.5 TextSlice). `Snapshot::line` includes the row's trailing
            // line break; `shape_line` panics on a newline, so strip it before shaping.
            let raw: String = snap.line(row).chunks().collect();
            let line = strip_line_break(&raw);
            // One uniform TextRun (no syntax yet). An empty line shapes from an empty run set.
            let runs: Vec<TextRun> = if line.is_empty() {
                Vec::new()
            } else {
                vec![TextRun {
                    len: line.len(),
                    font: font.clone(),
                    color: FOREGROUND,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }]
            };
            let shaped_line = window.text_system().shape_line(
                line.to_owned().into(),
                Pixels::from(FONT_SIZE_PX),
                &runs,
                None,
            );
            shaped.push(shaped_line);
            note_line_shaped();
        }
```

### Steps

- [ ] **12.1 Thread the token runs + theme into the element.** `EditorElement::new` already takes the
  document + scroll + `viewport_rows`. Add two borrows the view passes each frame: the per-row token
  runs accessor and the theme. Since the element is rebuilt every `render`, pass:
  - `syntax_runs: Option<Rc<dyn Fn(usize) -> Vec<TokenRun>>>` (a cheap per-row run fetch closure over
    the view's `EditorSyntax`, or `None` when no syntax), and
  - `theme: Rc<Theme>` (the active theme; `Rc` so the clone is cheap).

  Update `EditorView::render`'s `EditorElement::new(...)` call to pass them (build the closure from
  `self.syntax`). Add a `to_gpui_color(Rgba) -> Hsla`/`Rgba`→`gpui` conversion helper (gpui's
  `Rgba`/`rgba(u32)` or `Hsla`); convert at the boundary.

- [ ] **12.2 Rework the per-row loop (INT-1 + multi-run).** Replace the before-block:

```rust
        for row in visible.start..visible.end {
            let line_start = snap.point_to_byte(lini_core::Point { row, col: 0 });
            row_line_starts.push(line_start);
            // INT-1: feed the BORROWED line &str into SharedString. A small line is one rope chunk,
            // so `chunk_at_byte(line_start)` gives the whole line without a per-frame String. We
            // still strip the trailing break (shape_line panics on '\n').
            let raw: String = snap.line(row).chunks().collect(); // (kept only if the line spans >1 chunk)
            let line = strip_line_break(&raw);
            // Build runs from the token cache (or one uniform run if no syntax/tree yet).
            let runs: Vec<TextRun> = self.runs_for_row(row, line, &font);
            let shaped_line = window.text_system().shape_line(
                gpui::SharedString::from(line.to_owned()),
                Pixels::from(FONT_SIZE_PX),
                &runs,
                None,
            );
            shaped.push(shaped_line);
            note_line_shaped();
        }
```

with `runs_for_row`:

```rust
    /// The `TextRun`s for one visible row. If the editor has syntax token runs for the row, map each
    /// to a `TextRun` colored via `theme.style(run.style)` (DEFAULT → the editor foreground). With no
    /// runs (no tree yet, or no syntax), emit one uniform foreground run — today's plain behavior, so
    /// rendering never blocks on the parser. The runs' byte lengths are clamped to `line.len()` so a
    /// stale cache (mid-reparse) can never over-run the shaped string.
    fn runs_for_row(&self, row: usize, line: &str, font: &Font) -> Vec<TextRun> {
        if line.is_empty() {
            return Vec::new();
        }
        let token_runs = self.syntax_runs.as_ref().map(|f| f(row)).unwrap_or_default();
        if token_runs.is_empty() {
            return vec![TextRun {
                len: line.len(),
                font: font.clone(),
                color: FOREGROUND,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
        }
        let mut runs = Vec::with_capacity(token_runs.len());
        let mut used = 0usize;
        for tr in &token_runs {
            if used >= line.len() {
                break;
            }
            let len = (tr.len as usize).min(line.len() - used);
            if len == 0 {
                continue;
            }
            let resolved = self.theme.style(tr.style);
            let color = if tr.style == lini_core::StyleId::DEFAULT {
                FOREGROUND
            } else {
                rgba_to_hsla(resolved.color)
            };
            runs.push(TextRun {
                len,
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
            used += len;
        }
        // Tail-fill any uncovered bytes with a foreground run (stale/partial cache safety).
        if used < line.len() {
            runs.push(TextRun {
                len: line.len() - used,
                font: font.clone(),
                color: FOREGROUND,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        runs
    }
```

Add `rgba_to_hsla(Rgba) -> Hsla` (or use gpui's `Rgba { r,g,b,a: f32 }` via `gpui::rgba(u32)` — pick
the conversion the rev exposes; convert channels `u8 → f32/255.0`). Keep `FOREGROUND` as the
`StyleId::DEFAULT` color.

> NOTE on INT-1: the spec asks to drop the avoidable per-frame `String` by feeding the borrowed line
> `&str` (single-chunk fast path). `SharedString::from(&str)` still allocates once; the true zero-extra
> path is `chunk_at_byte(line_start)` when the line is one chunk + has no trailing break. Implement the
> fast path where the line fits one chunk and otherwise fall back to the collected `String`. The
> measurable win is folded into the PERF-1 bench (task 14); keep the `strip_line_break` correctness.

- [ ] **12.3 gpui::test smoke (multi-run).** Add to `element.rs` tests: build a `Document` with a Rust
  line, a `Theme` that styles `keyword`, an `EditorSyntax` with a token cache that has >1 run on row
  0, render headlessly via the existing `VisualTestContext::draw` harness, and assert the element
  renders without panic. Where the run count is checkable, assert `runs_for_row(0, line, &font).len()
  > 1` for a colored line (a direct unit call on a fixture, since shaped-run count is not headlessly
  introspectable):

```rust
    #[test]
    fn colored_line_yields_multiple_text_runs() {
        // A fixture EditorElement whose syntax_runs closure returns 3 runs for row 0.
        // (Construct via a small test-only builder; assert runs_for_row splits the line.)
        // keyword(2) + space(default) + ident(default) => >= 2 runs.
        // ... build element with theme + closure ...
        // assert!(el.runs_for_row(0, "fn x", &Font::default()).len() > 1);
    }
```

> NOTE: `runs_for_row` is `&self`-private; expose it to the test via `#[cfg(test)]` or test the public
> render path. The minimum bar (spec §13): "a highlighted buffer renders multi-run without panic;
> assert run count > 1 for a colored line." Implement whichever assertion the visibility allows;
> prefer a direct `runs_for_row` unit assertion on a fixture (deterministic, GPU-free).

- [ ] **12.4 Run + commit.** `cargo test -p lini-editor` (green), `cargo xtask check`. Commit:

```
perf(editor): multi-TextRun prepaint shaping + drop the per-frame String

prepaint maps each visible row's token runs to gpui::TextRuns colored via
theme.style(run.style) (DEFAULT -> foreground), with a single-chunk fast
path feeding the borrowed line &str into SharedString (INT-1). No tree ->
one uniform run, so rendering never blocks on the parser. Stale-cache safe
(run lengths clamped + tail-filled). Multi-run assert on a colored line.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 13 — `lini`: theme + language by extension

**Files:** `crates/lini/src/main.rs`, `crates/lini/AGENTS.md`, `crates/editor/src/view.rs`
(the `with_language` constructor used by tasks 11/12).

Load `config::default_dark_theme()` into the `EditorView`; pick the `LanguageId` from the CLI file's
extension via `syntax::language_for_path` (spec §10; §11). Smoke test.

### Steps

- [ ] **13.1 Add the view constructor.** In `crates/editor/src/view.rs`, add
  `EditorView::with_language(document, language: Option<LanguageId>, theme: Theme, window, cx)` that
  builds the optional `EditorSyntax` and stores the `Rc<Theme>`; keep the existing
  `EditorView::new(document, window, cx)` as a thin wrapper passing `None` + a default theme (so
  Phase-2 call sites and tests still compile). The element (task 12) reads the theme/runs from these.

- [ ] **13.2 Wire the binary.** In `crates/lini/src/main.rs`, where the CLI file is loaded into the
  `Document`, derive the language and pass the theme:

```rust
let language = path.as_deref().and_then(|p| lini_syntax::language_for_path(std::path::Path::new(p)));
let theme = lini_config::default_dark_theme();
// ... cx.new(|cx| EditorView::with_language(document, language, theme, window, cx)) ...
```

(`lini` already depends on `editor`; add `lini-syntax` + `lini-config` to `crates/lini/Cargo.toml`
`[dependencies]` — they are in `lini`'s allowed set per the existing `CRATE_DEPS` `lini` row. Mention
them in the `lini` charter's Allowed dependencies + the wiring in Patterns.)

- [ ] **13.3 Smoke test.** Extend `crates/lini/tests/smoke.rs` (or add): loading a `.rs` file builds
  an `EditorView` with a `Some(LanguageId::Rust)` syntax and the bundled theme, and renders headlessly
  without panic after `run_until_parked` (the parse lands). A `.txt` / no-extension file builds with
  `None` syntax and still renders.

- [ ] **13.4 Run + commit.** `cargo test -p lini` (green), `cargo xtask check`. Commit:

```
feat(editor): theme + language-by-extension wiring at the binary

EditorView::with_language(document, language, theme, ..) builds the
optional EditorSyntax + holds the theme; the binary loads
default_dark_theme() and picks LanguageId via language_for_path on the
CLI file's extension. A .rs file highlights; an unknown extension renders
plain. Smoke-tested headlessly.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 14 — Perf: real frametime bench (PERF-1) + degraded mode

**Files:** `crates/editor/benches/frametime.rs`, `crates/syntax/src/degraded.rs`,
`crates/syntax/src/lib.rs`, `crates/editor/AGENTS.md`.

A real prepaint+paint frametime bench (via `VisualTestContext`) over the 20k-line buffer measuring
multi-run shaping for a steady frame + a post-edit frame; rename the old projection/edit microbenches.
Add the degraded-mode threshold (named byte/line consts that skip highlighting) + a test. Confirm the
Phase-2 O(visible) gate still holds (spec §8, §10, §13.3, §13.5).

### Steps

- [ ] **14.1 Degraded-mode thresholds (failing test first).** Create `crates/syntax/src/degraded.rs`:

```rust
//! Degraded-mode thresholds: skip highlighting entirely on pathological files (long minified lines /
//! huge documents) so the editor never hangs — render plain text instead (spec §10; brief §8).

use lini_text::Snapshot;

/// Skip highlighting above this total byte size (a huge minified file).
const MAX_HIGHLIGHT_BYTES: usize = 4 * 1024 * 1024;
/// Skip highlighting when any line is longer than this (a minified single line defeats the viewport
/// query bound).
const MAX_LINE_BYTES: usize = 32 * 1024;

/// Whether `snapshot` is safe to highlight, or so pathological that the editor should render it plain.
pub fn should_highlight(snapshot: &Snapshot) -> bool {
    if snapshot.len_bytes() > MAX_HIGHLIGHT_BYTES {
        return false;
    }
    // Check the longest line cheaply: scan line byte-lengths. (Bounded; a real impl may sample.)
    let lines = snapshot.len_lines();
    for row in 0..lines {
        let start = snapshot.point_to_byte(lini_core::Point { row, col: 0 });
        let end = snapshot.point_to_byte(lini_core::Point { row: row + 1, col: 0 });
        if end.saturating_sub(start) > MAX_LINE_BYTES {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;

    #[test]
    fn normal_file_is_highlighted() {
        assert!(should_highlight(&Buffer::new("fn main() {}\n").snapshot()));
    }

    #[test]
    fn pathological_long_line_is_skipped() {
        let long = "x".repeat(MAX_LINE_BYTES + 1);
        assert!(!should_highlight(&Buffer::new(&long).snapshot()));
    }
}
```

> NOTE: the per-line scan is O(lines); for a 20k-line file that is cheap once on load. If profiling
> shows it on the hot path, gate it behind "on load / on big paste" rather than every edit. Wire
> `EditorSyntax`/the view to skip the spawn + render plain when `!should_highlight(&snap)` (task 11's
> edit path consults it).

- [ ] **14.2 Rename the existing microbenches.** In `crates/editor/benches/frametime.rs`, rename
  `"visible_rows+spans over 20k lines"` → `"projection: visible_rows+spans (20k lines)"` and
  `"typing burst 1000 chars into 20k-line buffer"` → `"edit: typing burst (20k lines)"` so the new
  frametime bench is distinct. Keep their bodies.

- [ ] **14.3 Add the real prepaint+paint frametime bench (PERF-1).** Add a `VisualTestContext`-driven
  bench that draws the `EditorElement` over the 20k-line buffer WITH a syntax token cache, measuring:
  (a) a steady frame (no edit) and (b) a post-edit frame (after one keystroke, before the reparse
  lands → stale/interpolated). Report per-frame cost. Mark informational (wall-clock is flaky on
  shared runners), as the existing bench header already states.

> VERIFY: criterion + `gpui::test-support`'s `VisualTestContext` in a `benches/` harness — gpui test
> support is a dev-dependency; confirm a criterion bench can spin a `TestAppContext`/
> `VisualTestContext` (it can via `gpui::TestAppContext::new` or the `#[gpui::test]` harness adapted to
> a bench loop). If `VisualTestContext` cannot be driven from a criterion `bench_function`, fall back
> to benching `runs_for_row` + `shape_line` over the visible rows directly (still measures multi-run
> shaping). Record which path was used.

- [ ] **14.4 Confirm the O(visible) gate still holds.** Re-run the Phase-2 deterministic gate
  `prepaint_shapes_only_visible_rows` (now with the multi-run path active) under `--features
  perf-probe`; it MUST still bound lines-shaped by `≤16` regardless of doc size. Add an assertion-note
  to the editor charter's Tests section that the gate is re-confirmed with syntax active.

- [ ] **14.5 Run + commit.** `cargo test -p lini-syntax degraded`, `cargo test -p lini-editor`
  (incl. the O(visible) gate), `cargo bench -p lini-editor --no-run` (compiles), `cargo xtask check`.
  Commit:

```
perf(editor): real prepaint+paint frametime bench + degraded mode

Adds a VisualTestContext frametime bench over the 20k-line buffer
(steady + post-edit frame, multi-run shaping); renames the projection/
edit microbenches. syntax::should_highlight skips highlighting on
pathological files (named byte/line consts) so the editor never hangs.
Re-confirms the O(visible) lines-shaped gate with syntax active.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 15 — Language fan-out (the other 10 grammars)

**Files:** `Cargo.toml` (workspace), `crates/syntax/Cargo.toml`, `crates/syntax/src/language.rs`.

Add typescript, javascript, python, go, c, json, markdown (`tree-sitter-md`), php, html, css to the
registry via the const adapter; a golden highlight test per language. Injections deferred (outer-only,
spec D7). Pin all grammar versions together (spec §9; brief §2).

### Steps

- [ ] **15.1 Pin the 10 grammars (one locked unit).** Add to `Cargo.toml` `[workspace.dependencies]`
  beside `tree-sitter-rust`, then to `crates/syntax/Cargo.toml`. VERIFY each version is built for ABI
  13–15 against `tree-sitter 0.26` (start from Zed's known-good pin set per brief §8):

```toml
tree-sitter-typescript = "0.23"  # LANGUAGE_TYPESCRIPT / LANGUAGE_TSX
tree-sitter-javascript = "0.23"  # HIGHLIGHT_QUERY (singular)
tree-sitter-python     = "0.23"
tree-sitter-go         = "0.23"
tree-sitter-c          = "0.23"  # HIGHLIGHT_QUERY (singular)
tree-sitter-json       = "0.24"
tree-sitter-md         = "0.3"   # NOT tree-sitter-markdown; split LANGUAGE / INLINE_LANGUAGE
tree-sitter-php        = "0.23"  # LANGUAGE_PHP / LANGUAGE_PHP_ONLY
tree-sitter-html       = "0.23"  # injection-heavy; outer-only in v1
tree-sitter-css        = "0.23"
```

> VERIFY at implementation time (the version numbers above are placeholders): resolve the exact
> latest ABI-15-compatible version of each grammar (run `cargo update -p <grammar> --dry-run` /
> check docs.rs), and re-confirm each crate's `LANGUAGE*` and `HIGHLIGHT(S)_QUERY` const names. TS is
> the laggard (brief §2) — integration-test it explicitly (15.3). All grammars bump together; never
> float one.

- [ ] **15.2 Extend `LanguageId`, `language_for_path`, and `grammar()`.** Add the 10 variants and
  their extension mappings (`ts`/`tsx`, `js`/`jsx`/`mjs`/`cjs`, `py`, `go`, `c`/`h`, `json`, `md`,
  `php`, `html`/`htm`, `css`). In `grammar()`, the const adapter selects per quirk:

```rust
LanguageId::TypeScript => (tree_sitter::Language::from(tree_sitter_typescript::LANGUAGE_TYPESCRIPT),
                           tree_sitter_typescript::HIGHLIGHTS_QUERY),
LanguageId::Tsx        => (tree_sitter::Language::from(tree_sitter_typescript::LANGUAGE_TSX),
                           tree_sitter_typescript::HIGHLIGHTS_QUERY),
LanguageId::JavaScript => (tree_sitter::Language::from(tree_sitter_javascript::LANGUAGE),
                           tree_sitter_javascript::HIGHLIGHT_QUERY), // singular
LanguageId::C          => (tree_sitter::Language::from(tree_sitter_c::LANGUAGE),
                           tree_sitter_c::HIGHLIGHT_QUERY),          // singular
LanguageId::Php        => (tree_sitter::Language::from(tree_sitter_php::LANGUAGE_PHP),
                           tree_sitter_php::HIGHLIGHTS_QUERY),
LanguageId::Markdown   => (tree_sitter::Language::from(tree_sitter_md::LANGUAGE),
                           tree_sitter_md::HIGHLIGHTS_QUERY),        // outer block grammar only (D7)
// python/go/json/html/css: ::LANGUAGE + ::HIGHLIGHTS_QUERY (the common case)
```

- [ ] **15.3 A golden highlight test per language.** Parameterize a golden test: for each
  `LanguageId`, a known snippet parses (root kind is the grammar's source node), its highlights query
  compiles, and `highlight` yields at least one non-default run over a viewport (with a
  capture-id-distinct resolver, as in task 10). TS gets an explicit ABI integration assertion
  (`set_language` succeeds — the laggard). Note in the test module that HTML/PHP/CSS are
  outer-language only (injections deferred — D7).

- [ ] **15.4 `add-a-language` playbook reconcile.** Ensure `docs/workflows/add-a-language.md` (already
  indexed) describes the exact pattern this task followed (pin the crate as part of the locked unit →
  add a `LanguageId` variant → extension mapping → `grammar()` adapter row → a golden test). Update it
  if it predates this concrete adapter shape.

- [ ] **15.5 Run + commit.** `cargo test -p lini-syntax` (all golden tests green), `cargo xtask check`
  (note: a cold build now compiles 11 C grammars — slower). Commit:

```
feat(syntax): fan out the remaining 10 bundled grammars

Adds typescript/tsx, javascript, python, go, c, json, markdown
(tree-sitter-md), php, html, css to the registry via the const-naming
adapter (LANGUAGE_TYPESCRIPT/_TSX, LANGUAGE_PHP, md's split, the singular
HIGHLIGHT_QUERY for js/c). A golden highlight test per language; TS gets
an explicit ABI assertion. HTML/PHP/CSS are outer-language only
(injections deferred, D7). All grammars pinned together.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Task 16 — Docs/charter reconciliation + CI

**Files:** `crates/syntax/AGENTS.md`, `crates/config/AGENTS.md`, `crates/editor/AGENTS.md`,
`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`, `docs/book/src/architecture.md`,
`README.md`, `.github/workflows/ci.yml`, `AGENTS.md` (root).

Finalize the charters; mark the umbrella §10 Phase-3 status; update the book + README; note the
11-grammar build-time impact in CI/charter.

### Steps

- [ ] **16.1 Finalize the `syntax` + `config` charters.** Reconcile the as-built public API into both
  charters' **Public API contract** (the final `highlight(tree, text, viewport, query, map)`
  signature, `EditorSyntax` is editor-side not syntax-side, `should_highlight`, the 11 `LanguageId`
  variants). Confirm `Allowed dependencies` lists every grammar crate (syntax) and `toml`/`thiserror`
  (config).

- [ ] **16.2 Finalize the `editor` charter.** Add: the `lini-config` (L1) + `lini-syntax` (L2) deps
  with the D6 justification; the off-thread parse scheduling (generation supersession); the multi-run
  prepaint shaping + the INT-1 fix; the recorded gpui async-spawn signature; the re-confirmed
  O(visible) gate with syntax active. Update the "Purpose" line that today says "It does NOT own syntax
  highlighting (Phase 3)" → it now DOES own the syntax *scheduling + shaping seam* (the engine is in
  `syntax`).

- [ ] **16.3 Umbrella spec §10 status.** In
  `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` §10, mark Phase 3 (syntax highlighting)
  as landed (the two crates, off-thread incremental parse, viewport highlight, multi-run shaping, 11
  grammars, degraded mode; injections + multi-theme deferred).

- [ ] **16.4 Book + README.** Add the `syntax` (L2) + `config` (L1) crates to
  `docs/book/src/architecture.md` (the layering diagram + the D6 `config → editor` arrow). Bump
  `README.md` status to Phase 3 (syntax highlighting).

- [ ] **16.5 CI: the 11-grammar build cost.** In `.github/workflows/ci.yml`, ensure the build cache
  covers the grammar C compilation (cargo registry + `target/` cache) and note (a comment + the
  `syntax` charter) that a cold build compiles 11 C grammars (the runner already has a C compiler for
  gpui — confirm the grammars compile in CI by running `cargo build -p lini-syntax` in the workflow).
  Add a CI note that an ABI mismatch surfaces as a `set_language` failure caught by the golden tests.

- [ ] **16.6 Root index reconcile.** Confirm the root `AGENTS.md` "Crate index" now lists `config` and
  `syntax` (added by `new-crate` in tasks 2/6) and that `cargo xtask preflight` is `ok` (index ↔ disk
  reconciled). The `config → editor` arrow change (task 6.5) is already in place.

- [ ] **16.7 Run + commit.** `cargo xtask check` (full gate — fmt + clippy + test + preflight),
  `cargo xtask book` (the architecture book builds). Commit:

```
docs(syntax): reconcile Phase-3 charters, umbrella status, book + CI

Finalizes the syntax/config/editor charters to the as-built API,
marks umbrella §10 Phase 3 landed, adds both crates + the config->editor
arrow to the book/README, and notes the 11-grammar build cost in CI
(confirming the grammars compile with the runner's existing C compiler).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
```

---

## Self-review — spec §13 definition-of-done coverage

| §13 item | Covered by task(s) |
|---|---|
| 1. Golden highlights for all 11 languages over a viewport | 10 (Rust golden), 15 (the other 10 golden tests) |
| 2. Incremental reparse == full reparse (proptest); `input_edit_from_change` proptested | 9 (keystone proptest), 8 (`input_edit_from_change` proptest) |
| 3. Re-highlight + multi-run shaping holds 120 Hz; O(visible) gate still holds | 12 (multi-run prepaint), 14 (frametime bench + re-confirmed O(visible) gate) |
| 4. Off-thread parse cancels on a superseding keystroke; stale discarded; UI never blocks (plain-until-ready) | 9 (cancellation → `None`), 11 (generation supersession + `install_if_current`), 12 (no tree → uniform run) |
| 5. Degraded mode verified (pathological file skips highlighting, no hang) | 14 (`should_highlight` + test + view wiring) |
| 6. `cargo xtask check` green; coverage ≥90% on `syntax`/`config`; CI green incl. 11-grammar build | every task ends with `cargo xtask check`; 16 (CI grammar-build note) |

Type/signature consistency pinned across tasks: `StyleId` (task 1) used verbatim in `config`
(3/4), `syntax` (7/10), `editor` (11/12); `Syntax`/`reparse`/`input_edit_from_change` (8/9) consumed
unchanged by the editor (11); `HighlightMap`/`TokenCache`/`TokenRun` (10) consumed unchanged by the
editor holder + element (11/12); `highlight(tree, text, viewport, query, map)` finalized in 10.3 and
called identically in 11.

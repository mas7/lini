# `lini-syntax` — Charter (AGENTS.md)

## Purpose

The pure, headless syntax engine (L2): the language registry + bundled grammars + highlight queries;
per-buffer incremental tree-sitter parsing on `Snapshot`s; the off-thread, `Send` reparse + viewport
highlight; the per-line token cache; the `HighlightMap` builder. It is **theme-agnostic** — it maps
grammar captures to `lini_core::StyleId` via an injected resolver, never importing `config`. It owns
NO scheduling (the editor spawns the reparse), NO gpui, NO theme/color knowledge, NO injections
(single-layer; injections deferred — spec D7). `EditorSyntax` (the editor-side holder that wires a
`Syntax` + compiled `Arc<Query>` + `HighlightMap` + `TokenCache` cache + generation counter) lives in
`lini-editor`, NOT here.

## Public API contract

- `LanguageId` — an enum of the 12 grammar variants from 11 bundled crates (TypeScript and TSX share
  `tree-sitter-typescript`): `Rust, TypeScript, Tsx, JavaScript, Python, Go, C, Json, Markdown, Php,
  Html, Css`; and `language_for_path(path: &Path) -> Option<LanguageId>` (extension → language).
- `grammar(LanguageId) -> (tree_sitter::Language, &'static str)` — the language + its highlights
  query source (the const-naming adapter).
- `Syntax { tree, language, parsed_version }` (the per-buffer state) with `new()`, `tree()`,
  `language()`, `edit(&InputEdit)`, `set_tree(Tree, version)`, `clear_tree()`, `parsed_version()`.
- `input_edit_from_change(change: &ChangeSet, before: &Snapshot, after: &Snapshot) ->
  Vec<tree_sitter::InputEdit>`.
- `reparse(text: &Snapshot, old: Option<&Tree>, lang: LanguageId, cancelled: &dyn Fn() -> bool) ->
  Option<Tree>` — the pure, `Send` function the editor spawns off-thread (chunk-fed via
  `Snapshot::chunk_at_byte`; cancellable via progress callback returning `ControlFlow::Break`).
- `HighlightMap(Arc<[StyleId]>)` with `build(capture_names, resolve)` + `get`.
- `highlight(tree: &Tree, text: &Snapshot, viewport: Range<usize>, query: &Query,
  map: &HighlightMap) -> TokenCache` — raw `QueryCursor`, viewport-bounded to 16 KB + match-limit
  64; `TokenCache` (per visible row: `Vec<TokenRun>`), `TokenRun { style: StyleId, len: u32 }`.
- `should_highlight(snapshot: &Snapshot) -> bool` — degraded-mode guard: returns `false` for files
  >4 MiB or with any line >32 KiB; checked before spawning a reparse.
- `symbols(snapshot: &Snapshot, lang: LanguageId) -> Vec<Symbol>` — document-symbol extraction via
  the grammar's `tags.scm` (additive to the highlight engine, D4; same `reparse` + chunked
  `TextProvider` + raw `QueryCursor` pattern). Returns `[]` when `lang` has no tags query or the
  snapshot fails to parse. Collects **definitions only** (`@definition.<kind>` + `@name` per match;
  `@reference.*` skipped). `Symbol { name: String, kind: SymbolKind, byte_range: Range<usize>, line:
  u32 }` (`byte_range` spans the definition node; `line` is the 1-based start row from
  `byte_to_point(start).row + 1`). `SymbolKind` ∈ `{ Function, Method, Class, Interface, Module,
  Macro, Constant, Field, Type }` — exactly the `@definition.*` kinds the bundled grammars emit; an
  unrecognized kind is skipped. Note the kinds reflect the **grammar's** tags, not the language
  concept (PHP `method_declaration` → `Function`; Rust `struct`/`enum`/`type` → `Class`; only
  *declarations/signatures* and *abstract* classes are tagged in TS — concrete `class`/`function`
  bodies are not).
- `tags_query(lang: LanguageId) -> Option<&'static str>` — the tags-query const adapter mirroring
  `grammar()`. **Supported**: `Rust` (`tree_sitter_rust::TAGS_QUERY`), `JavaScript`, `Python`, `Go`,
  `C`, `Php` use their crate's `TAGS_QUERY` (verified against the pinned crates); `TypeScript` **and**
  `Tsx` use a **vendored, augmented** query (see *tags-query sources* below), one query shared by both
  grammars as with their highlights query. **Unsupported → `None`** (the grammar crate ships no
  `tags.scm`): `Json`, `Markdown`, `Html`, `Css` → `symbols` returns `[]` (the per-grammar seam, D4).
  `lini-search` does NOT depend on `syntax` — the workbench wires file → `Snapshot` → `symbols` →
  fuzzy candidates.

  ### tags-query sources

  Most grammars use their crate's bundled `TAGS_QUERY` verbatim. The one exception:

  - **TypeScript / TSX → vendored `crates/syntax/queries/typescript-tags.scm`** (`include_str!`d as
    `symbols::TYPESCRIPT_TAGS_QUERY`). `tree-sitter-typescript`'s upstream `TAGS_QUERY` tags only
    *signatures*/*abstract* declarations (`function_signature`, `method_signature`,
    `abstract_class_declaration`, `interface_declaration`, `module`) — it does NOT tag concrete
    `class_declaration` / `function_declaration` / arrow `lexical_declaration`, so Quick-Open over an
    ordinary `.ts`/`.tsx` file returned `[]`. The vendored query keeps every upstream `@definition.*`
    rule and ADDS the concrete rules `tree-sitter-javascript`'s tags query carries, adapted to the TS
    grammar's node/field names (verified against 0.23.2; compiles against both `LANGUAGE_TYPESCRIPT`
    and `LANGUAGE_TSX`). The compile-guard test asserts it compiles for both grammars.

  ### Known per-grammar limitations (reflect the grammar's tags, not the language concept)

  - Rust: an impl method is tagged twice by the grammar (`@definition.method` via `declaration_list`
    AND the standalone `@definition.function`); `symbols()` **deduplicates** by definition-node start,
    keeping the more-specific `Method`.
  - Go: only `type_spec` definitions surface as `Type`; the `type A = int` **alias** form
    (`type_alias`) is NOT surfaced.
  - PHP `method_declaration` → `Function` (not `Method`); Rust `struct`/`enum`/`union`/`type` →
    `Class`.
- `SyntaxError` (thiserror) for grammar load / query compile failures.

## Allowed dependencies

- `lini-core` (L0 — `StyleId`, `Point`)
- `lini-text` (L1 — `Snapshot`, `ChangeSet`, `chunk_at_byte`, `byte_to_point`)
- `tree-sitter` (0.26, ABI 13–15) + the 11 bundled grammar crates (one locked unit — never floated):
  `tree-sitter-rust`, `tree-sitter-typescript` (covers Tsx), `tree-sitter-javascript`,
  `tree-sitter-python`, `tree-sitter-go`, `tree-sitter-c`, `tree-sitter-json`, `tree-sitter-md`,
  `tree-sitter-php`, `tree-sitter-html`, `tree-sitter-css`
- `thiserror` (error derives)
- dev: `proptest`

A cold build compiles all 11 C grammars via their build scripts (cached after run 1 via the cargo
registry + `target/` cache). An ABI mismatch between `tree-sitter` core and a grammar crate surfaces
as a `set_language` failure and is caught by the golden integration tests
(`language::tests::*_grammar_loads_without_abi_panic`).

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

### Grammar const/conversion reference (verified — update in task 15 fan-out)

| Language | Crate + version | Language const | Conversion | Query const |
|----------|----------------|---------------|------------|-------------|
| Rust | `tree-sitter-rust 0.24.2` | `tree_sitter_rust::LANGUAGE` (`LanguageFn` from `tree_sitter_language`) | `tree_sitter::Language::from(tree_sitter_rust::LANGUAGE)` | `tree_sitter_rust::HIGHLIGHTS_QUERY` (`&'static str`) |

`LanguageFn` is defined in the `tree_sitter_language` crate; `tree_sitter::Language::from(LanguageFn)`
is the canonical conversion (verified against `tree-sitter 0.26.9`). The crate's own doc example uses
`&language.into()` (equivalent). The ABI roundtrip (`Parser::set_language` + `Query::new` on
`HIGHLIGHTS_QUERY`) is integration-tested in `language::tests::rust_grammar_loads_without_abi_panic`.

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

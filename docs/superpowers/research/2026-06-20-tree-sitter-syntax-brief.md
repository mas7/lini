# Tree-sitter Syntax Highlighting — Research Brief (for Phase 3)

**Date:** 2026-06-20. Primary-source-cited facts for building tree-sitter syntax highlighting in a
native Rust IDE (Lini) on GPUI. Verified against docs.rs (`tree-sitter 0.26.9`), crates.io, Zed
`zed-industries/zed` @ `f99df1a` (the rev gpui is pinned to), Helix/`tree-house`, tree-sitter.github.io.
Feeds `docs/superpowers/specs/2026-06-20-lini-phase3-syntax-design.md`.

## Three facts that reshape the umbrella spec's assumptions

1. **`set_timeout_micros` / `set_cancellation_flag` are GONE** (deprecated 0.25, removed 0.26).
   Cancellation is now a **`progress_callback` returning `ControlFlow::Break(())`** passed via
   `ParseOptions` to `parse_with_options`. Cancel-on-keystroke = the callback checks a generation
   `AtomicUsize`/version bumped by a newer edit.
2. **`tree-sitter-highlight` CANNOT do viewport-limited or incremental highlighting** — it re-parses
   the whole document (`old_tree = None`) every call, no byte-range param, needs a contiguous `&[u8]`.
   Zed and Helix do NOT use it. Use a **raw `QueryCursor` with `set_byte_range`** against your own
   incrementally-maintained `Tree`.
3. **"Parser-state snapshot every ~1000 lines" is folklore** — no line-indexed mid-parse checkpoint
   API exists. The real mechanisms: (a) incremental reparse via the edited old tree, (b) a wall-clock
   parse budget that aborts the current parse.

## 1. `tree-sitter` core (current)

- **Latest `tree-sitter` 0.26.9** (2026-05-19). Pin `tree-sitter = "0.26"`.
- **`InputEdit`** — six fields: `start_byte, old_end_byte, new_end_byte: usize` + `start_position,
  old_end_position, new_end_position: Point` (`Point { row, column }`, zero-based).
- **`Tree::edit(&mut self, edit: &InputEdit)`** — singular; loop for multiple edits.
- **The chunked/rope callback** (the old `parse_with` is removed):
  ```rust
  pub fn parse_with_options<T: AsRef<[u8]>, F: FnMut(usize, Point) -> T>(
      &mut self, callback: &mut F, old_tree: Option<&Tree>, options: Option<ParseOptions<'_>>,
  ) -> Option<Tree>
  ```
  Closure `FnMut(byte_offset, position) -> T: AsRef<[u8]>` returns the rope chunk at `byte_offset`;
  empty slice = EOF. Plain path: `parser.parse(text, Some(&old_tree))`.
- **Incremental reparse**: `old_tree.edit(&input_edit)` then `parse(new_text, Some(&old_tree))` →
  unchanged subtrees shared. Order: (a) mutate buffer, (b) build the matching `InputEdit`, (c)
  `tree.edit`, (d) `parse(.., Some(&tree))`.
- **Cancellation**: `ParseOptions { progress_callback: Option<&mut dyn FnMut(&ParseState) ->
  ControlFlow<()>> }`; return `ControlFlow::Break(())` to abort (`parse_with_options` → `None`).
  `ParseState::current_byte_offset()` throttles the cancel check.
- **Correctness invariant**: the `InputEdit` byte+row/col offsets must EXACTLY describe the applied
  edit — a mismatch silently corrupts the tree (no panic). Mint it at Lini's single conversion site
  from the same `ChangeSet` applied to the text.

## 2. Grammars & ABI

- Modern crates export **`LANGUAGE: LanguageFn`** (const from the `tree-sitter-language` crate), not the
  legacy `fn language()`. Consume: `tree_sitter::Language::from(tree_sitter_rust::LANGUAGE)`.
- **ABI** (the real compat axis, independent of crate semver): core 0.26.9 has `LANGUAGE_VERSION = 15`,
  `MIN_COMPATIBLE_LANGUAGE_VERSION = 13` → accepts grammars built for **ABI 13–15**. New core reading
  an old grammar is fine; the reverse panics at `set_language` (`LanguageError::Version`). **Pin core +
  every grammar as one unit; bump together; never let `cargo update` float a grammar.**
- **Lini's 11-grammar bundle** (Phase 3 choice — the umbrella 8 + PHP/HTML/CSS):

  | Lang | Crate | Notes |
  |---|---|---|
  | Rust | tree-sitter-rust | excellent |
  | TypeScript/TSX | tree-sitter-typescript | two consts `LANGUAGE_TYPESCRIPT`/`LANGUAGE_TSX`; laggard grammar — integration-test it |
  | JavaScript/JSX | tree-sitter-javascript | richest queries; `HIGHLIGHT_QUERY` (singular) |
  | Python | tree-sitter-python | excellent |
  | Go | tree-sitter-go | excellent |
  | C | tree-sitter-c | `HIGHLIGHT_QUERY` (singular) |
  | JSON | tree-sitter-json | config staple |
  | Markdown | **tree-sitter-md** | **NOT** `tree-sitter-markdown` (abandoned 2021); split `LANGUAGE`+`INLINE_LANGUAGE` |
  | PHP | tree-sitter-php | `LANGUAGE_PHP`/`LANGUAGE_PHP_ONLY`; injection-heavy (PHP-in-HTML) — outer-only in v1 |
  | HTML | tree-sitter-html | injection-heavy (`<script>`/`<style>`) — outer-only in v1 |
  | CSS | tree-sitter-css | clean |

- **Const-naming inconsistencies** (an adapter table papers over them): language const is `LANGUAGE`
  except TS (`LANGUAGE_TYPESCRIPT`/`_TSX`), PHP (`LANGUAGE_PHP`), md (`LANGUAGE`/`INLINE_LANGUAGE`);
  highlights query const is `HIGHLIGHTS_QUERY` (rust/json/python/go/ts/html/css) vs `HIGHLIGHT_QUERY`
  singular (js/c). Grammars bundle their `.scm` as exported `&str` consts — no `.scm` files to ship.
- **Build cost**: each grammar vendors generated C (`parser.c` + sometimes `scanner.c`) compiled via
  `build.rs` + `cc`; needs a C compiler (CI already has one for gpui); each `parser.c` is a large
  generated table → real clean-build time at 11 grammars.

## 3. Highlighting: raw `QueryCursor` (NOT `tree-sitter-highlight`)

| Requirement | `tree-sitter-highlight` | raw `QueryCursor` |
|---|---|---|
| Viewport byte range | ❌ | ✅ `set_byte_range(Range<usize>)` |
| Incremental (reuse old tree) | ❌ (`None` every call) | ✅ pass `Some(&old_tree)` |
| Off-thread on a snapshot | ❌ | ✅ query a `Send` snapshot tree |
| Rope / non-contiguous | ❌ `&[u8]` only | ✅ generic `TextProvider` |

`QueryCursor`: `set_byte_range(viewport)`, then `captures(&query, node, text_provider)` yields
`(QueryMatch, usize)` in document order. `.scm` captures are dot-separated (`@function.builtin`) with
longest-prefix fallback; predicates `#eq?`/`#match?`/`#any-of?`; `@local.*` (locals), `@injection.*`
(injections — deferred).

## 4. How Zed does it (primary source, @ `f99df1a`)

- **Storage** (`crates/language/src/syntax_map.rs`): `SyntaxSnapshot { layers: SumTree<SyntaxLayerEntry>,
  parsed_version, .. }`; each layer holds a `tree` + anchored range. Sum-tree summary tracks depth +
  range → layers overlapping a viewport found in log time. (For v1, a `Vec<Layer>` of one suffices.)
- **Incremental reparse**: `interpolate` derives `tree_sitter::InputEdit`s (layer-relative) from
  `edits_since(parsed_version)`, `tree.edit`s; `reparse_with_ranges` reparses only changed layers with
  the interpolated old tree as `old_tree`.
- **Highlight ranges for a viewport**: `get_highlights(range)` sets **`cursor.set_byte_range(range)`**
  per layer; `BufferChunks::next` keeps a stack of `(end_byte, HighlightId)`, emits
  `Chunk { text, syntax_highlight_id }`.
- **Scope→style map** (`language_core/src/highlight_map.rs`): **`HighlightMap(Arc<[Option<HighlightId>]>)`**
  indexed by capture id; `HighlightId(NonZeroU32)` niche-packs `Option`; `get(capture_id)` is O(1).
  Built **once per (grammar, theme)**; longest-dotted-prefix in `SyntaxTheme::highlight_id` (a
  `BTreeMap` + dot-boundary `rfind`).
- **The TextRun seam** (Lini's exact seam): `chunk.syntax_highlight_id → HighlightStyle →
  text_style.highlight(style) → gpui::TextRun { len, font, color, .. }`, accumulate `Vec<TextRun>`,
  `shape_line(line, font_size, &runs, None)`.
- **Off-thread/supersession**: `Buffer::reparse` does cheap `interpolate` on main, tries a sync parse
  under `sync_parse_timeout`, else `cx.background_spawn(snapshot.reparse(...))`; on completion checks
  `version.changed_since(parsed_version)` and discards if stale. **No cancel flag — supersession by
  version.** Per-frame query bounded by `MAX_BYTES_TO_QUERY = 16*1024` + `set_match_limit(64)`.
- gpui does **NOT** depend on/re-export tree-sitter → **Lini pins its own** `tree-sitter` + grammars.

Source: syntax_map.rs · buffer.rs · language_core/src/highlight_map.rs · editor/src/element.rs (all at
github.com/zed-industries/zed/blob/f99df1a155673598965d35b73528557cedcfe6f2/…).

## 5. Off-thread / incremental architecture

Edit old tree → `parse(text, Some(&old_tree))`. Zed spawns a detached background parse per edit, stale-
tolerant; Helix parses synchronously under a 500 ms timeout. Responsiveness: render the most recent
finished snapshot (stale-tolerant), `interpolate` keeps stale tokens roughly positioned, highlight
visible rows first via `set_byte_range`; if no tree, render plain text. `Parser::reset()` before
parsing a *different* document.

## 6. Token cache & renderer seam

Per-line **run-length** token list — not per-char. Lini: a per-line `Vec<(StyleId: u32, len: u32)>`
(bit-pack into `u64` if desired) + an `Arc<[ResolvedStyle]>` indexed by `StyleId`. The element walks a
line's runs, slices the byte span, emits one `TextRun` per run for `shape_line`. Precompute
`capture_id → StyleId` as a flat array once per (grammar, theme) (Zed `HighlightMap`); the renderer
only array-indexes. Bound the cache to visible+margin, evict off-screen, recompute lazily on scroll.

## 7. Themes / token colors

Capture name → color via **longest-dotted-prefix fallback** (Helix: `keyword = "#.."`,
`"keyword.control" = { fg = "..", modifiers = ["bold"] }` — dotted keys quoted; `function.builtin.static`
→ `function.builtin` → `function`). Store `BTreeMap<String, StyleId>`, resolve via dot-boundary `rfind`
(copy Zed `SyntaxTheme::highlight_id`'s dot-boundary check so `key` ≠ `keyword`). Target Helix's canonical
scope set: `keyword(.control.*/.operator), function(.builtin/.method/.macro), type(.builtin), string(.escape),
comment(.line/.block.doc), constant(.builtin/.numeric), variable(.parameter/.member), punctuation(.delimiter/
.bracket), operator, namespace, attribute, tag, label, constructor`. Keep UI scopes separate from syntax.

## 8. Risks & pinning

- **Lini pins its own** `tree-sitter = "0.26"` + the 11 grammar crates (nothing transitive from gpui).
  Copy Zed's known-good pin set as a starting point; lock core + grammars together (ideally `=x.y.z`).
- **Cancellation**: design against `ParseOptions` + `ControlFlow::Break`, NOT the removed
  `set_timeout_micros`.
- **Large files / long lines**: no published asymptotic bound; pathologies are long minified lines /
  huge JSON. Degraded knobs that ship in practice: Helix's 500 ms parse timeout; Zed's 16 KB query
  window + 64-match cap. **Recommend a wall-clock parse budget (progress callback) + a byte/line
  threshold that skips reparse.**
- **Injections deferred**: HTML/PHP/CSS highlight as the OUTER language only in v1 (`<script>`/`<style>`
  / PHP-embedded HTML not sub-highlighted until injections land — a later add).
- **Incremental-reparse correctness**: derive the `InputEdit` from the same `ChangeSet` applied to the
  text, at the single conversion site.

## Recommended Phase 3 approach (carried into the spec)

1. **Pin** `tree-sitter = "0.26"` (ABI 15) + the 11 grammars as one unit.
2. **Raw `QueryCursor` + your own incremental `Tree`** (NOT `tree-sitter-highlight`); `InputEdit` minted
   at the conversion site from the `ChangeSet`.
3. **Off-thread** parse on the cheap `Snapshot` (gpui background executor); supersede by version via a
   generation `AtomicUsize` + `ParseOptions` `ControlFlow::Break`; sync fast-path for small edits.
4. **Highlight viewport-first** (`set_byte_range`); per-line bit-packed `(StyleId, len)` runs; flat
   `Arc<[Option<StyleId>]>` capture→style per (grammar, theme); element builds `Vec<TextRun>` →
   `shape_line`.
5. **Themes**: TOML, longest-dotted-prefix `rfind`; one bundled dark theme; map design-reference token
   names onto the canonical scope set.
6. **Degraded mode**: parse budget + byte/line threshold; stale/plain until the parse lands.
7. **Defer**: injections (embedded langs) and the sum-tree-of-layers; a `Vec<Layer>` of one suffices.

## Source URLs (primary)
- tree-sitter core: https://docs.rs/tree-sitter/0.26.9/tree_sitter/ · [Parser](https://docs.rs/tree-sitter/0.26.9/tree_sitter/struct.Parser.html) · [ParseOptions](https://docs.rs/tree-sitter/0.26.9/tree_sitter/struct.ParseOptions.html) · [InputEdit](https://docs.rs/tree-sitter/0.26.9/tree_sitter/struct.InputEdit.html) · [QueryCursor](https://docs.rs/tree-sitter/latest/tree_sitter/struct.QueryCursor.html)
- tree-sitter docs: https://tree-sitter.github.io/tree-sitter/using-parsers/3-advanced-parsing.html · https://tree-sitter.github.io/tree-sitter/3-syntax-highlighting.html
- avoid for viewport/incremental: https://docs.rs/tree-sitter-highlight/latest/tree_sitter_highlight/
- Zed (pinned f99df1a): crates/language/src/syntax_map.rs · crates/language_core/src/highlight_map.rs · crates/editor/src/element.rs · ABI issue #24632 · https://zed.dev/blog/syntax-aware-editing
- Helix/tree-house: https://helix-editor.com/news/release-25-07-highlights/ · https://github.com/helix-editor/tree-house · https://docs.helix-editor.com/themes.html
- grammars (crates.io): tree-sitter-{rust,typescript,javascript,python,go,c,json,php,html,css} · markdown = tree-sitter-md · tree-sitter-language

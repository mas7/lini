# Lini Phase 3 — Syntax Highlighting Design

**Date:** 2026-06-20 · **Umbrella:** `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` (§4.3,
§5.2, §6.2, §10 Phase 3). **Predecessors:** Phase 2 (`crates/editor`+`crates/lini`, the GPUI surface)
+ Phase 2.1 (input fixes). **Research:** `docs/superpowers/research/2026-06-20-tree-sitter-syntax-brief.md`.
**Status:** approved design — ready for implementation plan.

## 1. Summary

The visible viewport renders tree-sitter syntax colors. Parsing is **incremental and off-thread** on
Lini's cheap O(1) `Snapshot`s, cancel-on-keystroke by version; highlighting is **viewport-first** via a
raw `QueryCursor::set_byte_range`; the per-line **token cache** feeds **multiple `TextRun`s per line**
into the existing `EditorElement` shaping path — without dropping below 120 Hz. Two new crates land:
`crates/syntax` (L2, the parse/highlight engine, headless) and a themes-only `crates/config` (L1).
This phase also reworks the element's per-line read path, folding in the deferred Phase-2 perf items.

## 2. Settled decisions

- **D1 — Crates:** `crates/syntax` (L2) for parsing/highlight/token-cache + a thin **themes-only**
  `crates/config` (L1). Full layered settings stay Phase 5.
- **D2 — Languages:** an **11-grammar bundle** — Rust, TypeScript/TSX, JavaScript/JSX, Python, Go, C,
  JSON, Markdown (`tree-sitter-md`), PHP, HTML, CSS.
- **D3 — Execution:** **off-thread incremental** parse on `Snapshot`s, supersede by version (a
  generation `AtomicUsize` + the `ParseOptions` `progress_callback` → `ControlFlow::Break`), with a
  **synchronous fast-path** for small edits. (`set_timeout_micros` is gone in tree-sitter 0.26.)
- **D4 — Highlighting:** **raw `QueryCursor`** + our own incrementally-`edit`ed `Tree` — NOT
  `tree-sitter-highlight` (it can't do viewport/incremental). `set_byte_range(viewport)`.
- **D5 — Pinning:** Lini pins its OWN `tree-sitter = "0.26"` (ABI 15) + the 11 grammar crates as one
  locked unit (nothing transitive from gpui).
- **D6 — Layering refinement:** `StyleId` is a pure `core` value type; `syntax` is **theme-agnostic**
  (it maps grammar captures → `StyleId` via an injected resolver); `config` owns `StyleId → style`;
  the `editor` joins them. This adds **`config` to `editor`'s allowed deps** (a `core`-downward dep) —
  the one Constitution arrow change this phase needs (the editor renders themed text).
- **D7 — Injections deferred:** HTML/PHP/CSS highlight as the **outer language only** in v1.

## 3. Scope

**In:** the two crates; incremental off-thread parsing; viewport highlighting; the token cache; one
bundled dark theme + the TOML theme loader; the editor multi-`TextRun` rework; the 11 grammars;
degraded mode; the deferred Phase-2 perf fixes (INT-1 per-frame `String`, PERF-1 the shaping bench).

**Out (deferred):** **injections / embedded languages** (the sum-tree-of-layers; a `Vec<Layer>` of one
suffices); user/layered settings + multiple themes + live theme reload (Phase 5 `config`); a language
picker UI; symbol/outline (`tags` queries); LSP. R1 (`content_mask`) lands here opportunistically with
the element rework or stays noted.

## 4. Crate structure (charter-first, layering-correct)

- **`core` (L0):** gains `StyleId(u32)` (a plain newtype; `StyleId::DEFAULT` = 0 = unstyled). That's it.
- **`crates/config` (L1) → `core`:** the themes-only crate. `Theme` (a style table + a
  `scope → StyleId` index), `ResolvedStyle { color: Rgba, bold, italic, underline }`, `Rgba`,
  `resolve(scope: &str) -> StyleId` (longest-dotted-prefix), `style(StyleId) -> &ResolvedStyle`, and
  one bundled default dark theme (embedded TOML). Parser/grammar-agnostic.
- **`crates/syntax` (L2) → `core`, `text`:** the language registry + the 11 grammars + their highlight
  queries; per-buffer incremental parsing; the pure, `Send` off-thread reparse + viewport highlight;
  the token cache; the `HighlightMap` builder. **Theme-agnostic, no gpui, headless, proptestable.**
- **`editor` (L4) → `core`, `text`, `syntax`, `config` (+ gpui):** drives the parse (on gpui's
  background executor), holds the token cache + the `HighlightMap`, and in `prepaint` turns token runs
  into `Vec<TextRun>`. Joins `syntax` (captures) and `config` (colors).
- **`lini` (L6):** wires a default `Theme` (config) into the `EditorView` and selects the language by
  file extension on CLI load.

Both new crates are scaffolded via `cargo xtask new-crate <name>` (charter before source). The
governance task adds `config`'s row to `CRATE_DEPS`/`LAYERS` and adds `config` to `editor`'s allowed
set (AGENTS.md arrow + `CRATE_DEPS`), mirroring D6.

## 5. Parsing engine (`syntax`) — incremental, off-thread, snapshot-based

```rust
pub struct Syntax { tree: Option<tree_sitter::Tree>, language: LanguageId, parsed_version: u64 }
```
- **Mint the `InputEdit` in `syntax`, from the single conversion site.** A helper in `syntax` (which
  alone has both `text` and `tree-sitter`) converts a `ChangeSet` + the pre/post `Snapshot`s into
  `tree_sitter::InputEdit { start_byte, old_end_byte, new_end_byte, start_position, old_end_position,
  new_end_position }`, taking the `Point` offsets from `Snapshot::byte_to_point` (text's single
  conversion site) — byte AND row/col from the SAME change applied to the text, so they can't drift (a
  mismatch silently corrupts the tree).
- **On edit (UI thread, cheap):** `tree.edit(&input_edit)` on the current tree (interpolation keeps
  stale tokens roughly positioned) + bump a generation `AtomicUsize`.
- **Reparse (pure, `Send`):** `fn reparse(text: &Snapshot, old_tree: Option<&Tree>, lang: LanguageId,
  cancelled: &dyn Fn() -> bool) -> Option<Tree>` — feeds the rope to `parser.parse_with_options` via the
  chunked callback `FnMut(usize, Point) -> &[u8]`, reading the `Snapshot` **chunk-by-chunk** through a
  small `text::Snapshot::chunk_at_byte` accessor added this phase (so a large file is never slurped into
  one `String`), with `Some(old_tree)` (subtree reuse) and a
  `ParseOptions` whose `progress_callback` returns `ControlFlow::Break` when `cancelled()` (a newer
  generation exists). Returns `None` on cancel. **This is the function the editor spawns off-thread.**
- **Supersession:** the editor checks the buffer version on completion and discards a stale tree
  (Zed-style). A **synchronous fast-path** tries `reparse` under a small wall-clock budget first; if it
  exceeds the budget, fall to the background executor and render stale/plain meanwhile.

## 6. Highlight pipeline (`syntax`) — viewport-first

```rust
pub fn highlight(tree: &Tree, text: &Snapshot, viewport: Range<usize>, map: &HighlightMap) -> TokenCache;
pub struct TokenCache { /* per visible row: Vec<TokenRun> */ }
pub struct TokenRun { pub style: lini_core::StyleId, pub len: u32 } // bit-pack into u64 if desired
pub struct HighlightMap(std::sync::Arc<[lini_core::StyleId]>); // indexed by tree-sitter capture id
impl HighlightMap {
    /// Built ONCE per (grammar, theme): map each capture name to a StyleId via the theme resolver.
    pub fn build(capture_names: &[&str], resolve: impl Fn(&str) -> lini_core::StyleId) -> Self;
    pub fn get(&self, capture_id: usize) -> lini_core::StyleId; // O(1), DEFAULT past the end
}
```
A raw `QueryCursor` with `set_byte_range(viewport)` runs the grammar's `HIGHLIGHTS_QUERY`; captures are
walked with a stack (clamp at capture/line boundaries) into per-row run lists, each run tagged with the
`HighlightMap`-resolved `StyleId`. Per-frame query work bounded like Zed (`MAX_BYTES_TO_QUERY ≈ 16 KB`,
`set_match_limit(64)`). Cache holds visible+margin rows; off-screen rows evicted; recompute lazily on
scroll. The token cache holds `StyleId` (theme-applied) — rebuilt on a theme change (rare).

## 7. Themes (`config`)

TOML: `keyword = "#c586c0"`, `"keyword.control" = { fg = "#...", bold = true }` (dotted keys quoted).
`Theme::resolve(scope)` does **longest-dotted-prefix `rfind`** with a dot-boundary check (so `key` ≠
`keyword`), assigning a `StyleId` per distinct resolved style; `style(StyleId)` returns the
`ResolvedStyle`. One bundled dark theme ships (embedded `&str` TOML). Target the canonical scope set
(Helix's baseline — `keyword(.control.*/.operator)`, `function(.builtin/.method/.macro)`,
`type(.builtin)`, `string(.escape)`, `comment(.line/.block.doc)`, `constant(.builtin/.numeric)`,
`variable(.parameter/.member)`, `punctuation(.delimiter/.bracket)`, `operator`, `namespace`,
`attribute`, `tag`, `label`, `constructor`); map `design-reference` token names onto it.

## 8. The editor seam (reworks the per-line shaping path)

`EditorElement::prepaint` (per visible row):
1. read the row's `Vec<TokenRun>` from the editor-held `TokenCache` (or plain-one-run if no tree yet);
2. for each run, slice the line's byte span and build a `gpui::TextRun { len, font, color, .. }` where
   `color = config.theme.style(run.style).color → gpui` (DEFAULT → the editor foreground);
3. `window.text_system().shape_line(text, font_size, &runs, None)`.
This is exactly Zed's `BufferChunks → TextRun` path. **Folded-in Phase-2 fixes:** INT-1 — feed the
borrowed line `&str` (single-chunk fast path) into the `SharedString`, dropping the avoidable per-frame
`String`; PERF-1 — add a real prepaint+paint frametime bench (via `VisualTestContext`) measuring
multi-run shaping over the 20k-line buffer, and rename the projection/edit microbenches. No tree
ready → one uniform run (today's behavior), so rendering never blocks on the parser.

## 9. Languages (11) + the injection caveat

`tree-sitter = "0.26"` (ABI 15, accepts 13–15) + the 11 grammar crates pinned together. A small
**const-naming adapter** in `syntax` papers over the inconsistencies (`LANGUAGE` vs
`LANGUAGE_TYPESCRIPT`/`_TSX`/`LANGUAGE_PHP`; md's `LANGUAGE`/`INLINE_LANGUAGE`; `HIGHLIGHTS_QUERY` vs
`HIGHLIGHT_QUERY` singular for js/c). A registry maps file extension → `LanguageId` → `(Language,
highlights_query)`. **Injections deferred (D7):** HTML's `<script>`/`<style>`, PHP-embedded HTML, and
CSS-in-HTML are highlighted as the OUTER language only until injections land. **Build cost:** 11 C
grammars compile at build time (CI already has a C compiler for gpui; clean-build time grows — note in
the CI charter).

## 10. Threading model + degraded mode

The editor owns the scheduling (it has gpui's background executor; `syntax` stays headless): on edit →
`tree.edit` + bump generation (UI thread) → spawn `reparse` on `cx.background_spawn` against a
`Snapshot` → on completion, if the version is current, install the new tree + re-highlight the viewport
+ `cx.notify()`; else discard. **No async between the UI and the buffer** — the parse reads a
`Snapshot`, never the live buffer. **Degraded mode:** a wall-clock parse budget (via the progress
callback) + a byte/line threshold (named consts) that skips highlighting entirely on pathological
files (long minified lines); render plain text. Single-layer (`Vec<Layer>` of one).

## 11. Public API delta

| Crate | Addition |
|---|---|
| `core` | `StyleId(u32)` (+ `DEFAULT`) |
| `text` | `Snapshot::chunk_at_byte(byte) -> (&str, usize)` (chunk + its start byte) for the parser callback — charter update |
| `config` (new) | `Theme`, `ResolvedStyle`, `Rgba`, `resolve`/`style`, `default_dark_theme()` |
| `syntax` (new) | `LanguageId`, `language_for_path`, `Syntax`/`reparse`/`input_edit_from_change`, `highlight`, `TokenCache`/`TokenRun`, `HighlightMap` |
| `editor` | the syntax wiring (held `Syntax` + `HighlightMap` + `TokenCache`); `prepaint` multi-run shaping; the background-parse task; takes a `Theme` |
| `lini` | loads `default_dark_theme()`, selects language by extension |

## 12. Testing strategy

- **`syntax` (pure, the gate):** golden highlight tests per language (parse a known snippet, assert the
  `(StyleId-or-capture, span)` runs over a viewport — deterministic, tests-as-docs); the keystone
  property — **incremental reparse (`edit` + `parse(Some(old))`) == full reparse** (proptest over random
  edits, assert identical token output); `input_edit_from_change` correctness (the `InputEdit` matches
  the applied `ChangeSet`); the `HighlightMap` build + `get`; the token-cache run construction;
  degraded-mode threshold. Cancellation: a `reparse` with an always-true `cancelled` returns `None`.
- **`config` (pure):** longest-dotted-prefix resolution (`function.builtin.static` → `function.builtin`
  → `function`; `key` ≠ `keyword`); the bundled theme parses; `StyleId`↔style round-trip.
- **`editor`:** a `gpui::test` smoke that a highlighted buffer renders multi-run without panic; the
  token-run → `TextRun` mapping (a unit assertion); the real prepaint+paint frametime bench.
- Coverage ≥90% on the pure `syntax`/`config` crates; `cargo doc` warning-free.

## 13. Gate / definition of done

1. Golden highlights correct for all 11 languages over a viewport.
2. Incremental reparse == full reparse (proptest); `input_edit_from_change` proptested.
3. Re-highlight + multi-run shaping holds the **120 Hz budget** (the frametime bench; the deterministic
   O(visible) gate from Phase 2 still holds — only visible rows queried/shaped).
4. Off-thread parse cancels on a superseding keystroke; a stale parse is discarded; the UI never blocks
   on the parser (plain-until-ready).
5. Degraded mode verified (a pathological file skips highlighting, no hang).
6. `cargo xtask check` green; coverage ≥90% on `syntax`/`config`; CI green (incl. the 11-grammar build).

## 14. Risks & mitigations

- **ABI mismatch** → pin core + every grammar as one locked unit; integration-test TS (the laggard).
- **`InputEdit` offset drift** → mint it at the single conversion site from the applied `ChangeSet`;
  the reparse==full-reparse proptest catches drift.
- **CI build time** (11 C grammars) → cache the build; accept a slower cold run; note in the charter.
- **Per-frame cost** with multi-run shaping → viewport-only query (bounded 16 KB/64-match), bounded
  token cache, the HighlightMap built once per (grammar, theme); the frametime bench guards it.
- **Layering creep** (`config` into `editor`) → a justified single arrow change (editor renders themed
  text); `StyleId` in `core` keeps `syntax` theme-agnostic so no `syntax↔config` coupling.

## 15. Deferred (explicitly)

Injections / embedded languages + the sum-tree-of-layers; user/layered settings, multiple themes, live
reload (Phase 5); a language-picker UI; `tags`/symbols; LSP. These are out of Phase 3.

## 16. Plan shape

The implementation plan proves the pipeline **end-to-end on Rust first** — `core::StyleId` → `config`
(theme + bundled dark) → `syntax` (Rust grammar, parse, incremental, highlight, token cache) → the
`editor` multi-`TextRun` rework → Rust syntax colors on screen, off-thread, holding 120 Hz — and only
THEN a **fan-out task** adds the other 10 grammars (mechanical per language: add crate + register via
the const adapter + a golden test). This reconciles the full 11-language deliverable with a sane,
de-risked build order, and keeps each task independently testable.

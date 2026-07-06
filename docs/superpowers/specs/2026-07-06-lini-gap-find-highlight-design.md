# Lini Gap — Find/Replace & Highlight Decorations (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 2

**Goal:** Turn lini's single-shot literal/regex find bar into a full find-and-replace surface, and add
the family of editor highlight decorations VS Code ships — bracket matching + jump, rainbow bracket
pairs, occurrence highlight under the cursor, clickable links, and unicode/invisible-char hazards.

---

## 1. Summary

lini already has the two seams this area needs. Buffer-local find lives in `crates/workbench/src/find.rs`
(`FindState` holds ordered match byte-ranges + an active index; `FindView` recomputes on keystroke and
emits `FindEvent::{Highlights, RevealRange, Dismissed}`), and the editor already paints those match
ranges through a **generic per-visible-row quad path**: `crates/editor/src/projection.rs::ranges_spans_for_row`
clips an arbitrary `&[Range<usize>]` to each visible row, and `crates/editor/src/element.rs` maps those
clipped spans to pixels via `line.x_for_index` and fills them with `FIND_HIGHLIGHT_COLOR` (the same loop
shape as `SELECTION_COLOR`). Every editing mutation funnels through `Buffer::apply(Transaction) -> ChangeSet`,
and `ChangeSet::map_pos` remaps stale offsets — exactly what replace-all needs to keep the remaining match
ranges valid after each edit.

This area splits cleanly into two halves by dependency:

- **Ships on the existing seams (no enabler blocker):** find-and-replace (extends `FindState`/`FindView`
  + applies edits through `Buffer::apply`), and bracket matching highlight + jump/select-to-bracket
  (a pure char-scan matcher in `text`, painted through a small dedicated highlight slot that mirrors the
  existing `find_highlights` slot on `EditorView`).
- **Renders THROUGH the decorations model** owned by
  `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`: bracket-pair colorization,
  occurrence highlight, clickable links, and unicode/invisible-char highlighting. This area does **not**
  build a second decoration store. It owns the **pure providers** (interval computation + a
  `DecorationClass` tag) and the interaction glue (cmd-click, jump commands); the edit-tracked interval
  tree, the `DecorationSet`, and the class-driven generalization of the element's quad paint loop are
  owned by the core-model-view enabler.

**Dependencies (enabler specs — do not redefine these here):**

- **Decorations model** (edit-tracked interval tree in `text`/`core` + the generalized class-driven paint
  loop in `crates/editor/src/element.rs`) →
  `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. Required by features 3, 4, 5, 6.
- **Word/subword boundary classifier** in `text` →
  `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`. Required by feature 4
  (occurrence = word under cursor) and by find-and-replace's whole-word toggle.
- **LSP client subsystem** →
  `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`. Optional upgrade path for
  feature 4 (`textDocument/documentHighlight` read/write occurrences); the syntactic fallback is owned here.

What it unlocks: a real editor-grade find/replace loop and the decoration vocabulary (background fill,
underline, glyph outline, rainbow depth) that later phases (diagnostics squiggles, inline blame, diff
gutters) reuse.

---

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| FH-D1 | Where does the bracket matcher live | A **pure** char-scan `text::bracket` module (L1, proptested). Config-driven pair table (`()[]{}`), depth-balanced. Syntax-aware skipping of brackets inside strings/comments is **deferred** (would consult `TokenCache` at the editor layer). **Recommended default:** pure char-scan now. |
| FH-D2 | How is the matched-bracket pair highlighted | A dedicated `bracket_highlights: Vec<Range<usize>>` slot on `EditorView`, painted by the **existing** `ranges_spans_for_row` + quad path with a distinct `BRACKET_MATCH_COLOR`. Mirrors the sanctioned `find_highlights` slot, so it ships **before** the decorations model. Migrate to a decoration class later. |
| FH-D3 | Replace-all edit shape | One `Transaction` carrying every replacement change, applied once through `Buffer::apply`; remaining/subsequent state is reconciled via the returned `ChangeSet::map_pos`. Avoids N re-parses. **Recommended default.** |
| FH-D4 | Capture-group + preserve-case replacement | Use `regex::Captures::expand` for `$1`/`${name}` templating; preserve-case is a pure post-pass (`text::replace_case`) that copies the match's case shape (all-lower / all-upper / Title) onto the expansion when the toggle is on. |
| FH-D5 | Whole-word find | Reuse `lini_search::QueryKind::Word`; `build_regex` wraps the escaped literal in `\b…\b`. No new matcher. |
| FH-D6 | Find-in-selection scope | `FindState::search` gains an optional `scope: Option<Range<usize>>`; matches are intersected with it. The scope is seeded from the primary selection when it is non-empty at open time. |
| FH-D7 | Bracket-pair colorization data | A pure `text::bracket::pair_tree` produces `(open_range, close_range, depth)` triples; the provider emits one decoration per bracket char tagged `BracketPairDepth(depth % N)`. Colors come from `Theme` (a `bracket_colors: Vec<Rgba>` palette; falls back to a built-in 3-color cycle). |
| FH-D8 | Occurrence source | Syntactic default: the word under the caret (via the word classifier) matched literally + whole-word across the buffer, tagged `OccurrenceRead`. LSP `documentHighlight` (read/write distinction) is an **optional** upgrade behind the LSP enabler. **Recommended default:** syntactic now. |
| FH-D9 | Link detection | A pure `text::link` regex scanner over row text (URLs `https?://…`, plus `file:` / bare `./path` paths). Decorations tagged `Link` (underline); cmd/ctrl-click is hit-tested in `EditorElement` and dispatched to an open handler. Scanned over **visible rows only** each frame (O(visible)). |
| FH-D10 | Unicode hazard classes | A pure `text::unicode_hazard` classifier flags: zero-width / invisible (Cf, ZWSP, BOM), bidi controls, and "ambiguous/confusable" (a curated table). Tagged `UnicodeHazard`, rendered as a glyph outline box (decoration `Outline` style). Off by default for known-multilingual content is **deferred**; v1 flags always. |
| FH-D11 | Find history | A bounded `VecDeque<String>` (cap 50) of committed find + replace strings held on `FindView`; Up/Down in the find field cycles it. In-memory only (no on-disk persistence in phase 2). |

---

## 3. Architecture

Shared reuse across every feature below: the pure interval computations live in `text` (L1, proptested);
the editor renders them either through the existing `projection::ranges_spans_for_row` + `element.rs`
quad loop (bracket match) or through the **decorations model's** class-driven paint loop (bracket color,
occurrence, links, unicode) owned by the core-model-view enabler. No feature adds a bespoke render path.

### 3.1 Bracket matching highlight + jump-to / select-to bracket

**Pure model (`crates/text/src/bracket.rs`, new).** A char-scan matcher over a `Snapshot`. The pair table
is data:

```rust
/// One bracket pair kind: the open and close characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BracketPair { pub open: char, pub close: char }

/// The default pairs lini recognizes: (), [], {}.
pub const DEFAULT_PAIRS: &[BracketPair] = &[
    BracketPair { open: '(', close: ')' },
    BracketPair { open: '[', close: ']' },
    BracketPair { open: '{', close: '}' },
];

/// If `byte` sits on (or immediately after) a bracket char, return the byte range of that
/// bracket and the byte range of its balanced partner, else `None`. O(distance to partner).
pub fn match_at(snap: &Snapshot, byte: usize, pairs: &[BracketPair])
    -> Option<(Range<usize>, Range<usize>)>;

/// Scan forward/backward balancing nesting; used by both `match_at` and the jump command.
fn find_partner(snap: &Snapshot, at: usize, pair: BracketPair, forward: bool) -> Option<usize>;
```

**Render/interaction.** `EditorView` gains `bracket_highlights: Vec<Range<usize>>` (parallel to the existing
`find_highlights`) plus `set_bracket_highlights`. On every selection change the view recomputes
`bracket::match_at(&snap, sel.primary().head, DEFAULT_PAIRS)` and stores the two ranges (or clears them).
`EditorElement` gains a `bracket_highlights` field cloned each frame; `prepaint` gathers per-visible-row
spans with the **existing** `projection::ranges_spans_for_row`, and `paint` fills them with a new
`BRACKET_MATCH_COLOR` using the identical quad loop already used for `FIND_HIGHLIGHT_COLOR`.

Jump/select commands live in `crates/editor/src/input.rs` (pure `Selection` transforms) + `EditorView`
handlers: `jump_to_bracket` moves the primary caret to the partner (`Selection::cursor(partner.start)`);
`select_to_bracket` extends the selection to the partner. Registered as `editor.jumpToBracket` /
`editor.selectToBracket` in `crates/workbench/src/commands_setup.rs`.

**Files:** create `crates/text/src/bracket.rs`; modify `crates/text/src/lib.rs` (export), `crates/editor/src/view.rs`
(slot + recompute + `set_bracket_highlights`), `crates/editor/src/element.rs` (field + gather + `BRACKET_MATCH_COLOR` quad loop),
`crates/editor/src/input.rs` (`jump_to_bracket`/`select_to_bracket` + `actions!`), `crates/workbench/src/commands_setup.rs` (register).

### 3.2 Find-and-replace: replace one/all, whole-word, capture groups, preserve-case, seed-from-selection, history, find-in-selection

**Pure model (`crates/workbench/src/find.rs`, extend).** `FindState` gains an optional match scope and a
replacement planner; the actual mutation is a `text::Transaction` applied through `Buffer::apply` at the
view layer.

```rust
impl FindState {
    /// Recompute matches, optionally clipped to `scope` (find-in-selection).
    pub fn search(&mut self, text: &str, query: &Query, cursor: usize,
                  scope: Option<Range<usize>>) -> Result<(), FindError>;

    /// The active match's replacement range + expanded text (capture groups + preserve-case),
    /// or `None` when there is no active match. Pure — the caller wraps it in a Transaction.
    pub fn replacement_at_active(&self, text: &str, query: &Query, replace: &str,
                                 preserve_case: bool) -> Option<(Range<usize>, String)>;

    /// All (range, replacement) edits, right-to-left, for replace-all in one Transaction.
    pub fn replacements_all(&self, text: &str, query: &Query, replace: &str,
                            preserve_case: bool) -> Vec<(Range<usize>, String)>;
}
```

`replacement_at_active`/`replacements_all` compile the regex once, run `Captures::expand` for the template,
then apply `text::replace_case` when `preserve_case` is set (FH-D4). Whole-word is `QueryKind::Word` (FH-D5),
threaded through `build_regex` which wraps the body in `\b…\b`.

**Render/interaction.** `FindView` gains: `replace_query: String`, `whole_word: bool`, `preserve_case: bool`,
`scope: Option<Range<usize>>`, and a bounded `history: VecDeque<String>` (FH-D11). New public methods
`set_replace`, `toggle_whole_word`, `toggle_preserve_case`, `replace_active`, `replace_all`, `history_prev`,
`history_next`, `seed_from_selection`. `replace_active`/`replace_all` emit a **new** `FindEvent::ApplyEdits(Vec<(Range<usize>, String)>)`;
`Pane` (`crates/workbench/src/pane/view.rs`) subscribes it, builds a single `Transaction`, calls the active
`Document`'s `Buffer::apply`, then re-seeds the find bar's `buffer_text` from the returned snapshot and re-runs
`search` (the `ChangeSet` guarantees the reveal offset is remapped). `seed_from_selection` is invoked by
`Pane::open_find` when the primary selection is non-empty.

**Files:** modify `crates/workbench/src/find.rs` (state + view + `ApplyEdits`), `crates/workbench/src/pane/view.rs`
(subscribe `ApplyEdits` → `Buffer::apply` → re-seed), `crates/workbench/src/search/mod.rs`/`build_regex`
(`\b` wrapping for `Word`), `crates/text/src/replace_case.rs` (new pure preserve-case), `crates/workbench/src/commands_setup.rs`
(`pane.replace` / `pane.replaceAll` / `pane.toggleReplace`).

### 3.3 Bracket-pair colorization (rainbow brackets)

**Pure model (`crates/text/src/bracket.rs`, extend §3.1).** A depth-annotated pair tree:

```rust
/// One matched bracket pair with its nesting depth (0 = outermost).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairSpan { pub open: Range<usize>, pub close: Range<usize>, pub depth: u32 }

/// All balanced bracket pairs in `snap`, depth-annotated. Unmatched brackets are omitted.
/// Single left-to-right scan with a stack: O(bytes). Intended to run off the UI thread.
pub fn pair_tree(snap: &Snapshot, pairs: &[BracketPair]) -> Vec<PairSpan>;
```

**Render (through the decorations model).** A provider `bracket_color_decorations(pairs: &[PairSpan],
palette_len: usize)` emits, for each `PairSpan`, two decorations (open + close char ranges) tagged
`DecorationClass::BracketPairDepth((depth % palette_len) as u8)`. These are inserted into the enabler's
`DecorationSet`; the enabler's class-driven paint loop colors each bracket **glyph** (a foreground-color
override run, not a background quad) via `Theme::bracket_colors`. This area supplies the provider + the
theme palette field; the interval tree + glyph-color decoration rendering are the enabler's.

**Files:** extend `crates/text/src/bracket.rs` (`PairSpan`, `pair_tree`); create `crates/editor/src/decoration_providers.rs`
(the `bracket_color_decorations` provider); modify `crates/config/src/theme.rs` (add `bracket_colors: Vec<Rgba>`
with a default cycle). Dependency: `DecorationClass::BracketPairDepth` must exist in the core-model-view model.

### 3.4 Word / occurrence highlighting under cursor

**Pure model (`crates/text/src/occurrence.rs`, new).** Given the caret, find the enclosing word, then every
literal whole-word occurrence:

```rust
/// The byte range of the word under `caret` per the word classifier, or `None` if the caret is
/// not on a word char. Uses the classifier owned by the word-line-editing enabler spec.
pub fn word_at(snap: &Snapshot, caret: usize) -> Option<Range<usize>>;

/// Every whole-word literal occurrence of the word text of `word` across `snap`, in ascending
/// order (includes `word` itself). Empty when the word is < 2 chars (avoids single-char noise).
pub fn occurrences(snap: &Snapshot, word: Range<usize>) -> Vec<Range<usize>>;
```

`word_at` calls the **word boundary classifier** from
`docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md` (do not reimplement).

**Render (through the decorations model).** `EditorView` recomputes occurrences on selection change (debounced /
off-thread, reusing the existing async recompute pattern), and inserts them into the `DecorationSet` tagged
`DecorationClass::OccurrenceRead` (background fill, a subtler tint than selection). The optional LSP path
(`textDocument/documentHighlight`) upgrades `OccurrenceRead`/`OccurrenceWrite` behind the language-features
enabler; the provider signature is identical so the render side is unchanged.

**Files:** create `crates/text/src/occurrence.rs`; modify `crates/editor/src/decoration_providers.rs`
(`occurrence_decorations`), `crates/editor/src/view.rs` (recompute-on-selection-change → insert into `DecorationSet`).
Dependencies: word classifier (word-line-editing) + `DecorationClass::OccurrenceRead` (core-model-view).

### 3.5 Clickable links (ctrl/cmd-click to open)

**Pure model (`crates/text/src/link.rs`, new).** A per-row scanner (O(visible) at the call site):

```rust
/// A detected link on one row: its byte range within the buffer and the target string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link { pub range: Range<usize>, pub target: String }

/// Scan one row's text for URLs (`https?://…`), `file:` URIs, and bare relative paths.
/// `line_start` is the buffer byte offset of the row so returned ranges are buffer-absolute.
pub fn links_in_row(row_text: &str, line_start: usize) -> Vec<Link>;
```

**Render/interaction (through the decorations model + element hit-test).** For each visible row the view
runs `links_in_row` and inserts `DecorationClass::Link` (underline) decorations. Cmd/ctrl-click is handled in
`EditorElement`: the existing mouse pipeline already hit-tests a window position to a document byte
(`EditorHit`); a new `EditorMouse::Down { modifiers }` carries the cmd/ctrl flag, and when the byte falls
inside a link range the element invokes an `on_open_link: Option<Rc<dyn Fn(&str, …)>>` handler
(the workbench wires it to open the file / shell-open the URL). Hover-underline (link visible only while the
modifier is held) is deferred.

**Files:** create `crates/text/src/link.rs`; modify `crates/editor/src/element.rs` (`modifiers` on `EditorMouse::Down`,
link hit-test + `on_open_link`), `crates/editor/src/view.rs` (per-visible-row link decorations + open handler),
`crates/workbench/src/pane/view.rs` (wire `on_open_link`). Dependency: `DecorationClass::Link` (core-model-view).

### 3.6 Unicode / ambiguous / invisible char highlighting

**Pure model (`crates/text/src/unicode_hazard.rs`, new).**

```rust
/// Why a character is flagged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HazardKind { Invisible, Bidi, Ambiguous }

/// A flagged char: its byte range and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hazard { pub range: Range<usize>, pub kind: HazardKind }

/// Flag zero-width/invisible (Cf, ZWSP, BOM), bidi controls (RLO/LRO/…), and confusable/
/// ambiguous chars (curated table) in one row's text. `line_start` makes ranges buffer-absolute.
pub fn hazards_in_row(row_text: &str, line_start: usize) -> Vec<Hazard>;
```

**Render (through the decorations model).** Per visible row the view runs `hazards_in_row` and inserts
`DecorationClass::UnicodeHazard` decorations (rendered as an outline box + optional replacement glyph by the
enabler's paint loop). Because it is per-visible-row, cost is O(visible).

**Files:** create `crates/text/src/unicode_hazard.rs`; modify `crates/editor/src/decoration_providers.rs`
(`hazard_decorations`), `crates/editor/src/view.rs` (per-visible-row insert). Dependency:
`DecorationClass::UnicodeHazard` + outline decoration style (core-model-view).

---

## 4. Definition of Done

**Feature 1 — Bracket match + jump/select:**
- [ ] `text::bracket::match_at` returns both bracket ranges for a caret on/after a bracket; `None` otherwise; balances nesting; proptested (never panics, partner is the same pair kind).
- [ ] The two matched brackets paint with `BRACKET_MATCH_COLOR` through `ranges_spans_for_row`; a `VisualTestContext::draw` test asserts two quads.
- [ ] `editor.jumpToBracket` moves the caret to the partner; `editor.selectToBracket` selects to it; both registered + dispatchable.

**Feature 2 — Find & replace:**
- [ ] Replace-one and replace-all mutate the buffer through `Buffer::apply` (single Transaction for all); remaining matches remap via `ChangeSet` (no stale ranges).
- [ ] Whole-word toggle uses `QueryKind::Word` + `\b` wrapping; capture-group `$1` templating works; preserve-case copies the match's case shape; all proptested.
- [ ] Seed-from-selection prefills the query from a non-empty selection; find-in-selection scope clips matches; Up/Down cycles the bounded history.

**Feature 3 — Bracket-pair colorization:**
- [ ] `pair_tree` returns depth-annotated balanced pairs (single O(bytes) stack scan); unmatched brackets omitted; proptested (depths ≥ 0, opens precede closes).
- [ ] `bracket_color_decorations` emits `BracketPairDepth(depth % N)` decorations that the decorations model colors per `Theme::bracket_colors`.

**Feature 4 — Occurrence highlight:**
- [ ] `occurrences` finds all whole-word literal matches of the word under the caret (≥ 2 chars); proptested (self is always included, all matches equal the word text).
- [ ] Occurrences insert `OccurrenceRead` decorations recomputed off-thread on selection change.

**Feature 5 — Clickable links:**
- [ ] `links_in_row` detects `https?://`, `file:` and bare relative paths with buffer-absolute ranges; proptested (ranges in bounds, targets non-empty).
- [ ] Cmd/ctrl-click inside a link range invokes `on_open_link` with the target; a plain click does not; element test asserts the handler fires only with the modifier.

**Feature 6 — Unicode hazards:**
- [ ] `hazards_in_row` flags invisible, bidi, and ambiguous chars with correct `HazardKind`; proptested (only non-ASCII-safe chars flagged, ranges valid).
- [ ] Hazards insert `UnicodeHazard` outline decorations over visible rows only.

**Cross-cutting:** `cargo xtask check` green; `text` new modules keep ≥ 90 % coverage; no `unwrap`/`expect` outside `#[cfg(test)]`.

## 5. Non-goals / explicitly deferred

- Syntax-aware bracket skipping (brackets inside strings/comments) — v1 matcher is char-scan only (FH-D1).
- LSP `documentHighlight` read/write occurrence distinction — behind the language-features enabler (FH-D8).
- Link hover-underline (link styled only while the modifier is held) and rich hover cards — plain always-on underline in v1 (FH-D9).
- On-disk find/replace history persistence — in-memory only this phase (FH-D11).
- Multi-file find-and-replace (⌘⇧H) — this area is buffer-local; the project-wide search panel is separate.
- Building/owning the decorations interval tree, the `DecorationSet`, or the generalized paint loop — owned by the core-model-view enabler.
- Word boundary classifier itself — owned by the word-line-editing enabler.

## 6. Testing strategy

- **Headless proptests (`text`):** `bracket::match_at`/`pair_tree` (nesting balance, partner-kind, no panic on random input + arbitrary caret), `occurrence::occurrences` (self-inclusion, all matches equal word text), `link::links_in_row` (ranges in bounds), `unicode_hazard::hazards_in_row` (only flagged classes), `replace_case` (idempotent on already-cased). These build without gpui and satisfy the ≥ 90 % pure-crate coverage gate.
- **Find/replace unit tests (`find.rs`):** replace-one/all offset math via `ChangeSet::map_pos` round-trips; capture-group expansion; whole-word `\b`; scope clipping; history cycling. Existing `FindView` `TestAppContext` tests extended for `ApplyEdits`.
- **Element tests (`VisualTestContext::draw`):** bracket-match paints two quads at the expected rows; cmd-click-in-link fires `on_open_link` but a plain click does not (assert via a captured `Rc<Cell<Option<String>>>`).
- **Probe/gate:** all decoration providers run only over the visible-row window; reuse the `lini_editor::lines_shaped` virtualization probe to assert O(visible) — a decoration recompute over a 10k-line buffer touches only visible rows.

## 7. Risks & mitigations

- **R1 — decorations model not landed yet.** Features 3–6 render through the enabler. *Mitigation:* the pure providers (`text::{bracket::pair_tree, occurrence, link, unicode_hazard}`) are fully testable headlessly and land first; the render wiring is a thin final task gated on the enabler. Task ordering surfaces the dependency explicitly.
- **R2 — replace-all offset drift.** Applying N edits can invalidate later ranges. *Mitigation:* emit edits **right-to-left** into a single Transaction (FH-D3) so earlier offsets stay valid, and reconcile via the returned `ChangeSet`; proptest the round-trip.
- **R3 — bracket/occurrence recompute on the UI thread.** *Mitigation:* recompute off-thread via the existing async recompute pattern; scans are O(bytes) once and cache until the next selection/version change.
- **R4 — unicode false positives** flagging legitimate multilingual text. *Mitigation:* curated ambiguous table (not "all non-ASCII"); `HazardKind` lets the theme tune/disable per class; per-class opt-out config deferred but the enum makes it cheap.
- **R5 — link scanner regex cost.** *Mitigation:* compile the link/URL regex once (`OnceLock`), scan visible rows only.

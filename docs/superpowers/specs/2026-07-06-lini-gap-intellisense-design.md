# Lini Gap — IntelliSense: Completions, Signatures, Snippets (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 4

**Goal:** Give lini VS Code-grade IntelliSense — a fuzzy-filtered completion widget with docs and commit characters, parameter/signature hints, a real TextMate/LSP snippet engine with tabstops, and inline ghost-text AI completions — built on lini's existing pure-core seams (`ChangeSet::map_pos`, `Buffer::apply`, the per-visible-row quad paint path, `search::FuzzyMatcher`).

---

## 1. Summary

IntelliSense is the interactive layer that turns lini from a text editor into a code editor: as the user types, a ranked completion list appears at the caret; committing an item can expand a snippet whose tabstops the user tabs through; hovering a call shows parameter hints; and an inline provider streams dimmed ghost-text suggestions the user accepts with Tab.

**How it fits lini's layering.** Every load-bearing decision keeps computation pure and headless where the constitution demands it:

- The **snippet engine** (this area OWNS it) is a *pure* module in `text` (L1): a parser producing a `Snippet` AST, a `render` step producing plain text plus tabstop byte ranges, and a `SnippetSession` that tracks those ranges across edits by reusing the exact `ChangeSet::map_pos` mechanism `text::Selection::map` already uses. It is proptested to ≥90% coverage like the rest of `text`.
- The **completion model** — fuzzy filter, rank, and memory — is a *pure* module in `search` (L2) that reuses `search::FuzzyMatcher` (nucleo) rather than a bespoke scorer. No GPUI, proptestable.
- The **suggest widget** and **signature-help widget** are `workbench` (L5) views rendered through the **content-widget framework owned by widgets-ui** (they are anchored at the caret, not modal like the existing `FuzzyOverlay`).
- The **inline ghost-text** provider seam and rendering live in `editor` (L4): a provider trait plus a new dimmed `shape_line` run painted by `EditorElement` in the same `paint` pass that already draws selection/find quads.
- All LSP-sourced data (completion lists, signature help) arrives through the **LSP client owned by language-features**; this area defines the *source-adapter* traits and the widgets, never the transport.

**What it unlocks.** Accept-as-snippet (LSP completions with `insertTextFormat = Snippet`), tab-through argument placeholders, `(`/`,`-triggered parameter hints, and a Copilot-style inline-completion surface — the four features below.

**What it depends on (enabler specs — do NOT redefine these here):**

- Content widgets + in-editor message bar + editor context menu → `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`. The suggest and signature widgets mount as **content widgets** anchored to a document position.
- LSP client subsystem → `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`. Provides the raw completion/signature payloads this area filters and renders.
- Word/subword boundary classifier in `text` → `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`. Used to compute the completion query prefix and the replace range at the caret.
- Decorations model (edit-tracked interval tree) → `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. The *future* home for tabstop-placeholder highlights and ghost-text markers; until it lands, this area reuses the existing per-visible-row quad path (the `find_highlights` decoration path in `editor/src/element.rs`) and states the migration.

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| INT-D1 | Where the snippet engine lives | **Pure module `crates/text/src/snippet.rs` (L1)**, parser + `SnippetSession` remapping tabstops via `ChangeSet::map_pos`. Recommended: keeps snippet logic proptestable and off the UI thread. |
| INT-D2 | Completion filtering/scoring | **Reuse `search::FuzzyMatcher` (nucleo)** in a new pure `crates/search/src/completion.rs`, not a hand-rolled scorer. Recommended. |
| INT-D3 | How suggest/signature surfaces render | **Content widgets from widgets-ui**, anchored at the caret document position — NOT the modal `FuzzyOverlay` (⌘P/⌘K). Recommended: they must float over code, follow the caret, and never steal focus. |
| INT-D4 | Completion memory | **MRU recency bias**: a small label-keyed most-recently-accepted set blended into the fuzzy score as a tie-break bump. Recommended (matches VS Code's "recently used" nudge without a persistent store in v1). |
| INT-D5 | Accept semantics | An item with `is_snippet` routes its `insert_text` through the snippet engine (starting a `SnippetSession`); a plain item inserts literally, replacing the query range. Recommended. |
| INT-D6 | Ghost-text rendering | **Painted inline in `EditorElement`** as a new dimmed `shape_line` run at the caret, behind a `ghost_text: Option<GhostText>` field — mirrors the existing `find_highlights` plumbing. Recommended: no view-model/word-wrap dependency. |
| INT-D7 | Commit characters | Typing a completion item's commit char **accepts the selected item, then re-applies the typed char** (VS Code semantics). Recommended. |
| INT-D8 | LSP coupling | Completion/signature payloads arrive via a **source-adapter trait** (`CompletionSource`, `SignatureSource`) implemented over the language-features LSP client; this area never speaks JSON-RPC. Recommended. |
| INT-D9 | Triggering | Completion: auto on identifier characters + explicit `ctrl-space`; signature: auto on `(` and `,` + `ctrl-shift-space`; inline: debounced idle after edit + explicit `alt-\`. Recommended. |

## 3. Architecture

### 3.1 Completion pipeline + suggest widget

**Pure model (`crates/search/src/completion.rs`, L2, proptested).** A `CompletionModel` holds the raw items, the current fuzzy-ranked order, the selected index, and the MRU memory. Filtering reuses `FuzzyMatcher::match_candidates` over each item's `filter_text` (falling back to `label`).

```rust
// crates/search/src/completion.rs  (NEW, pure)
#[derive(Clone, Debug)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub is_snippet: bool,                 // route insert_text through the snippet engine (INT-D5)
    pub detail: Option<String>,           // right-aligned type/signature
    pub documentation: Option<String>,    // markdown body for the docs side-panel
    pub kind: CompletionKind,
    pub filter_text: Option<String>,      // matched instead of label when present
    pub sort_text: Option<String>,        // LSP server sort hint (tie-break before memory)
    pub commit_characters: Vec<char>,     // INT-D7
    /// Buffer byte range the accept should REPLACE (the identifier under the caret).
    pub replace: std::ops::Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind { Function, Method, Field, Variable, Class, Keyword, Snippet, Module, Constant, Text }

pub struct CompletionModel {
    items: Vec<CompletionItem>,
    order: Vec<Scored>,          // reuse search::Scored — candidate_id = index into items
    selected: usize,
    memory: MruMemory,           // INT-D4
}

impl CompletionModel {
    pub fn new(items: Vec<CompletionItem>) -> Self;
    /// Re-rank against `prefix`. Empty prefix → all items in (sort_text, memory) order.
    pub fn refilter(&mut self, prefix: &str, fm: &mut FuzzyMatcher);
    pub fn selected(&self) -> Option<&CompletionItem>;
    pub fn select_next(&mut self);
    pub fn select_prev(&mut self);
    pub fn record_accept(&mut self, label: &str); // bumps MRU
    pub fn ranked(&self) -> impl Iterator<Item = (&CompletionItem, &[u32])>; // item + match_indices for bolding
}
```

Ranking order: descending fuzzy score, then `sort_text` ascending, then MRU-recency, then `label` ascending (deterministic, mirroring the `fuzzy.rs` id tie-break).

**Source adapter (INT-D8).** The list is produced by a `CompletionSource` implemented in workbench over the language-features LSP client; the pure model never imports it.

```rust
// crates/workbench/src/completion/source.rs
pub trait CompletionSource {
    fn request(&self, snap: &Snapshot, offset: usize, cx: &mut App) -> Task<Vec<CompletionItem>>;
}
```

**Widget (`crates/workbench/src/completion/suggest.rs`, L5).** `SuggestView` owns a `CompletionModel` and renders through a widgets-ui **content widget** anchored at `model.selected().replace.start`. Layout: a virtualized list (reuse the `overlay::element` O(visible) shaping approach) with per-row `icon(kind) + label(bold matched chars) + detail`, and a docs side-panel (`documentation` rendered as text) to the right when the selected item has docs. Trigger/step/accept wire to editor actions:

- `editor.triggerSuggest` (`ctrl-space`) → open with current prefix.
- `up`/`down`/`ctrl-n`/`ctrl-p` → `select_prev`/`select_next` while open (`when: suggestOpen`).
- `enter`/`tab` → accept selected (see 3.4 for snippet routing).
- typing an identifier char while open → recompute prefix + `refilter`.
- typing a `commit_char` (INT-D7) → accept, then re-dispatch the char.
- `escape` → close.

Accept builds one `Transaction::edit(len, item.replace, insert, Origin::Command)` through the pane's active `EditorView::edit_with` seam; `record_accept` updates MRU. The whole widget reads `Document::snapshot()` off the model — no direct rope access.

**Files.** Create `crates/search/src/completion.rs`; export from `crates/search/src/lib.rs`. Create `crates/workbench/src/completion/{mod.rs,suggest.rs,source.rs}`; mount in `Pane` next to `FindView`. Modify `crates/commands/src/*` keymap TOML for the new `editor.triggerSuggest` and `when: suggestOpen` bindings. Add `suggestOpen` context key in `crates/workbench` context keys.

### 3.2 Signature / parameter hints

**Model.** A tiny pure struct (kept in `crates/workbench/src/completion/signature.rs` since it is thin and UI-adjacent):

```rust
pub struct SignatureState {
    pub signatures: Vec<SignatureInfo>,
    pub active_signature: usize,
    pub active_parameter: usize,
}
pub struct SignatureInfo {
    pub label: String,                          // full signature text
    pub parameters: Vec<std::ops::Range<usize>>,// byte ranges within `label` per parameter
    pub documentation: Option<String>,
}
```

**Source (INT-D8).** `SignatureSource::request(snap, offset)` over the LSP client (`textDocument/signatureHelp`).

**Widget.** `SignatureView` renders through a widgets-ui **content widget** anchored *above* the caret, showing the active signature's `label` with the `active_parameter` range emphasized (bold/underline run via `build_text_runs`-style styling) plus an `n/m` overload counter. Triggered on `(` and `,` (INT-D9) and re-requested as the caret moves within the call; dismissed on `)` / escape / caret leaving the argument list.

**Files.** Create `crates/workbench/src/completion/signature.rs`. Reuse the widgets-ui content-widget anchor + the `TextRun` styling already in `editor::element::build_text_runs` (exposed or duplicated minimally). Keymap: `editor.triggerParameterHints` (`ctrl-shift-space`).

### 3.3 Snippet engine (parser, session, tabstops, placeholders, choice, variables)

**This area OWNS this. Pure, in `text` (L1), proptested.**

Parser AST + render:

```rust
// crates/text/src/snippet.rs  (NEW, pure)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnippetElement {
    Text(String),
    Tabstop { index: usize },                                  // $1
    Placeholder { index: usize, body: Vec<SnippetElement> },   // ${1:foo}
    Choice { index: usize, options: Vec<String> },             // ${1|a,b|}
    Variable { name: String, default: Vec<SnippetElement> },   // $TM_FILENAME / ${NAME:def}
}

pub struct Snippet { elements: Vec<SnippetElement> }

impl Snippet {
    /// Parse LSP/TextMate snippet syntax. `\$`, `\}`, `\\` escapes honored; malformed
    /// `${` degrades to literal text (never errors on user snippets).
    pub fn parse(input: &str) -> Snippet;
    /// Flatten to plain text + tabstop spans, resolving `$VAR` via `resolver`.
    pub fn render(&self, resolver: &dyn VariableResolver) -> RenderedSnippet;
}

pub trait VariableResolver { fn resolve(&self, name: &str) -> Option<String>; }

pub struct RenderedSnippet {
    pub text: String,
    /// Tabstop groups in VISIT order: 1,2,…,then $0 last. Each group may have
    /// several ranges (mirrored tabstops, e.g. `$1 ... $1`).
    pub tabstops: Vec<TabstopSpan>,
}
pub struct TabstopSpan { pub index: usize, pub ranges: Vec<std::ops::Range<usize>> }
```

Session (tabstop navigation + live remap — reuses the `ChangeSet::map_pos` seam):

```rust
pub struct SnippetSession {
    stops: Vec<TabstopSpan>, // document-byte ranges, remapped through edits
    active: usize,
}
impl SnippetSession {
    /// Begin after the rendered text was inserted at `offset`; shifts all ranges by `offset`.
    /// Returns None when there are no tabstops (nothing to navigate).
    pub fn start(rendered: &RenderedSnippet, offset: usize) -> Option<SnippetSession>;
    /// Remap every tabstop range through an applied change (user typed inside a placeholder).
    pub fn remap(&mut self, change: &ChangeSet);
    /// The active tabstop's ranges — the caller sets these as the editor Selection.
    pub fn current(&self) -> &[std::ops::Range<usize>];
    pub fn advance(&mut self) -> bool; // → next stop; false when it steps past $0 (session ends)
    pub fn retreat(&mut self) -> bool;
    pub fn is_final(&self) -> bool;    // active stop is $0
}
```

`remap` walks each range endpoint through `change.map_pos(pos, Bias)` with the same bias policy `Selection::map` uses (low end `Left`, high end `Right`), so typing inside `${1:name}` grows that placeholder and shifts later tabstops — no bespoke position math. `Snippet::render` numbers `$0` as the last visit stop (default document-end caret if the snippet omits `$0`).

**Files.** Create `crates/text/src/snippet.rs`; export `Snippet`, `SnippetSession`, `RenderedSnippet`, `VariableResolver` from `crates/text/src/lib.rs`.

### 3.4 Snippet controller in the editor (wiring 3.3 into edits + rendering)

`editor` (L4) hosts the live session so Tab/Shift-Tab navigate placeholders and placeholder ranges are highlighted.

```rust
// crates/editor/src/snippet_state.rs (NEW)
pub struct SnippetState { session: SnippetSession }
```

`EditorView` gains `snippet: Option<SnippetState>`. Flow:
1. **Insert.** `EditorView::insert_snippet(text, cx)` parses, renders (with a `ShellVariableResolver` supplying `TM_FILENAME`/`TM_SELECTED_TEXT`/etc. from the document path + selection), inserts the rendered text through `edit_with` (single chokepoint), starts a `SnippetSession`, and sets the selection to the first tabstop's ranges (multi-range `Selection` — the data model already supports N ranges).
2. **Track.** Every subsequent `edit_with` that lands while `snippet.is_some()` calls `session.remap(&change)` (the applied `ChangeSet` returned by `Document::apply`). A caret leaving all tabstop ranges ends the session.
3. **Navigate.** New actions `editor.snippetNext` (`tab`) / `editor.snippetPrev` (`shift-tab`), gated `when: inSnippet`, call `advance`/`retreat` and `set_selection` to the new tabstop; stepping past `$0` clears `snippet`.
4. **Render.** The active/other tabstop ranges are fed to `EditorElement` as decorations via the existing per-visible-row quad path (a new `snippet_highlights: Vec<Range<usize>>` field parallel to `find_highlights`, painted with a distinct translucent color). *(Migrates to the decorations-model interval tree once the core-model-view enabler lands.)*

**Files.** Create `crates/editor/src/snippet_state.rs`; modify `crates/editor/src/view.rs` (session field, `insert_snippet`, remap hook in `edit_with`, snippetNext/Prev handlers, `inSnippet` key context), `crates/editor/src/element.rs` (`snippet_highlights` field + a paint loop cloned from the `find_spans` block), `crates/editor/src/input.rs` (the two actions + bindings).

### 3.5 Inline (ghost-text) AI completions

**Provider seam (`crates/editor/src/inline_completion.rs`, L4).**

```rust
pub struct InlineCompletion {
    pub text: String,                 // full suggested continuation
    pub range: std::ops::Range<usize>,// buffer range it replaces (usually caret..caret)
}
pub trait InlineCompletionProvider: 'static {
    /// Return a suggestion for the caret at `offset` in `snap`, or None. May be called
    /// off-thread by the view's debounce task (the provider itself decides sync/async).
    fn request(&self, snap: &Snapshot, offset: usize) -> Option<InlineCompletion>;
}
```

`EditorView` gains `inline: Option<Box<dyn InlineCompletionProvider>>` and `ghost: Option<InlineCompletion>`. After an idle debounce following an edit/caret move (and on `alt-\`), the view asks the provider (off-thread, epoch-guarded like `spawn_reparse`) and stores the result in `ghost`, then `cx.notify()`.

**Rendering (element).** `EditorElement` gains `ghost_text: Option<GhostText>` (`{ row, col, text }` computed from the ghost `range.start`). In `paint`, after the glyph lines, if the ghost row is visible the element shapes ONE dimmed `TextRun` (a low-alpha foreground) for `ghost.text` and paints it at `(x_for_index(col), row_top)` — the same `shape_line` + `line.paint` primitives already used for the real lines. Multi-line ghost text paints subsequent lines at `row_top(row+k)`. This reuses the O(visible) shaping budget (the ghost line counts toward `bytes_shaped`).

**Accept.** `editor.acceptInlineCompletion` (`tab`, `when: hasGhostText && !inSnippet && !suggestOpen`) inserts `ghost.text` over `ghost.range` via `edit_with` and clears `ghost`. Optional word-accept (`ctrl-right` when ghost visible) inserts only the first word (uses the word-boundary classifier from the word-line-editing enabler). Any other edit/caret move clears `ghost`.

**Files.** Create `crates/editor/src/inline_completion.rs`; modify `crates/editor/src/view.rs` (provider + ghost fields, debounce task, accept handler, `hasGhostText` context) and `crates/editor/src/element.rs` (`ghost_text` field + paint block). A `mock` provider (`StaticInlineProvider`) lives behind `#[cfg(test)]` for element tests; the real AI provider is a workbench/extension concern out of scope here.

## 4. Definition of Done

**Feature 1 — Completion + suggest widget**
- [ ] `search::CompletionModel::refilter` ranks by fuzzy score → `sort_text` → MRU → label, deterministically (proptest).
- [ ] Empty prefix lists all items; `record_accept` moves an item ahead of an equal-scored peer.
- [ ] `SuggestView` opens on `ctrl-space`, filters as you type, navigates with up/down, shows detail + a docs side-panel for the selected item.
- [ ] Accept inserts over `item.replace` through `edit_with`; a commit char accepts then re-types the char (INT-D7).
- [ ] List shaping is O(visible) (probe gate mirrors `overlay_realized`).

**Feature 2 — Signature hints**
- [ ] `SignatureView` shows on `(`/`,`, emphasizes `active_parameter`, shows `n/m` for overloads, dismisses on `)`/escape.
- [ ] `active_parameter` advances as commas are typed (unit test on the argument-index computation).

**Feature 3 — Snippet engine**
- [ ] `Snippet::parse` handles `$1`, `${1:default}`, `${1|a,b|}`, `$VAR`, `${VAR:def}`, escapes, and nested placeholders; malformed input degrades to literal text (proptest: parse never panics).
- [ ] `render` produces correct text + tabstop spans; mirrored `$1…$1` yields one group with two ranges; `$0` is the final stop.
- [ ] `SnippetSession::remap` keeps tabstop ranges correct across arbitrary edits (proptest vs. re-render oracle where feasible).
- [ ] Tab/Shift-Tab navigate placeholders in the editor; first tabstop is pre-selected; stepping past `$0` ends the session; placeholder ranges are highlighted.

**Feature 4 — Inline ghost text**
- [ ] `InlineCompletionProvider` seam requests off-thread and stores a `ghost`; a superseding edit discards a stale result (epoch guard).
- [ ] `EditorElement` paints dimmed ghost text at the caret over visible rows without panicking (VisualTestContext draw test), including a multi-line suggestion.
- [ ] `tab` accepts the ghost via `edit_with`; any other edit/caret move clears it; ghost paint counts toward `bytes_shaped` (O(visible) preserved).

**Cross-cutting**
- [ ] `cargo xtask check` green; `text`/`search` pure modules ≥90% coverage; no `unwrap`/`expect` outside `#[cfg(test)]`.

## 5. Non-goals / explicitly deferred

- The LSP transport/JSON-RPC client itself (owned by language-features) — this area consumes it through `CompletionSource`/`SignatureSource`.
- The content-widget framework, anchoring, and message bar (owned by widgets-ui) — consumed, not built.
- The decorations interval-tree model (owned by core-model-view) — tabstop/ghost highlights use the interim quad path and migrate later.
- A real AI/model backend for inline completions — only the provider seam + rendering are in scope; a concrete provider is future work.
- Persistent, cross-session completion memory (v1 MRU is in-process only).
- Word-wrap-aware placement of multi-line ghost text / widgets (needs the view-model enabler); v1 assumes no soft wrap.
- Snippet variable transforms (`${1/regex/fmt/}`) and TM regex features — parse-tolerated but not evaluated in v1.

## 6. Testing strategy

- **Pure proptests (headless).** `snippet.rs`: parse-never-panics over arbitrary strings; render tabstop spans are in-range and increasing; `SnippetSession::remap` invariants (ranges stay sorted, non-negative, within doc length) under random `ChangeSet`s built like `selection.rs`'s tests. `completion.rs`: ranking determinism, empty-prefix = all, MRU tie-break, match-index bolding indices in range.
- **`signature.rs`** unit tests for the active-parameter index from a caret offset + comma count.
- **VisualTestContext::draw element tests** (`editor`): ghost text paints over a small doc and a 100×-larger doc with identical viewport → `bytes_shaped` bounded and independent of N (extend the existing `bytes_shaped_for_doc` harness); over-viewport ghost row is suppressed like the caret; snippet placeholder quads gather per visible row (mirror `selection_spans_gathered_for_each_visible_row`).
- **Workbench gpui tests** (`suggest.rs`, `signature.rs`): open on trigger, filter reduces the scored count, navigation + accept mutate the active document (mirror the `palette.rs` gpui-test style with an `InMemoryFs`-backed `Workbench`), commit-char re-type path.
- **Probe/gate tests.** Suggest-list `overlay_realized`-style O(visible) gate; ghost-text `bytes_shaped` gate. Snippet controller: an edit inside a placeholder keeps the session's `current()` ranges aligned with the buffer (gpui test dispatching keystrokes).

## 7. Risks & mitigations

- **Stale async results** (completion/signature/inline race edits). Mitigation: reuse the `QueryEpoch`/generation-guard pattern already proven in `overlay/mod.rs` and `view.rs::spawn_reparse` — install only if current.
- **Tabstop drift** under complex edits. Mitigation: the session reuses the *same* `map_pos`/`Bias` machinery selection mapping is proptested on; add a session-vs-selection cross-check proptest.
- **Enabler coupling ordering.** Widgets-ui and language-features may land after the pure cores. Mitigation: build and merge Workstreams A/B (pure `text`/`search`) and the editor ghost-text/snippet wiring first (no enabler dependency); gate Workstreams D/E behind the widgets-ui + LSP-client APIs and keep their models pure/testable so they compile against a stub source until the real client lands.
- **Ghost text vs. multi-cursor / word-wrap.** Mitigation: v1 renders ghost only at the primary caret with no wrap; documented non-goal, revisited with the view-model enabler.
- **Commit-char ambiguity** (e.g. `.` in a float literal). Mitigation: only treat a char as a commit char when the suggest widget is open AND the char is in the selected item's `commit_characters`; otherwise it types normally and re-filters.

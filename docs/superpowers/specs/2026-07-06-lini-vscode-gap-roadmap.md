# Lini — VS Code Editor Gap Roadmap

Status: draft
Date: 2026-07-06

Goal: bring lini from a single-cursor, 1:1-projected core editor to a mature IDE editor at rough
parity with `src/vs/editor`. This roadmap is the index and ledger for the **61 gap features**
surfaced by a real audit of the VS Code editor source, decomposed into 10 per-area design specs and
matching execution plans. It sequences those areas into 5 build phases so that shared enablers land
before the features that depend on them, and it guarantees every one of the 61 features is tracked
exactly once.

## The 4 enablers

Four foundational subsystems gate roughly **40 of the 61 features**. Everything downstream — markers,
gutters, squiggles, minimap, folding, widgets, peek, IntelliSense — reads from one or more of them,
so they must land first inside their phase.

1. **Decorations model** — an edit-tracked interval-tree range store with a paint-time viewport
   query. The primitive every marker / gutter / squiggle / overview / minimap / colorization reads
   from. Owned by [`2026-07-06-lini-gap-core-model-view-design.md`](2026-07-06-lini-gap-core-model-view-design.md)
   (workstream A).
2. **View-model + word-wrap + variable line heights** — a coordinate spine between the Document and
   the render element (model↔view line mapping, soft-wrap, per-line prefix-sum heights). Replaces the
   rigid 1:1 projection and is the prerequisite for inline widgets, zones, and folding. Owned by
   [`2026-07-06-lini-gap-core-model-view-design.md`](2026-07-06-lini-gap-core-model-view-design.md)
   (workstreams B/H).
3. **Widget framework** — view zones (reserved inline vertical space) plus content / overlay / zone
   widgets, the base for peek, hovers, message bars, sticky scroll, code lens, and IntelliSense UI.
   Owned by [`2026-07-06-lini-gap-widgets-ui-design.md`](2026-07-06-lini-gap-widgets-ui-design.md).
4. **LSP client** — the language-server integration seam (process mgmt, JSON-RPC, capabilities, doc
   sync, request routing). Feeds hover, diagnostics, rename, format, code actions, inlay hints,
   semantic tokens, go-to-def, completions, and signatures. Owned by
   [`2026-07-06-lini-gap-language-features-design.md`](2026-07-06-lini-gap-language-features-design.md)
   (workstream A, `lini-lsp`).

## Build phases

Phases are ordered so that each enabler precedes its dependents.

### Phase 1 — Editing parity
Rationale: make the core editor feel like a real text editor (clipboard, brackets, IME, word/line
ops, multi-cursor) before adding chrome — no new enablers required.
- [Editing](2026-07-06-lini-gap-editing-design.md) — [plan](../plans/2026-07-06-lini-gap-editing.md) (clipboard, bracket auto-pair, IME, drag-drop)
- [Word & line editing](2026-07-06-lini-gap-word-line-editing-design.md) — [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) (word motion, indentation, line ops, comments)
- [Cursor & multi-selection](2026-07-06-lini-gap-cursor-selection-design.md) — [plan](../plans/2026-07-06-lini-gap-cursor-selection.md) (multi-cursor core, add-cursor, column select, smart-select)

### Phase 2 — Decorations + chrome
Rationale: stand up the **decorations model** and **view-model** enablers, then everything that
paints ranges/gutters — find-replace, bracket match, gutter, current-line, guides, rulers, overview,
minimap.
- [Core model & view](2026-07-06-lini-gap-core-model-view-design.md) — [plan](../plans/2026-07-06-lini-gap-core-model-view.md) (decorations model, gutter, current-line, indent guides, whitespace, rulers, scroll shadow, overview ruler, minimap, soft-wrap view-model, variable line heights)
- [Find/replace & highlight](2026-07-06-lini-gap-find-highlight-design.md) — [plan](../plans/2026-07-06-lini-gap-find-highlight.md) (bracket match + jump, find-and-replace, bracket-pair colorization, occurrence highlight, links, invisible-char highlight)

### Phase 3 — View-model widgets + folding/outline/sticky/minimap
Rationale: on top of variable line heights and the view-model, build the **widget framework** enabler
(view zones + content/overlay/zone widgets), then the structure navigation that depends on it.
- [Widgets & UI framework](2026-07-06-lini-gap-widgets-ui-design.md) — [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) (glyph margin, view zones, content/overlay widgets, ZoneWidget, message bar, context menu, quick access)
- [Navigation & structure](2026-07-06-lini-gap-navigation-structure-design.md) — [plan](../plans/2026-07-06-lini-gap-navigation-structure.md) (code folding, outline, sticky scroll, go-to-def/refs/impl + peek, code lens)

### Phase 4 — LSP + IntelliSense
Rationale: land the **LSP client** enabler and layer the language intelligence and completion UX on
the now-complete decorations + widget substrate.
- [Language intelligence](2026-07-06-lini-gap-language-features-design.md) — [plan](../plans/2026-07-06-lini-gap-language-features.md) (`lini-lsp` client, hover, diagnostics, rename, format, code actions, inlay hints, semantic tokens)
- [IntelliSense](2026-07-06-lini-gap-intellisense-design.md) — [plan](../plans/2026-07-06-lini-gap-intellisense.md) (completion pipeline + suggest widget, signature hints, snippet engine, inline ghost-text)

### Phase 5 — Snippets/AI/diff/polish
Rationale: finish the long-tail — diff editor and small accessibility/UX polish — on top of the full
stack.
- [Diff editor & misc polish](2026-07-06-lini-gap-diff-misc-design.md) — [plan](../plans/2026-07-06-lini-gap-diff-misc.md) (diff editor, editor font zoom, tab-focus mode)
- Snippet engine and inline AI completions land in Phase 4 with [IntelliSense](2026-07-06-lini-gap-intellisense-design.md); occurrence highlight ships in Phase 2 with [Find/replace & highlight](2026-07-06-lini-gap-find-highlight-design.md); smart-select and links are covered by Phase 1 [cursor-selection](2026-07-06-lini-gap-cursor-selection-design.md) and Phase 2 [find-highlight](2026-07-06-lini-gap-find-highlight-design.md) respectively.

## Feature ledger (all 61)

Every gap feature appears exactly once. Effort: S / M / L / XL. Value: high / med / low.

| # | Feature | Area | Phase | Effort | Value | Spec § | Plan |
|---|---------|------|-------|--------|-------|--------|------|
| 1 | Clipboard: cut / copy / paste / select-all | editing | 1 | S | high | [spec](2026-07-06-lini-gap-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-editing.md) |
| 2 | Bracket auto-close / auto-pair / wrap-selection / auto-surround | editing | 1 | M | high | [spec](2026-07-06-lini-gap-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-editing.md) |
| 3 | IME / composition input (marked text) | editing | 1 | L | high | [spec](2026-07-06-lini-gap-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-editing.md) |
| 4 | Drag-and-drop text within the editor | editing | 1 | M | low | [spec](2026-07-06-lini-gap-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-editing.md) |
| 5 | Real word motion + word/subword delete (word boundaries) | word-line-editing | 1 | M | high | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 6 | Indentation: Tab handling, soft-tabs/tab-width, indent/outdent (shift-tab) | word-line-editing | 1 | M | high | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 7 | Auto-indent on newline (whitespace continuation, indent rules) | word-line-editing | 1 | M | high | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 8 | Line operations: move up/down, duplicate, delete, copy, join | word-line-editing | 1 | M | high | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 9 | Sort lines, reverse lines, remove duplicate lines, trim trailing whitespace, insert final newline | word-line-editing | 1 | S | med | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 10 | Case transforms (upper/lower/title/snake/camel), transpose, smart-home, insert-line-above/below | word-line-editing | 1 | S | med | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 11 | Toggle line comment / block comment | word-line-editing | 1 | M | high | [spec](2026-07-06-lini-gap-word-line-editing-design.md) | [plan](../plans/2026-07-06-lini-gap-word-line-editing.md) |
| 12 | Usable multi-cursor core (drive every edit/motion over ALL Selection ranges) | cursor-selection | 1 | L | high | [spec](2026-07-06-lini-gap-cursor-selection-design.md) | [plan](../plans/2026-07-06-lini-gap-cursor-selection.md) |
| 13 | Add cursor above/below, alt-click add cursor, Cmd-D add-next-occurrence, select-all-occurrences | cursor-selection | 1 | M | high | [spec](2026-07-06-lini-gap-cursor-selection-design.md) | [plan](../plans/2026-07-06-lini-gap-cursor-selection.md) |
| 14 | Column / box (rectangular) selection | cursor-selection | 1 | M | med | [spec](2026-07-06-lini-gap-cursor-selection-design.md) | [plan](../plans/2026-07-06-lini-gap-cursor-selection.md) |
| 15 | Goal-column memory across vertical moves | cursor-selection | 1 | S | med | [spec](2026-07-06-lini-gap-cursor-selection-design.md) | [plan](../plans/2026-07-06-lini-gap-cursor-selection.md) |
| 16 | Smart-select expand/shrink selection | cursor-selection | 1 | M | med | [spec](2026-07-06-lini-gap-cursor-selection-design.md) | [plan](../plans/2026-07-06-lini-gap-cursor-selection.md) |
| 17 | Bracket matching highlight + jump-to / select-to bracket | find-highlight | 2 | M | high | [spec](2026-07-06-lini-gap-find-highlight-design.md) | [plan](../plans/2026-07-06-lini-gap-find-highlight.md) |
| 18 | Find-and-replace: replace one/all, whole-word, capture groups, preserve-case, seed-from-selection, history, find-in-selection scope | find-highlight | 2 | M | high | [spec](2026-07-06-lini-gap-find-highlight-design.md) | [plan](../plans/2026-07-06-lini-gap-find-highlight.md) |
| 19 | Bracket-pair colorization (rainbow brackets) | find-highlight | 2 | L | low | [spec](2026-07-06-lini-gap-find-highlight-design.md) | [plan](../plans/2026-07-06-lini-gap-find-highlight.md) |
| 20 | Word / occurrence highlighting under cursor | find-highlight | 2 | M | med | [spec](2026-07-06-lini-gap-find-highlight-design.md) | [plan](../plans/2026-07-06-lini-gap-find-highlight.md) |
| 21 | Clickable links (ctrl/cmd-click to open) | find-highlight | 2 | M | low | [spec](2026-07-06-lini-gap-find-highlight-design.md) | [plan](../plans/2026-07-06-lini-gap-find-highlight.md) |
| 22 | Unicode / ambiguous / invisible char highlighting | find-highlight | 2 | L | low | [spec](2026-07-06-lini-gap-find-highlight-design.md) | [plan](../plans/2026-07-06-lini-gap-find-highlight.md) |
| 23 | Decorations model (edit-tracked interval-tree range store + paint-time viewport query) | core-model-view | 2 | XL | high | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 24 | Line-number gutter (off/on/relative/interval modes) | core-model-view | 2 | M | high | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 25 | Current-line highlight | core-model-view | 2 | S | high | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 26 | Indent guides in the editor | core-model-view | 2 | M | med | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 27 | Whitespace rendering (middots/arrows per mode) | core-model-view | 2 | M | med | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 28 | Rulers / column guides (80/120) | core-model-view | 2 | S | low | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 29 | Scroll shadow decoration | core-model-view | 2 | S | low | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 30 | Overview ruler (whole-doc marker strip beside scrollbar) | core-model-view | 2 | L | med | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 31 | Minimap | core-model-view | 2 | XL | med | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 32 | Soft word-wrap + view-model coordinate converter (model↔view line mapping) | core-model-view | 2 | XL | high | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 33 | Variable line heights (per-line prefix-sum layout) | core-model-view | 2 | L | high | [spec](2026-07-06-lini-gap-core-model-view-design.md) | [plan](../plans/2026-07-06-lini-gap-core-model-view.md) |
| 34 | Glyph margin / gutter lanes (per-line icons) | widgets-ui | 3 | M | med | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 35 | View zones (reserved inline vertical space) | widgets-ui | 3 | L | high | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 36 | Content widgets (float anchored to a text position) | widgets-ui | 3 | L | high | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 37 | Overlay widgets (viewport-fixed layer) | widgets-ui | 3 | M | high | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 38 | ZoneWidget framework (framed resizable inline panel — peek base) | widgets-ui | 3 | L | high | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 39 | In-editor message bar (transient inline notice) | widgets-ui | 3 | S | med | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 40 | Editor context menu (right-click, data-driven menu model) | widgets-ui | 3 | L | med | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 41 | Quick Access prefix providers (go-to-line, go-to-symbol) with live preview | widgets-ui | 3 | M | med | [spec](2026-07-06-lini-gap-widgets-ui-design.md) | [plan](../plans/2026-07-06-lini-gap-widgets-ui.md) |
| 42 | Code folding (model, gutter chevrons, hidden-range engine, fold/unfold/fold-all/by-level/region) | navigation-structure | 3 | XL | high | [spec](2026-07-06-lini-gap-navigation-structure-design.md) | [plan](../plans/2026-07-06-lini-gap-navigation-structure.md) |
| 43 | Document symbols / outline model | navigation-structure | 3 | L | med | [spec](2026-07-06-lini-gap-navigation-structure-design.md) | [plan](../plans/2026-07-06-lini-gap-navigation-structure.md) |
| 44 | Sticky scroll headers | navigation-structure | 3 | XL | med | [spec](2026-07-06-lini-gap-navigation-structure-design.md) | [plan](../plans/2026-07-06-lini-gap-navigation-structure.md) |
| 45 | Go-to definition / references / implementation / type-def (+ ctrl-click, peek) | navigation-structure | 3 | L | high | [spec](2026-07-06-lini-gap-navigation-structure-design.md) | [plan](../plans/2026-07-06-lini-gap-navigation-structure.md) |
| 46 | Code lens | navigation-structure | 3 | L | low | [spec](2026-07-06-lini-gap-navigation-structure-design.md) | [plan](../plans/2026-07-06-lini-gap-navigation-structure.md) |
| 47 | LSP client (language-server integration seam) | language-features | 4 | XL | high | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 48 | Hover tooltip (markdown docs/types) | language-features | 4 | L | high | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 49 | Diagnostics: squiggles + go-to-next/prev problem | language-features | 4 | L | high | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 50 | Rename symbol (F2 inline input + workspace edit) | language-features | 4 | M | high | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 51 | Format document / selection / on-type | language-features | 4 | M | high | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 52 | Code actions / quick fix (lightbulb) | language-features | 4 | L | high | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 53 | Inlay hints (param names / inferred types) | language-features | 4 | L | med | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 54 | Semantic tokens (provider-based highlighting over TextMate/tree-sitter) | language-features | 4 | L | med | [spec](2026-07-06-lini-gap-language-features-design.md) | [plan](../plans/2026-07-06-lini-gap-language-features.md) |
| 55 | Completion pipeline + suggest widget (fuzzy filter/score/memory, docs side-panel, accept, commit chars) | intellisense | 4 | XL | high | [spec](2026-07-06-lini-gap-intellisense-design.md) | [plan](../plans/2026-07-06-lini-gap-intellisense.md) |
| 56 | Signature / parameter hints | intellisense | 4 | L | med | [spec](2026-07-06-lini-gap-intellisense-design.md) | [plan](../plans/2026-07-06-lini-gap-intellisense.md) |
| 57 | Snippet engine (parser, session, tabstop navigation, placeholders, choice, variable resolvers) | intellisense | 4 | L | med | [spec](2026-07-06-lini-gap-intellisense-design.md) | [plan](../plans/2026-07-06-lini-gap-intellisense.md) |
| 58 | Inline (ghost-text) AI completions | intellisense | 4 | XL | med | [spec](2026-07-06-lini-gap-intellisense-design.md) | [plan](../plans/2026-07-06-lini-gap-intellisense.md) |
| 59 | Diff editor (side-by-side + inline, moved-code detection, revert-block, hidden unchanged regions) | diff-misc | 5 | XL | high | [spec](2026-07-06-lini-gap-diff-misc-design.md) | [plan](../plans/2026-07-06-lini-gap-diff-misc.md) |
| 60 | Editor font zoom in/out/reset | diff-misc | 5 | S | low | [spec](2026-07-06-lini-gap-diff-misc-design.md) | [plan](../plans/2026-07-06-lini-gap-diff-misc.md) |
| 61 | Tab-focus (tab-trapping) accessibility mode | diff-misc | 5 | S | low | [spec](2026-07-06-lini-gap-diff-misc-design.md) | [plan](../plans/2026-07-06-lini-gap-diff-misc.md) |

## How to execute

Each plan is executed via `superpowers:subagent-driven-development`; gate every task with
`cargo xtask check`; land phases in order (enablers before dependents).

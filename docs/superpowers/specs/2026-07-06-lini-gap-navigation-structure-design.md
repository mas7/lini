# Lini Gap — Navigation & Structure (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 3

**Goal:** Give lini the "move through and understand a file" layer VS Code editors have — code folding, a document outline, sticky-scroll headers, go-to-definition/references/implementation/type-definition with ctrl-click and peek, and code lens — built pure-first on lini's headless seams and wired to the existing `EditorElement` render path.

---

## 1. Summary

This area covers **structural navigation**: collapsing regions (folding), a symbol outline, sticky headers that pin the enclosing context, jumping to definitions/references (with inline peek), and code-lens annotations. It sits directly on top of lini's existing seams:

- The pure symbol harvester already exists: `lini_syntax::symbols(&Snapshot, LanguageId) -> Vec<Symbol>` in `crates/syntax/src/symbols.rs` (`Symbol { name, kind: SymbolKind, byte_range, line }`). It returns definitions in document order with nested definitions (impl methods, class methods) appearing as flat entries whose `byte_range` is *contained* by their parent's range. The **outline** feature builds a tree from that containment; the **folding** and **sticky-scroll** features reuse the same symbol source for structural ranges.
- All decoration rendering already funnels through the per-visible-row quad path in `crates/editor/src/element.rs` (`paint`: selection quads → find quads → glyph lines → caret). Fold gutter marks, sticky headers, peek and code-lens reuse this O(visible) discipline.
- All editing funnels through `Buffer::apply(Transaction) -> ChangeSet` (`crates/text/src/buffer.rs:219`); fold ranges are remapped across edits with `ChangeSet::map_pos(pos, bias)` (`crates/text/src/change.rs:228`), exactly as `Selection::map` does.

**Layering.** The pure, proptestable model for each feature lives in `text`/`syntax` (L1/L2, no `gpui`): the fold interval model, the outline-tree derivation, the sticky-frame computation, and the local go-to-symbol resolver are all pure functions/types. GPUI is touched only inside `EditorElement`, the new `OutlineView` panel, and the peek/lens zone widgets in `workbench`.

**What this unlocks:** readable large files (fold + sticky), fast whole-file orientation (outline + ⌘⇧O go-to-symbol), and cross-reference navigation (go-to-def/refs/impl/type-def + peek). **What it depends on (enabler specs — do NOT redefine these here):**

- **Folding** needs edit-tracked decorations, the **gutter / content-left split**, and **view-line hiding in the view-model** — all owned by `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. This spec owns only the *fold interval model* and the *fold commands*; it consumes the view-model's line-hiding seam and the gutter's decoration slot.
- **Sticky scroll** and **peek** need overlay/zone widgets and the in-editor container widgets, owned by `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`. This spec owns the sticky-frame *computation* and the peek *content*; it renders them into the widget host that spec provides.
- **Go-to-definition / references / implementation / type-definition** and **code lens** need the LSP client subsystem, owned by `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`. This spec owns the navigation *commands*, the result *routing* (jump vs peek), and a syntax-based *local fallback* resolver; it consumes the LSP client's request methods.

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| NAV-D1 | Where the fold interval model lives | Pure `crates/text/src/fold.rs` (L1, proptested). Folding is line-range math with edit remapping — it belongs beside `Selection`/`ChangeSet`, not in `gpui`. **Recommended default.** |
| NAV-D2 | How a folded region hides rows | The fold model produces *hidden buffer-row ranges*; the **view-model** (core-model-view enabler) maps buffer rows → view rows and skips hidden ones. This spec does NOT implement view-line hiding — it emits the hidden set the view-model consumes. |
| NAV-D3 | Fold-range source | Two providers behind one `FoldProvider` seam: (a) **syntax/indentation** folds derived from `lini_syntax::symbols` byte-ranges + a pure indentation scanner (works today, no LSP); (b) LSP `FoldingRangeProvider` (later, via language-features). Default provider = syntax; LSP folds merge in when available. |
| NAV-D4 | Fold gutter affordance | Chevron marks rendered in the gutter slot owned by the gutter enabler. This spec emits `FoldMark` per visible row (pure); the gutter renders it. Click toggles the fold at that row. |
| NAV-D5 | Outline nesting | Derive a tree from `Symbol::byte_range` **containment** (a symbol whose range strictly contains another's start is its parent). Pure function `outline_tree(&[Symbol]) -> Vec<OutlineNode>`. No dependency on LSP `DocumentSymbol` hierarchy, though the same `OutlineNode` shape accepts an LSP-provided tree when present. **Recommended default: tree-sitter source now, LSP source when connected.** |
| NAV-D6 | Outline surface | A left-panel `OutlineView` (implements the existing `Panel` trait) **and** a `FuzzyOverlay<SymbolTarget>` quick-open bound to ⌘⇧O (reusing the palette/quick-open machinery). Both read the same outline tree. |
| NAV-D7 | Sticky-scroll source | The pure `sticky_frames(outline, fold, scroll_top_row)` returns the chain of enclosing outline nodes whose header row is scrolled above the viewport top. Rendered as pinned rows in an overlay band above the text (widget host from widgets-ui). Reuses shaped-line rendering — headers are ordinary shaped lines drawn at fixed y. |
| NAV-D8 | Go-to navigation routing | One `NavKind` enum (Definition/References/Implementation/TypeDefinition) → one command each + ctrl-click on Definition. A single result with one location → jump; multiple, or an explicit "peek" command → open a peek zone. **Recommended default:** single-loc jumps, multi-loc peeks. |
| NAV-D9 | Go-to fallback without LSP | A pure `local_definition(&[Symbol], name) -> Option<Symbol>` same-file resolver so ctrl-click / go-to-symbol works before the LSP client lands, and as a degrade path when the server is down. |
| NAV-D10 | Peek widget | A zone widget (widgets-ui enabler) hosting a compact read-only result list + a small embedded editor preview of the target range. This spec owns the peek *model* (`PeekModel`: results + selected index + preview range); the zone host owns the layout. |
| NAV-D11 | Code lens | LSP `CodeLensProvider` results become **view zones** placed above their anchor line (zone host from widgets-ui). This spec owns the `CodeLens` model + anchor remapping across edits; rendering + command invocation route through the existing `CommandRegistry`. |
| NAV-D12 | Edit tracking for all anchored data | Fold ranges, lens anchors, and peek preview ranges remap through `ChangeSet::map_pos` on every `Buffer::apply`, mirroring `Selection::map`. No feature stores raw offsets that outlive an edit un-remapped. |

## 3. Architecture

### 3.1 Code folding

**Pure model (`crates/text/src/fold.rs`, L1, proptested).** A fold region is a buffer-line range `[start_row, end_row]` where `start_row` stays visible (its header) and `start_row+1..=end_row` hide when collapsed.

```rust
/// A foldable region: header row stays; body rows hide when `collapsed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldRegion {
    pub start_row: usize, // header (stays visible)
    pub end_row: usize,   // last body row (inclusive)
    pub collapsed: bool,
    pub kind: FoldKind,   // Syntax | Indentation | Region | Lsp
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldKind { Syntax, Indentation, Region, Lsp }

/// The set of fold regions for a document, kept sorted by `start_row`, non-crossing
/// (regions nest or are disjoint — a proptest invariant).
#[derive(Debug, Clone, Default)]
pub struct FoldMap { regions: Vec<FoldRegion> }

impl FoldMap {
    /// Buffer rows hidden by the currently-collapsed regions (union of body ranges of
    /// collapsed, non-nested-inside-a-collapsed-parent regions). O(regions).
    pub fn hidden_rows(&self) -> Vec<std::ops::Range<usize>> { /* … */ }
    /// Toggle the innermost region whose header is `row`; returns whether anything changed.
    pub fn toggle_at(&mut self, row: usize) -> bool { /* … */ }
    pub fn collapse_all(&mut self) { /* … */ }
    pub fn expand_all(&mut self) { /* … */ }
    /// Collapse every region at nesting depth == level (fold-by-level N).
    pub fn collapse_to_level(&mut self, level: usize) { /* … */ }
    /// Remap every region's rows across an edit (mirrors `Selection::map`).
    pub fn map(&mut self, change: &lini_text::ChangeSet, snap_before: &Snapshot, snap_after: &Snapshot);
}
```

**Fold-range providers (`crates/syntax/src/folds.rs`, L2).** `syntax_folds(&Snapshot, LanguageId) -> Vec<FoldRegion>` derives regions from (a) `symbols()` byte-ranges spanning >1 line (function/class/impl bodies) and (b) an indentation scanner for languages/blocks tags don't cover. `region_folds` recognizes `// #region … // #endregion` markers (D3 `Region`). A later `lsp_folds` adapter (language-features) maps `FoldingRange` → `FoldRegion { kind: Lsp }`.

**Render / interaction.** The **view-model** (core-model-view enabler) queries `FoldMap::hidden_rows()` and drops those buffer rows from the view-row sequence, so `EditorElement::prepaint` naturally shapes only visible view rows — the existing O(visible) loop is unchanged; it just iterates view rows. A collapsed header row gets a `…` ellipsis decoration (fold placeholder) via the decorations model (enabler). The **gutter** slot (enabler) shows a chevron per foldable header; this spec supplies the pure per-visible-row mark:

```rust
/// One entry per visible row that carries a fold affordance (pure — gutter renders it).
pub struct FoldMark { pub row: usize, pub state: FoldMarkState }
pub enum FoldMarkState { Collapsible, Collapsed }
pub fn fold_marks(folds: &FoldMap, visible: std::ops::Range<usize>) -> Vec<FoldMark>;
```

Commands (registered in `crates/workbench/src/commands_setup.rs`, dispatched to the active `EditorView`): `editor.fold`, `editor.unfold`, `editor.foldAll`, `editor.unfoldAll`, `editor.foldRecursively`, `editor.foldLevel1..7`, `editor.toggleFold`. Each mutates the `FoldMap` on the `EditorView` and requests a re-layout. Gutter-click routes to `editor.toggleFold` at the clicked row (mouse hit-test reuses the `EditorHit` row math already in `element.rs`).

**Files.** Create `crates/text/src/fold.rs`, `crates/syntax/src/folds.rs`. Modify `crates/text/src/lib.rs` (export `FoldMap`/`FoldRegion`/`FoldKind`/`FoldMark`), `crates/syntax/src/lib.rs` (export providers), `crates/editor/src/view.rs` (hold `FoldMap`, expose toggle/fold-all/level + `fold_marks`), `crates/editor/src/document.rs` (remap `FoldMap` inside `apply`), `crates/workbench/src/commands_setup.rs` (register + dispatch the fold commands), `crates/workbench/keymaps` (bind ⌘K ⌘L etc.).

### 3.2 Document symbols / outline

**Pure model (`crates/syntax/src/outline.rs`, L2).** Reuse `symbols()` verbatim; add a containment-based tree builder — no new tree-sitter work.

```rust
/// A node in the document outline. Children are symbols whose `byte_range` is contained
/// by this node's `byte_range`. `depth` is 0 for top-level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineNode {
    pub symbol: Symbol,            // reuse syntax::Symbol (name/kind/byte_range/line)
    pub children: Vec<OutlineNode>,
}

/// Build a nested outline from the FLAT, document-ordered `symbols()` output by byte-range
/// containment. Stable, deterministic. O(n) with a stack (input is document-ordered).
pub fn outline_tree(symbols: &[Symbol]) -> Vec<OutlineNode>;

/// Flatten with per-row indent depth for a linear list view / sticky computation.
pub fn outline_flat(tree: &[OutlineNode]) -> Vec<(usize /*depth*/, &OutlineNode)>;
```

When the LSP client is connected, `DocumentSymbol` results (already hierarchical) map straight into `OutlineNode` (`kind` mapped through a small table), replacing the tree-sitter tree; the same `OutlineNode` type flows downstream, so outline/sticky/quick-open are source-agnostic.

**Render / interaction.**
- `crates/workbench/src/outline/view.rs` — `OutlineView` implements the existing `Panel` trait (`crates/workbench/src/panel.rs`) like `ExplorerView`, renders the flattened tree with kind icons + indent, tracks the active editor's snapshot, and on row activation dispatches a jump to `symbol.byte_range.start` in the active `EditorView` (reuses `scroll_into_view` from `projection.rs`). It follows the caret (highlights the enclosing node).
- **Go-to-symbol overlay** — `FuzzyOverlay<SymbolTarget>` (reuse `crates/workbench/src/overlay/`), bound to ⌘⇧O, items = `outline_flat` names; `Activate` jumps. `@`-prefix in ⌘P also routes here (VS Code parity), via the existing quick-open corpus switch.

**Files.** Create `crates/syntax/src/outline.rs`, `crates/workbench/src/outline/{mod.rs,view.rs,element.rs}`. Modify `crates/syntax/src/lib.rs`, `crates/workbench/src/lib.rs` (mount `outline`), `crates/workbench/src/workbench.rs` (register `OutlineView` panel + ⌘⇧O overlay), `crates/workbench/src/commands_setup.rs` (`workbench.gotoSymbol`, `outline.focus`).

### 3.3 Sticky scroll headers

**Pure model (`crates/editor/src/sticky.rs`, headless — plain math over the outline, no `gpui`).**

```rust
/// A pinned header line to draw at the top of the viewport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickyFrame { pub row: usize, pub depth: usize }

/// The chain of enclosing outline nodes whose header row is at/above `top_row` and whose
/// body still covers `top_row` — outermost first, capped at `max_lines`. Fold-aware: a
/// collapsed ancestor contributes its header but its hidden descendants are skipped.
pub fn sticky_frames(
    outline: &[OutlineNode],
    folds: &FoldMap,
    top_row: usize,
    max_lines: usize,
) -> Vec<StickyFrame>;
```

**Render / interaction.** The frames render as an **overlay band** pinned to the top of the editor content area (widget host from widgets-ui). Each frame is an ordinary `window.text_system().shape_line(...)` of that buffer row — reusing the exact shaping the main loop uses, drawn at a fixed `y = depth * line_height` with a subtle background quad (the per-visible-row quad path, one quad per sticky line). Clicking a sticky frame jumps to its `row`. The band's height shrinks the effective text viewport top by `frames.len() * line_height` (fed into `Viewport.height`/`scroll_top` accounting in `element.rs::prepaint`). Because sticky lines are just extra shaped lines, the O(visible) probe budget grows by at most `max_lines`.

**Files.** Create `crates/editor/src/sticky.rs`. Modify `crates/editor/src/element.rs` (`prepaint`: compute frames from the view's outline+folds, shape them; `paint`: draw the band before the main glyph loop, offset text by band height), `crates/editor/src/view.rs` (hold cached outline + `sticky_enabled`), `crates/workbench/src/commands_setup.rs` (`editor.toggleStickyScroll`).

### 3.4 Go-to definition / references / implementation / type-definition (+ ctrl-click, peek)

**Pure model.**
- `crates/editor/src/nav.rs` (headless): the navigation kinds + the local fallback resolver.

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKind { Definition, References, Implementation, TypeDefinition }

/// A resolved navigation target (buffer offset within some document).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavTarget { pub path: Option<std::path::PathBuf>, pub byte_range: std::ops::Range<usize> }

/// Same-file fallback: the definition symbol whose name matches the identifier under
/// `offset`, using the already-harvested symbols. Works with NO LSP (D9).
pub fn local_definition(snap: &Snapshot, symbols: &[Symbol], offset: usize) -> Option<NavTarget>;
```

- `crates/workbench/src/peek/model.rs` (headless): the peek list state.

```rust
pub struct PeekModel {
    pub kind: NavKind,
    pub results: Vec<NavTarget>,
    pub selected: usize,
    pub preview: Option<std::ops::Range<usize>>, // range shown in the embedded preview
}
impl PeekModel {
    pub fn select_next(&mut self); pub fn select_prev(&mut self);
    pub fn selected_target(&self) -> Option<&NavTarget>;
    /// Remap every result/preview range across an edit to the peeked doc (D12).
    pub fn map(&mut self, change: &lini_text::ChangeSet);
}
```

**Interaction / render.** Commands `editor.goToDefinition`, `editor.goToReferences`, `editor.goToImplementation`, `editor.goToTypeDefinition`, plus `editor.peekDefinition`/`editor.peekReferences` (registered in `commands_setup.rs`). The `EditorView` asks the LSP client (language-features enabler) for `NavKind`; on `Definition` with no server it falls back to `local_definition`. Routing (D8): a single target with a resolvable location → `open + scroll_into_view` (reusing `BufferStore` + `projection::scroll_into_view`); multiple targets or an explicit peek command → open the **peek zone widget** (widgets-ui host) bound to a `PeekModel`. **Ctrl/⌘-click** on an identifier fires `editor.goToDefinition` at the hit offset — the mouse hit-test reuses `EditorHit` (byte-offset-under-point already computed in `element.rs::paint`); a Cmd-held `MouseMove` adds a hover underline decoration (decorations enabler) over the identifier.

**Files.** Create `crates/editor/src/nav.rs`, `crates/workbench/src/peek/{mod.rs,model.rs,view.rs}`. Modify `crates/editor/src/view.rs` (nav command entry points + fallback), `crates/editor/src/element.rs` (Cmd-click hit → `on_mouse` nav callback; hover-underline span), `crates/workbench/src/commands_setup.rs` (register the 6 commands), `crates/workbench/src/workbench.rs` (host the peek zone). LSP request signatures are consumed from the language-features crate (not defined here).

### 3.5 Code lens

**Pure model (`crates/editor/src/lens.rs`, headless).**

```rust
/// A resolved code lens: a clickable annotation anchored above `anchor_row`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLens {
    pub anchor: usize,        // buffer byte offset of the lens's line start
    pub title: String,        // rendered text (e.g. "2 references")
    pub command: Option<lini_commands::CommandId>, // invoked on click
}
/// Lenses for a document, remapped across edits (anchors move with `ChangeSet::map_pos`).
#[derive(Debug, Clone, Default)]
pub struct LensSet { lenses: Vec<CodeLens> }
impl LensSet {
    pub fn for_rows(&self, snap: &Snapshot, visible: std::ops::Range<usize>) -> Vec<&CodeLens>;
    pub fn map(&mut self, change: &lini_text::ChangeSet);
}
```

**Render / interaction.** Each visible lens becomes a **view zone** occupying one extra line-height band *above* its `anchor_row` (zone host from widgets-ui — zones add height to specific rows in the view-model's row-height map). The lens text is a shaped line in a dimmed style (reuse `shape_line`); click dispatches `command` through the `CommandRegistry`. Lens contents come from the LSP `CodeLensProvider` (language-features); with no server, `LensSet` is empty (zero cost — mirrors the closed-find-bar zero-cost path in `element.rs`).

**Files.** Create `crates/editor/src/lens.rs`. Modify `crates/editor/src/view.rs` (hold `LensSet`, populate from LSP), `crates/editor/src/document.rs` (remap `LensSet` in `apply`), `crates/editor/src/element.rs` (reserve zone bands + paint lens lines via the zone host), `crates/workbench/src/commands_setup.rs` (`editor.toggleCodeLens`).

## 4. Definition of Done

- **Code folding:** `FoldMap` is proptested (regions stay sorted/non-crossing; `hidden_rows` is the correct union; `map` survives arbitrary edits with no crossing/negative ranges). `syntax_folds` returns correct header/body ranges for Rust/TS/Python samples. All fold commands (`fold`/`unfold`/`foldAll`/`unfoldAll`/`foldRecursively`/`foldLevel1..7`/`toggleFold`) mutate the map and hide the right view rows (element draw test asserts hidden rows are not shaped). Gutter chevron appears on every foldable header and toggles on click. Fold state survives an edit that doesn't delete the region.
- **Outline:** `outline_tree` builds the correct nesting from flat `symbols()` (proptest: every child's range ⊂ parent's; document order preserved; total node count == symbol count). `OutlineView` panel lists the tree with kinds/indent, follows the caret, and jumps on activation. ⌘⇧O opens a fuzzy go-to-symbol overlay that jumps to the chosen symbol; `@` in ⌘P routes to it.
- **Sticky scroll:** `sticky_frames` returns the correct enclosing chain, is fold-aware, and respects `max_lines` (proptested). The band renders pinned headers, shrinks the text viewport, and click-jumps. Toggle command hides/shows the band.
- **Go-to nav:** the 4 kinds + 2 peek commands are registered and dispatch. `local_definition` resolves a same-file symbol with NO LSP (proptested). Single-location jump scrolls into view; multi-location opens the peek zone; `PeekModel` navigation + edit-remap are tested. Ctrl/⌘-click on an identifier triggers go-to-definition; a hover underline shows while Cmd is held.
- **Code lens:** `LensSet::for_rows` returns only visible lenses; `map` moves anchors across edits (proptested). A lens renders as a zone above its line and invokes its command on click. No server ⇒ empty set ⇒ zero render cost (probe test: no extra lines shaped when `LensSet` is empty).
- `cargo xtask check` is green (fmt + clippy `unwrap_used`/`expect_used` deny + tests + preflight); pure crates keep ≥90% coverage; every new item has a doc comment (`#![deny(missing_docs)]`).

## 5. Non-goals / explicitly deferred

- Building the decorations model, the view-line-hiding view-model, variable line heights, or the gutter/content-left split — **owned by** the core-model-view spec; this spec consumes them.
- Building the overlay/zone widget framework, the in-editor message bar, or the editor context menu — **owned by** the widgets-ui spec.
- Building the LSP client, its transport, or the request plumbing — **owned by** the language-features spec. This spec only consumes request methods and provides a syntax-based fallback.
- Cross-file folding UI, "fold selection", persisted fold state across sessions, and folding by regex — deferred post-parity.
- Outline drag-to-reorder, breadcrumbs bar (a sibling of sticky scroll; separate feature), and multi-root outline aggregation.
- Call hierarchy / type hierarchy trees, references *tree* view (peek list only here), and code-lens resolve-on-scroll batching optimizations.

## 6. Testing strategy

- **Headless proptests (pure L1/L2/headless):** `FoldMap` invariants + edit-remap (`crates/text/src/fold.rs`), `outline_tree` containment/order (`crates/syntax/src/outline.rs`), `sticky_frames` enclosing-chain + fold-awareness (`crates/editor/src/sticky.rs`), `local_definition` (`crates/editor/src/nav.rs`), `PeekModel`/`LensSet` navigation + remap. These import no `gpui` and run under the `text`/`syntax` pure-crate coverage gate (≥90%).
- **`VisualTestContext::draw` element tests (`crates/editor/src/element.rs` test module):** a collapsed `FoldMap` hides its body rows (assert those rows are NOT shaped via the `lini_editor::lines_shaped` probe); the fold gutter mark paints on the header row; sticky band shapes exactly `frames.len()` extra lines and offsets the text; a lens zone reserves one band and shapes the title; an empty `LensSet` shapes zero extra lines (probe-gated, per the existing virtualization budget assertion).
- **Workbench integration tests (`crates/workbench/src/integration*.rs` style):** ⌘⇧O overlay activation jumps the editor; `OutlineView` follows the caret; a fold command dispatched through the `CommandRegistry` collapses the region; Cmd-click routes to go-to-definition; peek opens on a multi-result nav.
- **Probe/gate tests:** extend the existing `lines_shaped`/`bytes_shaped` budget assertion to include sticky + zone lines so folding/sticky/lens can never break the O(visible) invariant.

## 7. Risks & mitigations

- **Enabler coupling / ordering.** Folding, sticky, peek, and lens each hard-depend on an enabler (view-line hiding, gutter, zone/overlay widgets, LSP). *Mitigation:* every pure model here is built and proptested independently of the enabler; the plan orders enabler-gated wiring tasks after the pure model and marks them dependent. The syntax fold provider + `local_definition` fallback keep folding and go-to-definition demonstrable before LSP lands.
- **View-row vs buffer-row confusion.** Folding introduces a buffer-row ≠ view-row split that touches caret math, `scroll_into_view`, and mouse hit-testing. *Mitigation:* keep a single translation seam in the view-model (owned by core-model-view); this spec only ever emits/consumes *buffer* rows and lets the view-model translate, and adds proptests that folded/unfolded round-trips preserve caret position.
- **O(visible) budget creep.** Sticky lines and lens zones add shaped lines per frame. *Mitigation:* cap sticky at `max_lines`; lenses shape only visible anchors (`for_rows`); extend the probe budget assertion to cover them so a regression fails CI.
- **Edit remapping bugs.** Un-remapped fold/lens/peek offsets after an edit would point at stale text. *Mitigation:* D12 funnels all anchored data through `ChangeSet::map_pos` inside `Document::apply`, with proptests that apply random edits and assert no range goes negative/crossing.
- **Symbol source gaps.** Grammars without a `tags.scm` (JSON/MD/HTML/CSS) return `[]` — no outline/sticky/syntax-folds. *Mitigation:* fall back to the indentation fold scanner (D3) for structure, and document the per-language seam exactly as `symbols.rs` already does (D4).

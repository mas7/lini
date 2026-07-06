# Lini Gap — Editor Widget & UI Framework (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 3

**Goal:** Give lini the in-editor widget substrate VS Code has — glyph-margin icons, view zones, content/overlay/zone widgets, an in-editor message bar, a data-driven context menu, and Quick Access prefix providers — so higher features (hover, suggest, peek, rename, diff, diagnostics) have a place to render.

---

## 1. Summary

lini today draws one thing: a single custom `EditorElement` (`crates/editor/src/element.rs`) that shapes only the visible rows (`prepaint`) and paints per-visible-row quads then glyph lines (`paint`). There is no gutter, no reserved vertical space between lines, no way to float a panel at a text position, no right-click menu, and Quick Access (`FuzzyOverlay`/`QuickOpen`) only lists files+symbols. Every feature above hover/suggest/peek/rename/diff needs one of those missing surfaces.

This area **owns the widget substrate**. It introduces a pure, framework-free widget-placement layer under `crates/editor/src/widgets/` (mirroring the existing pure `projection.rs` and `overlay/projection.rs` seams — no `gpui` import, headlessly proptestable), and wires it into `EditorElement`/`EditorView` (L4) and the workbench (L5) using the two GPUI layering primitives already vendored at our pinned rev: `gpui::anchored()` (`crates/gpui/src/elements/anchored.rs` — `.position(point)`, `.snap_to_window()`) and `gpui::deferred(child).with_priority(n)` (`.../deferred.rs` — draw-on-top ordering). All editing still funnels through `Buffer::apply(Transaction)`; all new decoration painting reuses the per-visible-row quad + `ShapedLine::paint` path; anchor points come from `projection` (`row_top`, `caret_cell`, `ShapedLine::x_for_index`).

**How it fits the layering.** Pure geometry/data (lane assignment, zone-height accumulation, anchor→placement resolution, overlay-rect math, menu enablement filtering, prefix routing) lives in L2/L4 pure modules with `#[deny(missing_docs)]` and proptests. GPUI is touched only inside `EditorElement`, `EditorView`, and new workbench views. The data-driven menu model is pure data in the already-pure `lini-commands` (L2), reusing `CommandId`/`WhenClause`/`ContextKeys`; only the popup renderer is a workbench view.

**What it unlocks:** hover cards & signature help (content widgets), inline diagnostics/breakpoints (glyph margin), inline blame / diff-hunk stats / inline-diff (view zones), peek-references & rename-in-place (ZoneWidget), find/replace-count & "file changed on disk" notices (message bar), right-click actions (context menu), go-to-line / go-to-symbol (prefix providers).

**What it depends on (enabler specs — do NOT redefine here):**
- **Decorations model** (edit-tracked interval tree in `text`/`core`) and the **gutter / content-left split** and **variable line heights + view-model** are all owned by `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. Glyph margin consumes decoration entries and paints in the gutter's leftmost lane; view zones and content widgets consume the view-model's variable-height `row_top`/`x_for_position` coordinate mapping. Task ordering in the plan places every render/wire task that touches those APIs *after* the enabler, and the pure models this area owns are written to compile standalone (they take the enabler's outputs as plain function arguments, so they proptest without the enabler present).

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| WUI-D1 | Where do pure widget models live? | New pure sub-modules under `crates/editor/src/widgets/` (L4), framework-free like `projection.rs`; **recommended default**. Avoids a new crate (charter-first cost) while staying proptestable. |
| WUI-D2 | How are interactive floating widgets drawn? | Content/overlay/zone/menu/message widgets are real GPUI views rendered as `gpui::anchored().position(px).snap_to_window()` children wrapped in `gpui::deferred(..).with_priority(..)` in `EditorView::render` — **not** inside the custom `EditorElement` (which cannot host interactive child views). The element only *resolves* pixel anchors and writes them into a shared `Rc<Cell<..>>` (the exact pattern `content_top` uses in `overlay/mod.rs`). |
| WUI-D3 | Glyph-margin data source | The **decorations model** (core-model-view). The glyph-margin model is a pure reducer: it takes a decoration query result clipped to visible rows and resolves the winning icon per `(row, lane)` by priority. No independent icon store. |
| WUI-D4 | View-zone anchoring | A zone is anchored to a **buffer byte offset** (`after_byte`), remapped through `ChangeSet::map_pos` on every edit (reusing the `text` L1 map, same as selections). Height is caller-supplied logical px. This is the only edit-tracked state this area adds; it lives in `EditorView`, remapped in `edit_with`. |
| WUI-D5 | Variable-height layout ownership | View zones **do not** re-implement row layout. They contribute per-row extra height to the view-model's `row_top`/`visible_rows` (core-model-view). This area supplies `ZoneMap::height_above(row)`; the view-model sums it. Recommended so there is one layout authority. |
| WUI-D6 | Context-menu model home | Pure `MenuModel` in `lini-commands` (`crates/commands/src/menu.rs`, L2) referencing `CommandId` + `WhenClause`; enablement filtered by `ContextKeys` exactly like `CommandRegistry::list_for_palette`. Renderer is a workbench view. **Recommended** — reuses the existing when/context engine, no new crate. |
| WUI-D7 | Context-menu dispatch | The menu emits `MenuEvent::Invoke(CommandId)`; the workbench routes it through the **same** dispatch table the command palette uses (`dispatch_palette_action`). One command path, two surfaces. |
| WUI-D8 | ZoneWidget composition | The framed peek panel = a **view zone** (reserved vertical space) + a bordered frame + a header row + a bottom drag handle. It is an editor-layer view (`widgets/zone_widget.rs`) that hosts arbitrary content via a child `AnyView`, so workbench features (peek list, rename input) inject content without the framework knowing about them. |
| WUI-D9 | Message bar placement | Built on the **content-widget** surface, pinned as an overlay-style bar at the top of the editor viewport by default (`OverlayCorner::TopRight` fallback), with optional anchor-to-position. A transient TTL + explicit close. Recommended default: top-of-viewport, dismissible. |
| WUI-D10 | Quick Access prefixing | Extend the existing `QuickOpen`/`FuzzyOverlay` rather than fork it: a pure `prefix::classify(query)` router picks `Files` (default), `GoToLine` (`:`), or `GoToSymbol` (`@`), swapping the candidate source; **live preview** navigates on selection-change and restores a saved origin selection+scroll on cancel. |
| WUI-D11 | O(visible) invariant | Every new painter (glyph icons, zone frames) is probe-gated like `lines_shaped`/`overlay_realized`: a new `icons_painted` thread-local counter must stay `<= visible_rows + margin` regardless of decoration/zone count. |

## 3. Architecture

### 3.1 Glyph margin / gutter lanes (per-line icons)

**Pure model** — `crates/editor/src/widgets/glyph_margin.rs` (framework-free). Consumes the decorations model (core-model-view) and reduces to one icon per `(row, lane)`:

```rust
/// A stable lane within the gutter's glyph margin (e.g. breakpoints, diagnostics).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LaneId(pub u16);

/// One icon to paint in a glyph-margin lane on a visible row.
#[derive(Clone, Debug)]
pub struct GlyphIcon {
    /// Document row (0-based).
    pub row: usize,
    /// Which lane it occupies.
    pub lane: LaneId,
    /// The glyph codepoint to shape (icon-font mapping is a later refinement).
    pub glyph: char,
    /// Themed color, resolved via `Theme::style` at paint time.
    pub style: lini_core::StyleId,
}

/// Reduce raw gutter decoration hits (already clipped to `visible` by the
/// decorations query) to the WINNING icon per `(row, lane)` — highest `priority`
/// wins ties; input order breaks equal priority. Pure, O(hits).
pub fn resolve_lane_icons(
    hits: &[(u16 /*priority*/, GlyphIcon)],
    visible: std::ops::Range<usize>,
) -> Vec<GlyphIcon> { /* dedup by (row,lane) keeping max priority */ }
```

**Render/interaction** — `element.rs`. Depends on the enabler's gutter/content-left split: content now starts at `content_left` px (was `0.0`). The glyph margin is the leftmost gutter lane band. In `prepaint` we call `resolve_lane_icons` over the visible window and shape each icon glyph once; in `paint`, inside the existing per-visible-row loop, we paint each icon at `x = lane_x(icon.lane)`, `y = row_top(row)` via `ShapedLine::paint` (reuse the glyph path). A new `icons_painted` probe (WUI-D11) counts shaped icons. A left-click in the glyph-margin band reports `EditorMouse::GutterClick { row, lane }` (new variant) so hosts can toggle a breakpoint.

**Files:** create `crates/editor/src/widgets/glyph_margin.rs`; modify `element.rs` (`prepaint` shape icons; `paint` icon loop; `EditorMouse` gutter variant + hit-test band), `widgets/mod.rs` (re-export).

### 3.2 View zones (reserved inline vertical space)

**Pure model** — `crates/editor/src/widgets/zone.rs`:

```rust
/// Stable identity for a reserved inline region.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ZoneId(pub u32);

/// A reserved vertical band drawn AFTER the line containing `after_byte`.
#[derive(Clone, Debug)]
pub struct ViewZone {
    /// Identity (host maps it to its content view).
    pub id: ZoneId,
    /// Buffer byte offset the zone is anchored to; remapped through `ChangeSet`.
    pub after_byte: usize,
    /// Reserved height in logical px.
    pub height_px: f32,
}

/// Edit-tracked set of zones. `remap` runs on every applied edit, like selections.
#[derive(Default)]
pub struct ZoneMap { zones: Vec<ViewZone> }

impl ZoneMap {
    /// Total reserved height of every zone anchored strictly ABOVE `row`
    /// (used by the view-model to offset `row_top`).
    pub fn height_above(&self, row: usize, snap: &lini_text::Snapshot) -> f32 { /* … */ }
    /// Remap every `after_byte` through an applied change (reuses `ChangeSet::map_pos`).
    pub fn remap(&mut self, cs: &lini_text::ChangeSet) { /* … */ }
    /// Zones whose anchor row is within `rows` (for the paint pass).
    pub fn in_rows(&self, rows: std::ops::Range<usize>, snap: &lini_text::Snapshot)
        -> impl Iterator<Item = &ViewZone> { /* … */ }
}
```

**Render/interaction** — the enabler's view-model owns row layout; this area *feeds* it `ZoneMap::height_above(row)` so `row_top`/`visible_rows` reserve the band. The zone's *content* is a host `AnyView` rendered as a `gpui::anchored()` child in `EditorView::render` at the reserved band's `(x=content_left, y=row_top(after_row+1) - height_px)`. `edit_with` calls `zones.remap(&change)` alongside the existing syntax `on_edit`. This is the substrate ZoneWidget (3.5) and inline-diff build on.

**Files:** create `crates/editor/src/widgets/zone.rs`; modify `view.rs` (`ZoneMap` field, `remap` in `edit_with`, render anchored zone children), `projection.rs` (zone-aware `row_top`/`visible_rows` shims that call into the enabler view-model).

### 3.3 Content widgets (float anchored to a text position)

**Pure model** — `crates/editor/src/widgets/content.rs`:

```rust
/// Placement preference relative to the anchor line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContentPreference { Above, Below, Exact }

/// A widget floating at a text anchor (hover card, signature help).
pub struct ContentWidget {
    /// Identity (host maps it to its view).
    pub id: u32,
    /// Buffer byte offset it anchors to (remapped like a selection).
    pub anchor: usize,
    /// Ordered preferences; first that fits the viewport wins.
    pub prefs: [ContentPreference; 2],
}

/// Resolved viewport-pixel placement for a content widget this frame.
pub struct ResolvedContent { pub id: u32, pub x: f32, pub y: f32, pub above: bool }

/// Map `anchor` → viewport pixel using the view-model coordinate mapping
/// (`row_top` with zone/variable heights, `x_for_position`) and the widget's
/// measured `size`, choosing the first preference that fits `viewport`.
pub fn resolve_content(
    w: &ContentWidget,
    caret_xy: (f32, f32),        // from projection: (x_for_index, row_top)
    line_height: f32,
    size: (f32, f32),            // measured widget size (0,0 on first frame)
    viewport: (f32, f32),
) -> ResolvedContent { /* choose above/below by fit */ }
```

**Render/interaction** — `EditorElement::prepaint` resolves each registered content widget's anchor byte to `(x, y)` via `projection::caret_cell` + `ShapedLine::x_for_index` (already used for the caret) and writes `Vec<ResolvedContent>` into a shared `Rc<Cell<..>>` (the `content_top` pattern). `EditorView::render` reads it and emits, per widget, `gpui::deferred(gpui::anchored().position(point(px(x), px(y))).snap_to_window().child(host_view)).with_priority(P_CONTENT)`. Anchors off-screen are skipped (`None`). No new editing path.

**Files:** create `crates/editor/src/widgets/content.rs`; modify `element.rs` (resolve + share), `view.rs` (register API + render anchored children).

### 3.4 Overlay widgets (viewport-fixed layer)

**Pure model** — `crates/editor/src/widgets/overlay.rs`:

```rust
/// Which viewport corner an overlay widget is pinned to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayCorner { TopLeft, TopRight, BottomLeft, BottomRight }

/// A widget fixed to the viewport (does NOT scroll with text): find box, minimap toggle.
pub struct OverlayWidget {
    pub id: u32,
    pub corner: OverlayCorner,
    pub offset: (f32, f32),   // inset from the corner, logical px
    pub size: (f32, f32),
}

/// Viewport-relative rect `(x, y, w, h)` for the widget given the editor size.
pub fn overlay_rect(editor_size: (f32, f32), w: &OverlayWidget) -> (f32, f32, f32, f32) { /* … */ }
```

**Render/interaction** — pure corner math (no per-frame anchor resolution needed; it is viewport-fixed). `EditorView::render` emits each overlay widget as `gpui::deferred(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).child(host_view)).with_priority(P_OVERLAY)`. This generalizes the existing buffer-local `FindView` (which is exactly a top-right overlay widget) — the find bar becomes the first `OverlayWidget` client.

**Files:** create `crates/editor/src/widgets/overlay.rs`; modify `view.rs` (register + render). Reference: `crates/workbench/src/find.rs` (the current ad-hoc overlay to migrate later).

### 3.5 ZoneWidget framework (framed resizable inline panel — the peek base)

**Model** — composes 3.2 (view zone reserves the band) + a frame. `crates/editor/src/widgets/zone_widget.rs`:

```rust
/// A framed, resizable inline panel occupying a view zone (peek/rename base).
pub struct ZoneWidget {
    zone: ZoneId,
    header: gpui::SharedString,
    body: gpui::AnyView,        // host content (references list, rename input)
    min_height: f32,
    max_height: f32,
    resizable: bool,
    focus: gpui::FocusHandle,
}

impl ZoneWidget {
    /// Reserve `height` px in the editor's `ZoneMap` after `after_byte` and frame `body`.
    pub fn new(after_byte: usize, height: f32, header: impl Into<gpui::SharedString>,
               body: gpui::AnyView, cx: &mut gpui::Context<Self>) -> Self { /* … */ }
    /// Drag-resize delta from the bottom handle; clamps to [min,max] and updates the zone.
    pub fn resize_by(&mut self, dy: f32, editor: &gpui::Entity<EditorView>, cx: &mut gpui::Context<Self>) { /* … */ }
}
```

**Render/interaction** — a GPUI view rendered inside the zone band (3.2): a bordered `div` (top+bottom rule via `paint_quad`/`div().border`), a header row with a title + close button, the `body` child filling the rest, and — when `resizable` — a 4px bottom drag strip whose `on_mouse` updates the zone height and calls the editor to re-lay-out. Escape closes it (removes the zone). Peek-references and rename-in-place are hosts that pass a body view; this framework owns none of their logic.

**Files:** create `crates/editor/src/widgets/zone_widget.rs`; modify `view.rs` (open/close API forwarding to `ZoneMap`).

### 3.6 In-editor message bar (transient inline notice)

**Model** — `crates/editor/src/widgets/message_bar.rs`:

```rust
/// Severity drives the accent color + a11y role.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity { Info, Warning, Error }

/// A one-line transient notice with optional inline actions.
pub struct MessageBar {
    pub severity: Severity,
    pub text: gpui::SharedString,
    /// Inline buttons: (label, CommandId to dispatch).
    pub actions: Vec<(gpui::SharedString, lini_commands::CommandId)>,
    /// Auto-dismiss after this many frames of the render clock; `None` = sticky.
    pub ttl: Option<u32>,
}
```

**Render/interaction** — a `MessageBar` is hosted on the overlay-widget surface (3.4) at `OverlayCorner::TopRight` (WUI-D9) by default, or anchored to a byte via a content widget. It renders a rounded `div` with the accent stripe, the text, action buttons (each dispatches its `CommandId` through the workbench palette dispatch, WUI-D7), and an ✕ close. TTL decrements on each `render`; at 0 it auto-removes. Used by find ("3 of 12"), "file changed on disk", and save errors.

**Files:** create `crates/editor/src/widgets/message_bar.rs`; modify `view.rs` (show/dismiss API).

### 3.7 Editor context menu (right-click, data-driven)

**Pure model** — `crates/commands/src/menu.rs` (L2, pure, reuses `CommandId`/`WhenClause`/`ContextKeys`):

```rust
/// One entry in a data-driven menu.
pub enum MenuItem {
    /// Runs `command` when invoked; hidden/disabled unless `when` holds.
    Action { command: lini_commands::CommandId, label: String, when: Option<lini_commands::WhenClause> },
    /// A visual divider (collapsed when adjacent to another or at an edge).
    Separator,
    /// A nested submenu.
    Submenu { label: String, items: Vec<MenuItem> },
}

/// A menu definition (the editor context menu is one instance).
pub struct MenuModel { pub items: Vec<MenuItem> }

/// A resolved, display-ready entry after `when`-filtering.
pub enum ResolvedItem { Action { command: lini_commands::CommandId, label: String }, Separator, Submenu { label: String, items: Vec<ResolvedItem> } }

impl MenuModel {
    /// Filter by `ctx` (drop failing actions, prune empty submenus, dedup/edge-trim
    /// separators). Mirrors `CommandRegistry::list_for_palette`. Pure, total.
    pub fn resolve(&self, ctx: &lini_commands::ContextKeys) -> Vec<ResolvedItem> { /* … */ }
}
```

**Render/interaction** — a workbench view `crates/workbench/src/context_menu.rs`: on `EditorMouse::Context { position }` (new right-click variant reported by `element.rs`), the workbench snapshots `ContextKeys`, calls `MenuModel::resolve`, and renders `gpui::deferred(gpui::anchored().position(cursor_px).snap_to_window().child(menu_div)).with_priority(P_MENU)`. Rows are keyboard-navigable (up/down/enter/esc) and emit `MenuEvent::Invoke(CommandId)`, routed through `dispatch_palette_action` (WUI-D7). A click-outside/esc dismisses. Reuses the `FuzzyOverlay` row-highlight look for selection.

**Files:** create `crates/commands/src/menu.rs`, `crates/workbench/src/context_menu.rs`; modify `crates/commands/src/lib.rs` (`pub mod menu`), `element.rs` (`EditorMouse::Context` + right-button hit), `workbench.rs` (own the menu entity, subscribe, dispatch).

### 3.8 Quick Access prefix providers (go-to-line, go-to-symbol) with live preview

**Pure model** — `crates/workbench/src/overlay/prefix.rs` (framework-free):

```rust
/// Which candidate source the current query selects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccessMode { Files, GoToLine, GoToSymbol }

/// Split a raw Quick Access query into its mode + the residual pattern.
/// `:` → GoToLine, `@` → GoToSymbol, else Files. Total, O(1).
pub fn classify(query: &str) -> (AccessMode, &str) {
    match query.as_bytes().first() {
        Some(b':') => (AccessMode::GoToLine, &query[1..]),
        Some(b'@') => (AccessMode::GoToSymbol, &query[1..]),
        _ => (AccessMode::Files, query),
    }
}

/// Parse a `GoToLine` residual (`"120"` or `"120:5"`) to a 1-based (line, col?).
pub fn parse_line(residual: &str) -> Option<(u32, Option<u32>)> { /* … */ }
```

**Render/interaction** — extend `QuickOpen` (`overlay/quick_open.rs`). On each `set_query`, call `classify`; when the mode changes, swap the overlay's candidate set: `GoToSymbol` reuses the existing `symbols(&snapshot, lang)` source (already built) but for the whole active doc; `GoToLine` synthesizes a single "Go to line N" candidate from `parse_line`; `Files` is today's behavior. **Live preview:** `QuickOpen` saves the active editor's `(Selection, scroll_top)` when it opens; on `select_up/down` (a new preview hook) it navigates the active editor to the highlighted line/symbol *without* committing; on `close` without activation it restores the saved origin; on `activate` it keeps the navigation (reusing `handle_activation`). `QuickOpenKey` gains a `Line { path, line, col }` variant.

**Files:** create `crates/workbench/src/overlay/prefix.rs`; modify `overlay/quick_open.rs` (classify+swap, `Line` key, preview save/restore), `overlay/mod.rs` (`pub mod prefix`), `workbench.rs` (thread the active-editor preview handle).

## 4. Definition of Done

- **Glyph margin:** `resolve_lane_icons` dedups to one icon per `(row,lane)` by priority (proptest); icons paint only for visible rows (`icons_painted <= visible+margin`, gate); a gutter-band left-click reports `EditorMouse::GutterClick { row, lane }` (element test).
- **View zones:** `ZoneMap::height_above` sums only zones above a row (proptest); `remap` moves anchors through a `ChangeSet` identically to selection remap (proptest); a zone shifts subsequent rows down by its height (element `draw` test asserts `row_top(after+1)` grew).
- **Content widgets:** `resolve_content` picks Below when it fits and Above when Below overflows the viewport (proptest); an on-screen anchor produces exactly one `anchored` child, an off-screen anchor produces none (view `draw` test).
- **Overlay widgets:** `overlay_rect` places each corner correctly and stays within the editor for non-negative offsets (proptest); the find bar renders as an overlay widget without regressing its existing tests.
- **ZoneWidget:** opening reserves a zone and renders header+body+close; `resize_by` clamps to `[min,max]` and updates the zone height (proptest on clamp + view test on render); Esc closes and removes the zone.
- **Message bar:** shows text+actions with the severity accent; an action button dispatches its `CommandId`; `ttl` reaching 0 auto-dismisses (unit test on the countdown + view render test).
- **Context menu:** `MenuModel::resolve` drops `when`-failing actions, prunes empty submenus, and edge-trims separators (proptest); right-click opens the popup at the cursor, arrow/enter selects, an action routes through `dispatch_palette_action`, esc/click-out dismisses (workbench tests).
- **Quick Access prefixes:** `classify` routes `:`/`@`/default correctly and `parse_line` handles `N` and `N:C` (proptest); typing `:120` then Enter moves the active caret to line 120; typing `@foo` lists symbols; canceling a preview restores the original selection+scroll (workbench tests).
- All new pure modules `#[deny(missing_docs)]`, zero `unwrap`/`expect` outside `#[cfg(test)]`; `cargo xtask check` green.

## 5. Non-goals / explicitly deferred

- The **decorations model**, **variable line heights / view-model**, and **gutter/content-left split** themselves — owned by `2026-07-06-lini-gap-core-model-view-design.md`; this area consumes them.
- Concrete feature *hosts*: hover provider, signature help, suggest widget, peek-references content, rename logic, inline diff — later roadmap phases build these ON the surfaces defined here.
- An icon font: glyph margin uses plain codepoints now; an SVG/icon-font atlas is deferred.
- Menu contributions from WASM extensions (Phase 6 extension host) — the `MenuModel` is extensible but wiring extension-contributed items is deferred.
- Word-wrap interaction with content-widget x-mapping (single visual line per row today).
- Overlay-widget drag/resize (only ZoneWidget resizes); overlay widgets are fixed-size this phase.

## 6. Testing strategy

- **Headless proptests (pure, no GPUI):** `resolve_lane_icons` priority dedup; `ZoneMap::height_above` monotonicity + `remap` vs `ChangeSet::map_pos` equivalence to selection remap; `resolve_content` above/below fit; `overlay_rect` corner math + containment; `MenuModel::resolve` filtering/pruning invariants; `prefix::classify` + `parse_line` totality. These live in each module's `#[cfg(test)]` with `#![allow(clippy::unwrap_used, clippy::expect_used)]` and run without the GPU stack.
- **`VisualTestContext::draw` element tests:** drive the real `request_layout → prepaint → paint` for glyph-icon painting and zone height reservation (`cx.add_window_view(|_,_| gpui::Empty)` + `vcx.draw(..)`, mirroring `element.rs` tests); assert the `EditorElement` reports the right anchors and paints without panic.
- **View/workbench tests (`gpui::test`):** content/overlay/zone/message/menu views render via `add_window_view`; right-click → menu → dispatch; Quick Access `:`/`@` navigation + preview restore, mirroring `overlay/quick_open.rs` tests.
- **Probe/gate:** new `icons_painted` thread-local (cfg `test`/`perf-probe`) with reset/read, asserted `<= visible_rows + margin` over a small doc vs a 100× doc — the O(visible) analogue of `lines_shaped_is_independent_of_doc_size`. ZoneWidget/menu row realization reuse the existing virtualization probes where applicable.

## 7. Risks & mitigations

- **Enabler coupling.** View zones/content widgets/glyph margin need the view-model + gutter split. *Mitigation:* the pure models take enabler outputs as plain arguments so they compile and proptest standalone; render/wire tasks are ordered after the enabler in the plan and fail loudly (compile error) if the referenced API drifts.
- **Anchor drift on edits.** Zone/content anchors could desync from text. *Mitigation:* both remap through `ChangeSet::map_pos` in `edit_with`, the same L1 path selections already use; a proptest asserts equivalence to selection remap.
- **Draw-order / occlusion bugs.** Multiple floating layers can fight for the top. *Mitigation:* a single `with_priority` constant table (`P_CONTENT < P_OVERLAY < P_MENU < P_MESSAGE`) in `widgets/mod.rs`; `snap_to_window()` keeps popups on-screen.
- **O(visible) regression.** Naive icon/zone painting could iterate all decorations. *Mitigation:* the decorations query is pre-clipped to visible rows and the `icons_painted` gate fails CI if painting scales with document size.
- **Preview side-effects leak.** A Quick Access preview could commit an unwanted navigation. *Mitigation:* save-origin-on-open / restore-on-cancel is unit-tested; preview never calls `Buffer::apply` (selection + scroll only, no edit).
- **Context-menu double dispatch.** Right-click could both open a menu and place a caret. *Mitigation:* the right-button branch in `element.rs` reports only `EditorMouse::Context` and does not move the caret; left-button paths are unchanged.

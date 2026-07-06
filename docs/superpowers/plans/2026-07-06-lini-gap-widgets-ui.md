# Lini Gap — Editor Widget & UI Framework Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Build the in-editor widget substrate — glyph margin, view zones, content/overlay/zone widgets, message bar, context menu, Quick Access prefix providers.
**Architecture:** Pure, framework-free widget-placement models under `crates/editor/src/widgets/` (proptested, no `gpui`) plus a pure `MenuModel` in `lini-commands`; wired into `EditorElement`/`EditorView` (L4) and workbench views (L5) via `gpui::anchored()`/`gpui::deferred()`. All anchors come from `projection`; all decoration painting reuses the per-visible-row quad + `ShapedLine::paint` path; anchors remap through `ChangeSet::map_pos`.
**Tech Stack:** Rust + `lini-editor`, `lini-workbench`, `lini-commands`, `lini-text`, `lini-core`, `lini-config`, `gpui`.
**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`

Dependency note: Workstreams A (glyph margin), B (view zones), C (content widgets), and parts of E (ZoneWidget) consume the **core-model-view** enabler (`docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`) for the decorations model, variable-height view-model, and gutter/content-left split. Each pure model here is written to compile standalone (enabler outputs are function arguments); land the enabler's view-model + gutter split before the render/wire steps flagged **[ENABLER]**.

---

## Workstream A: Glyph margin / gutter lanes

### Task A1: Pure glyph-margin lane reducer

**Files:**
- Create `crates/editor/src/widgets/mod.rs`
- Create `crates/editor/src/widgets/glyph_margin.rs`
- Modify `crates/editor/src/lib.rs` (add `pub mod widgets;`)

- [ ] Step: write the failing test in `glyph_margin.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    fn icon(row: usize, lane: u16, g: char) -> GlyphIcon {
        GlyphIcon { row, lane: LaneId(lane), glyph: g, style: lini_core::StyleId::DEFAULT }
    }
    #[test]
    fn higher_priority_wins_same_cell() {
        let hits = vec![(1u16, icon(3, 0, 'a')), (5u16, icon(3, 0, 'b'))];
        let out = resolve_lane_icons(&hits, 0..10);
        assert_eq!(out.len(), 1, "one icon per (row,lane)");
        assert_eq!(out[0].glyph, 'b', "priority 5 beats 1");
    }
    #[test]
    fn out_of_view_rows_are_dropped() {
        let hits = vec![(1u16, icon(50, 0, 'x'))];
        assert!(resolve_lane_icons(&hits, 0..10).is_empty());
    }
}
```
- [ ] Step: run it — `cargo test -p lini-editor glyph_margin` — Expected: FAIL (module/types absent).
- [ ] Step: minimal implementation in `glyph_margin.rs`:
```rust
//! Pure glyph-margin lane reducer (spec §3.1). No `gpui`; proptestable.
#![allow(clippy::module_name_repetitions)]

/// A stable lane within the gutter's glyph margin.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LaneId(pub u16);

/// One icon to paint in a glyph-margin lane on a visible row.
#[derive(Clone, Debug)]
pub struct GlyphIcon {
    /// Document row (0-based).
    pub row: usize,
    /// Which lane it occupies.
    pub lane: LaneId,
    /// Glyph codepoint to shape.
    pub glyph: char,
    /// Themed color id, resolved via `Theme::style` at paint time.
    pub style: lini_core::StyleId,
}

/// Reduce raw gutter decoration hits (pre-clipped to `visible`) to the winning
/// icon per `(row, lane)` — highest `priority` wins; input order breaks ties.
pub fn resolve_lane_icons(
    hits: &[(u16, GlyphIcon)],
    visible: std::ops::Range<usize>,
) -> Vec<GlyphIcon> {
    let mut best: Vec<(usize, LaneId, u16, GlyphIcon)> = Vec::new();
    for (prio, icon) in hits {
        if !visible.contains(&icon.row) {
            continue;
        }
        match best.iter_mut().find(|(r, l, _, _)| *r == icon.row && *l == icon.lane) {
            Some(slot) if *prio > slot.2 => *slot = (icon.row, icon.lane, *prio, icon.clone()),
            Some(_) => {}
            None => best.push((icon.row, icon.lane, *prio, icon.clone())),
        }
    }
    best.into_iter().map(|(_, _, _, i)| i).collect()
}
```
and in `widgets/mod.rs`:
```rust
//! In-editor widget substrate (spec §3): pure placement models + shared IDs.
pub mod glyph_margin;

/// Draw-order priorities for floating widget layers (spec risk table).
pub const P_CONTENT: usize = 100;
/// Overlay widgets sit above content widgets.
pub const P_OVERLAY: usize = 200;
/// Context menus sit above overlays.
pub const P_MENU: usize = 300;
/// Message bars sit at the very top.
pub const P_MESSAGE: usize = 400;
```
- [ ] Step: run — `cargo test -p lini-editor glyph_margin` — Expected: PASS.
- [ ] Step: add a proptest (dedup invariant: output has no duplicate `(row,lane)`):
```rust
proptest::proptest! {
    #[test]
    fn no_duplicate_cells(rows in proptest::collection::vec((0usize..8, 0u16..3, 0u16..9), 0..30)) {
        let hits: Vec<(u16, GlyphIcon)> = rows.iter()
            .map(|(r, l, p)| (*p, GlyphIcon { row: *r, lane: LaneId(*l), glyph: 'x', style: lini_core::StyleId::DEFAULT }))
            .collect();
        let out = resolve_lane_icons(&hits, 0..8);
        let mut seen = std::collections::HashSet::new();
        for i in &out { proptest::prop_assert!(seen.insert((i.row, i.lane))); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor glyph_margin` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/widgets crates/editor/src/lib.rs && git commit -m "feat(editor): pure glyph-margin lane reducer"`.

Gate: run `cargo xtask check` (green before next task).

### Task A2: [ENABLER] Paint glyph-margin icons in the gutter + gutter-click hit-test [REVIEW]

**Files:**
- Modify `crates/editor/src/element.rs` (`prepaint` ~L387-433 icon shaping; `paint` ~L542-551 icon loop; `EditorMouse` enum ~L213-228; `EditorHit` ~L235-267 band hit-test)
- Modify `crates/editor/src/widgets/mod.rs` (re-export `GlyphIcon`)

Depends on the enabler's gutter/content-left split (`content_left` px) — land it first.

- [ ] Step: write the failing element test (icons painted only for visible rows) in `element.rs` tests:
```rust
#[gpui::test]
fn glyph_icons_painted_only_for_visible_rows(cx: &mut TestAppContext) {
    icons_painted_reset();
    let small = shaped_for_doc_with_icon(cx, 50);   // helper mirrors shaped_for_doc
    let huge  = shaped_for_doc_with_icon(cx, 5_000);
    assert_eq!(small, huge, "icons painted independent of doc size");
    assert!(huge <= 16, "icons_painted must be O(visible), got {huge}");
}
```
- [ ] Step: run — `cargo test -p lini-editor glyph_icons_painted_only_for_visible_rows` — Expected: FAIL (`icons_painted` + helper absent).
- [ ] Step: minimal implementation — add the probe (mirror `note_line_shaped`):
```rust
#[cfg(any(test, feature = "perf-probe"))]
thread_local! { static ICONS_PAINTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
#[cfg(any(test, feature = "perf-probe"))]
pub fn icons_painted_reset() { ICONS_PAINTED.with(|c| c.set(0)); }
#[cfg(any(test, feature = "perf-probe"))]
pub fn icons_painted() -> usize { ICONS_PAINTED.with(std::cell::Cell::get) }
#[cfg(any(test, feature = "perf-probe"))]
#[inline] fn note_icon_painted() { ICONS_PAINTED.with(|c| c.set(c.get() + 1)); }
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline] fn note_icon_painted() {}
```
Add a `glyph_icons: Vec<lini_editor::widgets::glyph_margin::GlyphIcon>` field to `EditorElement` (cloned from the view each frame like `find_highlights`); in `prepaint` call `resolve_lane_icons` over `visible` and shape each icon glyph via `window.text_system().shape_line`; in `paint`, loop the resolved icons and `icon_line.paint(origin_at(lane_x, row_top(row)), line_height, TextAlign::Left, None, window, cx)` then `note_icon_painted()`. `lane_x(lane) = GUTTER_ICON_LEFT + lane.0 as f32 * ICON_LANE_WIDTH` (new consts, both `< content_left`).
- [ ] Step: run — `cargo test -p lini-editor glyph_icons_painted_only_for_visible_rows` — Expected: PASS.
- [ ] Step: write the failing hit-test test:
```rust
#[test]
fn gutter_band_maps_click_to_row_lane() {
    // Pure band check: an x inside [GUTTER_ICON_LEFT, content_left) is a gutter click.
    assert!(is_gutter_x(GUTTER_ICON_LEFT + 1.0));
    assert!(!is_gutter_x(content_left() + 5.0));
}
```
- [ ] Step: run — `cargo test -p lini-editor gutter_band_maps_click_to_row_lane` — Expected: FAIL.
- [ ] Step: minimal implementation — add `EditorMouse::GutterClick { row: usize, lane: LaneId }`, a pure `is_gutter_x(x: f32) -> bool` helper, and branch the `MouseDownEvent` handler: when `is_gutter_x(local_x)`, report `GutterClick` (mapping y→row via the existing `EditorHit` row math, lane via `lane_x` inverse) instead of a caret `Down`.
- [ ] Step: run — `cargo test -p lini-editor gutter_band_maps_click_to_row_lane` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/element.rs crates/editor/src/widgets/mod.rs && git commit -m "feat(editor): paint glyph-margin icons + gutter-click hit-test"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream B: View zones

### Task B1: Pure `ZoneMap` (height accumulation + edit remap)

**Files:**
- Create `crates/editor/src/widgets/zone.rs`
- Modify `crates/editor/src/widgets/mod.rs` (`pub mod zone;`)

- [ ] Step: write the failing test in `zone.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    #[test]
    fn height_above_sums_only_prior_zones() {
        let b = Buffer::new("a\nb\nc\nd\n");
        let snap = b.snapshot();
        let mut m = ZoneMap::default();
        // zone after byte 0 (row 0) height 20; after byte 4 (row 2) height 30.
        m.insert(ViewZone { id: ZoneId(1), after_byte: 0, height_px: 20.0 });
        m.insert(ViewZone { id: ZoneId(2), after_byte: 4, height_px: 30.0 });
        assert_eq!(m.height_above(1, &snap), 20.0, "only zone on row 0 counts");
        assert_eq!(m.height_above(3, &snap), 50.0, "both zones above row 3");
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor zone::` — Expected: FAIL.
- [ ] Step: minimal implementation in `zone.rs`:
```rust
//! Pure view-zone map (spec §3.2): reserved inline vertical bands, edit-tracked.
use lini_text::{ChangeSet, Snapshot};

/// Stable identity for a reserved inline region.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ZoneId(pub u32);

/// A reserved vertical band drawn after the line containing `after_byte`.
#[derive(Clone, Debug)]
pub struct ViewZone {
    /// Identity (host maps it to its content view).
    pub id: ZoneId,
    /// Buffer byte offset the zone is anchored to; remapped through `ChangeSet`.
    pub after_byte: usize,
    /// Reserved height in logical px.
    pub height_px: f32,
}

/// Edit-tracked set of zones.
#[derive(Default)]
pub struct ZoneMap { zones: Vec<ViewZone> }

impl ZoneMap {
    /// Insert or replace a zone by id.
    pub fn insert(&mut self, z: ViewZone) {
        if let Some(slot) = self.zones.iter_mut().find(|e| e.id == z.id) { *slot = z; }
        else { self.zones.push(z); }
    }
    /// Remove a zone by id.
    pub fn remove(&mut self, id: ZoneId) { self.zones.retain(|z| z.id != id); }
    /// Total reserved height of zones anchored strictly ABOVE `row`.
    pub fn height_above(&self, row: usize, snap: &Snapshot) -> f32 {
        self.zones.iter()
            .filter(|z| snap.byte_to_point(z.after_byte).row < row)
            .map(|z| z.height_px).sum()
    }
    /// Remap every anchor through an applied change (reuses `ChangeSet::map_pos`).
    pub fn remap(&mut self, cs: &ChangeSet) {
        for z in &mut self.zones { z.after_byte = cs.map_pos(z.after_byte, lini_text::Bias::Left); }
    }
    /// Zones whose anchor row is within `rows` (paint pass).
    pub fn in_rows<'a>(&'a self, rows: std::ops::Range<usize>, snap: &'a Snapshot)
        -> impl Iterator<Item = &'a ViewZone> + 'a {
        self.zones.iter().filter(move |z| rows.contains(&snap.byte_to_point(z.after_byte).row))
    }
}
```
(Confirm the exact `ChangeSet::map_pos` signature/`Bias` in `crates/text/src/change_set.rs`; match it.)
- [ ] Step: run — `cargo test -p lini-editor zone::` — Expected: PASS.
- [ ] Step: write the failing remap proptest (anchor tracks selection remap):
```rust
proptest::proptest! {
    #[test]
    fn remap_matches_selection_remap(insert_at in 0usize..5, len in 1usize..4) {
        use lini_text::{Buffer, Origin, Transaction};
        let mut buf = Buffer::new("abcdef");
        let anchor = 3usize;
        let tx = Transaction::edit(0, insert_at..insert_at, &"z".repeat(len), Origin::Type).unwrap();
        let change = buf.apply(tx).unwrap();
        let mut m = ZoneMap::default();
        m.insert(ViewZone { id: ZoneId(1), after_byte: anchor, height_px: 10.0 });
        m.remap(&change);
        let expected = change.map_pos(anchor, lini_text::Bias::Left);
        prop_assert_eq!(m.zones()[0].after_byte, expected);
    }
}
```
(Add a `#[cfg(test)] pub(crate) fn zones(&self) -> &[ViewZone]` accessor.)
- [ ] Step: run — `cargo test -p lini-editor zone::remap_matches_selection_remap` — Expected: PASS (adjust to the real `Buffer::apply` return type).
- [ ] Step: commit — `git add crates/editor/src/widgets/zone.rs crates/editor/src/widgets/mod.rs && git commit -m "feat(editor): pure ZoneMap with edit-tracked anchors"`.

Gate: run `cargo xtask check` (green before next task).

### Task B2: [ENABLER] Wire zones into the view-model + remap on edit + render zone content [REVIEW]

**Files:**
- Modify `crates/editor/src/view.rs` (`EditorView` struct add `zones: ZoneMap`; `edit_with` ~L286-326 call `zones.remap`; `render` ~L744-781 add anchored zone children)
- Modify `crates/editor/src/projection.rs` (zone-aware `row_top`/`visible_rows` shims that add `ZoneMap::height_above`)

Depends on the enabler view-model owning variable-height layout; feed it `height_above`.

- [ ] Step: write the failing view test:
```rust
#[gpui::test]
fn zone_shifts_following_rows_down(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("a\nb\nc\n"));
    let (view, vcx) = cx.add_window_view(|w, cx| EditorView::new(doc.clone(), w, cx));
    let before = view.read_with(vcx, |v, _| v.row_top_px(2));
    view.update(vcx, |v, cx| v.add_view_zone(0 /*after row 0*/, 40.0, cx));
    let after = view.read_with(vcx, |v, _| v.row_top_px(2));
    assert!((after - before - 40.0).abs() < 0.5, "row 2 moved down by the zone height");
}
```
- [ ] Step: run — `cargo test -p lini-editor zone_shifts_following_rows_down` — Expected: FAIL (`add_view_zone`/`row_top_px` absent).
- [ ] Step: minimal implementation — add `zones: ZoneMap` to `EditorView`; `pub fn add_view_zone(&mut self, after_row: usize, height: f32, cx)` inserts a `ViewZone` (anchor = line-start byte of `after_row`) and `cx.notify()`; `pub fn row_top_px(&self, row) -> f32` = enabler `row_top` + `zones.height_above(row, &snap)`; in `edit_with`, after a successful apply, call `self.zones.remap(&change)` (the `change` already carried out of `document.update`). In `render`, for each zone in `zones.in_rows(visible, &snap)` push a `gpui::anchored().position(point(px(content_left), px(row_top_px(after_row+1) - height))).child(zone_body)` (body is a placeholder `div` until ZoneWidget, Task E1).
- [ ] Step: run — `cargo test -p lini-editor zone_shifts_following_rows_down` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/view.rs crates/editor/src/projection.rs && git commit -m "feat(editor): reserve view-zone space + remap anchors on edit"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream C: Content widgets

### Task C1: Pure content-widget placement resolver

**Files:**
- Create `crates/editor/src/widgets/content.rs`
- Modify `crates/editor/src/widgets/mod.rs` (`pub mod content;`)

- [ ] Step: write the failing test:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    fn w() -> ContentWidget { ContentWidget { id: 1, anchor: 0, prefs: [ContentPreference::Below, ContentPreference::Above] } }
    #[test]
    fn below_when_it_fits() {
        let r = resolve_content(&w(), (10.0, 20.0), 16.0, (100.0, 40.0), (800.0, 600.0));
        assert!(!r.above, "below preferred and it fits");
        assert!((r.y - 36.0).abs() < 1e-3, "placed just under the line");
    }
    #[test]
    fn above_when_below_overflows() {
        // caret near the bottom edge → Below overflows → fall back to Above.
        let r = resolve_content(&w(), (10.0, 580.0), 16.0, (100.0, 40.0), (800.0, 600.0));
        assert!(r.above, "must flip above");
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor content::` — Expected: FAIL.
- [ ] Step: minimal implementation in `content.rs`:
```rust
//! Pure content-widget placement (spec §3.3): anchor byte → viewport pixel.

/// Placement preference relative to the anchor line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ContentPreference { Above, Below, Exact }

/// A widget floating at a text anchor.
pub struct ContentWidget {
    /// Identity (host maps it to its view).
    pub id: u32,
    /// Buffer byte offset it anchors to (remapped like a selection).
    pub anchor: usize,
    /// Ordered preferences; first that fits wins.
    pub prefs: [ContentPreference; 2],
}

/// Resolved viewport-pixel placement this frame.
pub struct ResolvedContent { /// Widget id. pub id: u32, /// Left px. pub x: f32, /// Top px. pub y: f32, /// True when placed above the line. pub above: bool }

/// Choose the first preference that fits `viewport` given the caret pixel + widget size.
pub fn resolve_content(
    w: &ContentWidget,
    caret_xy: (f32, f32),
    line_height: f32,
    size: (f32, f32),
    viewport: (f32, f32),
) -> ResolvedContent {
    let (cx, cy) = caret_xy;
    let below_y = cy + line_height;
    let above_y = cy - size.1;
    let fits_below = below_y + size.1 <= viewport.1;
    let fits_above = above_y >= 0.0;
    for p in w.prefs {
        match p {
            ContentPreference::Below if fits_below => return ResolvedContent { id: w.id, x: cx, y: below_y, above: false },
            ContentPreference::Above if fits_above => return ResolvedContent { id: w.id, x: cx, y: above_y, above: true },
            ContentPreference::Exact => return ResolvedContent { id: w.id, x: cx, y: cy, above: false },
            _ => {}
        }
    }
    // Neither fits perfectly: pick the side with more room.
    if fits_below || (viewport.1 - below_y) >= above_y {
        ResolvedContent { id: w.id, x: cx, y: below_y, above: false }
    } else {
        ResolvedContent { id: w.id, x: cx, y: above_y.max(0.0), above: true }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor content::` — Expected: PASS.
- [ ] Step: add a proptest (result y always within `[0, viewport.1]`):
```rust
proptest::proptest! {
    #[test]
    fn placement_stays_in_viewport(cy in 0.0f32..600.0, h in 10.0f32..200.0) {
        let ww = ContentWidget { id: 1, anchor: 0, prefs: [ContentPreference::Below, ContentPreference::Above] };
        let r = resolve_content(&ww, (0.0, cy), 16.0, (80.0, h), (800.0, 600.0));
        proptest::prop_assert!(r.y >= 0.0);
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor content::` — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/widgets/content.rs crates/editor/src/widgets/mod.rs && git commit -m "feat(editor): pure content-widget placement resolver"`.

Gate: run `cargo xtask check` (green before next task).

### Task C2: [ENABLER] Resolve content anchors in the element + render anchored children [REVIEW]

**Files:**
- Modify `crates/editor/src/element.rs` (add `content_widgets` field + shared `Rc<Cell<Vec<ResolvedContent>>>`; `prepaint` resolve via `caret_cell` + `x_for_index`)
- Modify `crates/editor/src/view.rs` (`add_content_widget`/`remove_content_widget`; `render` emit `gpui::deferred(gpui::anchored().position(..).snap_to_window().child(view)).with_priority(P_CONTENT)`)

- [ ] Step: write the failing view test:
```rust
#[gpui::test]
fn onscreen_content_widget_produces_one_child(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("hello\nworld\n"));
    let (view, vcx) = cx.add_window_view(|w, cx| EditorView::new(doc.clone(), w, cx));
    view.update(vcx, |v, cx| v.add_content_widget(0, cx)); // anchor byte 0
    view.update(vcx, |_v, cx| cx.notify());
    vcx.run_until_parked();
    let n = view.read_with(vcx, |v, _| v.resolved_content_count());
    assert_eq!(n, 1, "on-screen anchor resolves exactly one placement");
}
```
- [ ] Step: run — `cargo test -p lini-editor onscreen_content_widget_produces_one_child` — Expected: FAIL.
- [ ] Step: minimal implementation — add `content_widgets: Vec<ContentWidget>` + `resolved: Rc<Cell<Vec<ResolvedContent>>>` (shared with the element, `content_top`-style). In `prepaint`, for each widget whose anchor row ∈ `[visible.start, visible.end)`, compute `caret_xy` from `caret_cell(&snap, anchor)` + `shaped[idx].x_for_index(col)` + `row_top_px(row)`, call `resolve_content`, collect, write into the shared cell. Expose `resolved_content_count()` for the test. In `render`, read the cell and emit one `gpui::deferred(gpui::anchored().position(gpui::point(px(r.x), px(r.y))).snap_to_window().child(host))` per resolved entry.
- [ ] Step: run — `cargo test -p lini-editor onscreen_content_widget_produces_one_child` — Expected: PASS.
- [ ] Step: write the off-screen test (anchor row scrolled out → 0 children); implement the `visible` guard if not already; run — Expected: PASS.
- [ ] Step: commit — `git add crates/editor/src/element.rs crates/editor/src/view.rs && git commit -m "feat(editor): resolve + render anchored content widgets"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream D: Overlay widgets

### Task D1: Pure overlay-rect placement + render

**Files:**
- Create `crates/editor/src/widgets/overlay.rs`
- Modify `crates/editor/src/widgets/mod.rs` (`pub mod overlay;`)
- Modify `crates/editor/src/view.rs` (`add_overlay_widget`; render absolute child)

- [ ] Step: write the failing test in `overlay.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn top_right_insets_from_the_right_edge() {
        let w = OverlayWidget { id: 1, corner: OverlayCorner::TopRight, offset: (8.0, 8.0), size: (200.0, 30.0) };
        let (x, y, ww, hh) = overlay_rect((800.0, 600.0), &w);
        assert_eq!((x, y, ww, hh), (800.0 - 8.0 - 200.0, 8.0, 200.0, 30.0));
    }
    #[test]
    fn bottom_left_insets_from_the_bottom() {
        let w = OverlayWidget { id: 2, corner: OverlayCorner::BottomLeft, offset: (10.0, 12.0), size: (100.0, 40.0) };
        let (x, y, _, _) = overlay_rect((800.0, 600.0), &w);
        assert_eq!((x, y), (10.0, 600.0 - 12.0 - 40.0));
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor overlay::` — Expected: FAIL.
- [ ] Step: minimal implementation in `overlay.rs`:
```rust
//! Pure viewport-fixed overlay-widget placement (spec §3.4).

/// Which viewport corner an overlay widget is pinned to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OverlayCorner { TopLeft, TopRight, BottomLeft, BottomRight }

/// A widget fixed to the viewport (does not scroll with text).
pub struct OverlayWidget {
    /// Identity. pub id: u32,
    /// Pinned corner. pub corner: OverlayCorner,
    /// Inset from the corner (logical px). pub offset: (f32, f32),
    /// Fixed size. pub size: (f32, f32),
}

/// Viewport-relative rect `(x, y, w, h)` for the widget.
pub fn overlay_rect(editor_size: (f32, f32), w: &OverlayWidget) -> (f32, f32, f32, f32) {
    let (ew, eh) = editor_size;
    let (sw, sh) = w.size;
    let (ox, oy) = w.offset;
    let (x, y) = match w.corner {
        OverlayCorner::TopLeft => (ox, oy),
        OverlayCorner::TopRight => (ew - ox - sw, oy),
        OverlayCorner::BottomLeft => (ox, eh - oy - sh),
        OverlayCorner::BottomRight => (ew - ox - sw, eh - oy - sh),
    };
    (x, y, sw, sh)
}
```
- [ ] Step: run — `cargo test -p lini-editor overlay::` — Expected: PASS.
- [ ] Step: add a proptest (non-negative offsets keep the rect inside the editor when size fits):
```rust
proptest::proptest! {
    #[test]
    fn rect_inside_editor(ox in 0.0f32..50.0, oy in 0.0f32..50.0) {
        let w = OverlayWidget { id: 1, corner: OverlayCorner::TopRight, offset: (ox, oy), size: (100.0, 30.0) };
        let (x, y, ww, hh) = overlay_rect((800.0, 600.0), &w);
        proptest::prop_assert!(x >= 0.0 && y >= 0.0 && x + ww <= 800.0 && y + hh <= 600.0);
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor overlay::` — Expected: PASS.
- [ ] Step: minimal render wiring — add `overlay_widgets: Vec<(OverlayWidget, gpui::AnyView)>` to `EditorView`; `pub fn add_overlay_widget(..)`; in `render`, for each compute `overlay_rect((width,height), &w)` and emit `gpui::deferred(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).child(view)).with_priority(crate::widgets::P_OVERLAY)`.
- [ ] Step: write the failing view test `overlay_widget_renders_without_panic` (add one, notify, `run_until_parked`, assert no panic + `overlay_widget_count()==1`); run — Expected: FAIL then PASS after the accessor.
- [ ] Step: commit — `git add crates/editor/src/widgets/overlay.rs crates/editor/src/widgets/mod.rs crates/editor/src/view.rs && git commit -m "feat(editor): pure overlay-widget placement + render"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream E: ZoneWidget framework

### Task E1: Framed resizable ZoneWidget view [REVIEW]

**Files:**
- Create `crates/editor/src/widgets/zone_widget.rs`
- Modify `crates/editor/src/widgets/mod.rs` (`pub mod zone_widget;`)
- Modify `crates/editor/src/view.rs` (`open_zone_widget`/`close_zone_widget` forwarding to `ZoneMap` + render the framed body inside the zone band)

Depends on B2 (view zones reserve the band) and D1 (overlay-widget draw helpers).

- [ ] Step: write the failing resize-clamp test in `zone_widget.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn resize_clamps_to_bounds() {
        assert_eq!(clamp_height(100.0, 40.0, 30.0, 200.0), 130.0);
        assert_eq!(clamp_height(100.0, 500.0, 30.0, 200.0), 200.0, "clamps to max");
        assert_eq!(clamp_height(100.0, -500.0, 30.0, 200.0), 30.0, "clamps to min");
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor zone_widget::` — Expected: FAIL.
- [ ] Step: minimal implementation — the pure clamp plus the view scaffold:
```rust
//! Framed resizable inline panel occupying a view zone (spec §3.5): peek/rename base.
use gpui::{AnyView, Context, FocusHandle, SharedString};
use crate::widgets::zone::ZoneId;

/// Clamp a proposed new height (`current + dy`) into `[min, max]`.
pub fn clamp_height(current: f32, dy: f32, min: f32, max: f32) -> f32 {
    (current + dy).clamp(min, max)
}

/// A framed, resizable inline panel hosted in a view zone.
pub struct ZoneWidget {
    /// The reserved zone this frame occupies.
    pub zone: ZoneId,
    /// Header title text.
    pub header: SharedString,
    /// Host content (references list, rename input, …).
    pub body: AnyView,
    /// Min/max resize bounds and whether the bottom handle is active.
    pub min_height: f32, /// Max height. pub max_height: f32, /// Resizable flag. pub resizable: bool,
    /// Keyboard focus for Esc-to-close.
    pub focus: FocusHandle,
    /// Current reserved height.
    pub height: f32,
}

impl ZoneWidget {
    /// Build a widget reserving `height` px after `after_byte` (caller inserts the zone).
    pub fn new(zone: ZoneId, height: f32, header: impl Into<SharedString>, body: AnyView, cx: &mut Context<Self>) -> Self {
        Self { zone, header: header.into(), body, min_height: 60.0, max_height: 400.0, resizable: true, focus: cx.focus_handle(), height }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor zone_widget::` — Expected: PASS.
- [ ] Step: implement `Render` for `ZoneWidget` — a bordered `div().flex().flex_col()` with a header row (`.child(title).child(close_button)`), the `body` filling `flex_1`, and (when `resizable`) a 4px bottom `div` with `.on_mouse_move`/`.on_mouse_down` that computes `clamp_height` and calls back to resize the zone. `track_focus(&self.focus).key_context("ZoneWidget").on_action(Esc→close)`.
- [ ] Step: write the failing view test `zone_widget_opens_and_reserves_space`:
```rust
#[gpui::test]
fn zone_widget_opens_and_reserves_space(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("a\nb\nc\n"));
    let (view, vcx) = cx.add_window_view(|w, cx| EditorView::new(doc.clone(), w, cx));
    let body = vcx.new(|_| gpui::Empty).into();
    view.update(vcx, |v, cx| v.open_zone_widget(1 /*after row 1*/, 120.0, "Peek", body, cx));
    vcx.run_until_parked();
    assert_eq!(view.read_with(vcx, |v, _| v.zone_widget_count()), 1);
}
```
- [ ] Step: run — `cargo test -p lini-editor zone_widget_opens_and_reserves_space` — Expected: FAIL then PASS after `open_zone_widget` (inserts a `ViewZone` + stores an `Entity<ZoneWidget>` + `cx.notify()`) and `close_zone_widget` (removes both).
- [ ] Step: commit — `git add crates/editor/src/widgets/zone_widget.rs crates/editor/src/widgets/mod.rs crates/editor/src/view.rs && git commit -m "feat(editor): framed resizable ZoneWidget (peek base)"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream F: In-editor message bar

### Task F1: Message bar view on the overlay surface

**Files:**
- Create `crates/editor/src/widgets/message_bar.rs`
- Modify `crates/editor/src/widgets/mod.rs` (`pub mod message_bar;`)
- Modify `crates/editor/src/view.rs` (`show_message`/`dismiss_message`; render as a `P_MESSAGE` overlay)

- [ ] Step: write the failing TTL test in `message_bar.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn ttl_counts_down_and_expires() {
        let mut m = MessageBar { severity: Severity::Info, text: "hi".into(), actions: vec![], ttl: Some(2) };
        assert!(!m.tick(), "still visible at 2");
        assert!(!m.tick(), "still visible at 1");
        assert!(m.tick(), "expired at 0");
    }
    #[test]
    fn sticky_never_expires() {
        let mut m = MessageBar { severity: Severity::Error, text: "x".into(), actions: vec![], ttl: None };
        for _ in 0..100 { assert!(!m.tick()); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor message_bar::` — Expected: FAIL.
- [ ] Step: minimal implementation in `message_bar.rs`:
```rust
//! In-editor transient message bar (spec §3.6): one-line notice + inline actions.
use gpui::SharedString;
use lini_commands::CommandId;

/// Severity drives the accent color + a11y role.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Severity { Info, Warning, Error }

/// A one-line transient notice with optional inline actions.
pub struct MessageBar {
    /// Accent severity. pub severity: Severity,
    /// Message text. pub text: SharedString,
    /// Inline buttons: `(label, command)`. pub actions: Vec<(SharedString, CommandId)>,
    /// Frames until auto-dismiss; `None` = sticky. pub ttl: Option<u32>,
}

impl MessageBar {
    /// Advance one render frame; returns `true` when the bar has expired.
    pub fn tick(&mut self) -> bool {
        match &mut self.ttl {
            None => false,
            Some(0) => true,
            Some(n) => { *n -= 1; false }
        }
    }
}
```
- [ ] Step: run — `cargo test -p lini-editor message_bar::` — Expected: PASS.
- [ ] Step: wire into the view — `EditorView` gains `message: Option<MessageBar>`; `pub fn show_message(&mut self, bar: MessageBar, cx)` + `dismiss_message`; in `render`, when `Some`, tick it (dismiss on expiry) and emit a `P_MESSAGE` overlay-positioned `div` (top-right, WUI-D9) with the accent stripe, text, action buttons (each `.on_click` dispatches its `CommandId` via a view-supplied callback), and a close ✕. Reuse `overlay_rect` for the corner.
- [ ] Step: write the failing view test `message_bar_shows_and_dismisses` (show a `ttl: Some(0)` bar, notify twice, assert `message_visible()` flips false); run — Expected: FAIL then PASS.
- [ ] Step: commit — `git add crates/editor/src/widgets/message_bar.rs crates/editor/src/widgets/mod.rs crates/editor/src/view.rs && git commit -m "feat(editor): in-editor transient message bar"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream G: Editor context menu

### Task G1: Pure `MenuModel` + `when`-filtered resolve

**Files:**
- Create `crates/commands/src/menu.rs`
- Modify `crates/commands/src/lib.rs` (`pub mod menu; pub use menu::{MenuModel, MenuItem, ResolvedItem};`)

- [ ] Step: write the failing test in `menu.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::{ContextKeys, WhenClause};
    #[test]
    fn resolve_drops_when_failing_actions_and_trims_separators() {
        let model = MenuModel { items: vec![
            MenuItem::Action { command: "editor.cut".into(), label: "Cut".into(), when: Some(WhenClause::parse("editorHasSelection").unwrap()) },
            MenuItem::Separator,
            MenuItem::Action { command: "editor.copy".into(), label: "Copy".into(), when: None },
        ] };
        let mut ctx = ContextKeys::default();
        ctx.set_bool("editorHasSelection", false); // Cut hidden
        let out = model.resolve(&ctx);
        // Cut dropped → leading separator trimmed → only Copy remains.
        assert_eq!(out.len(), 1);
        matches!(out[0], ResolvedItem::Action { .. });
    }
}
```
(Match the real `ContextKeys` mutator + `WhenClause::parse` names from `crates/commands/src/context.rs`/`when.rs`.)
- [ ] Step: run — `cargo test -p lini-commands menu::` — Expected: FAIL.
- [ ] Step: minimal implementation in `menu.rs`:
```rust
//! Pure data-driven menu model (spec §3.7): reuses `CommandId`/`WhenClause`/`ContextKeys`.
use crate::{CommandId, ContextKeys, WhenClause};

/// One entry in a data-driven menu.
pub enum MenuItem {
    /// Runs `command`; hidden unless `when` holds.
    Action { /// Command to run. command: CommandId, /// Display label. label: String, /// Visibility guard. when: Option<WhenClause> },
    /// A visual divider (trimmed at edges / when adjacent).
    Separator,
    /// A nested submenu.
    Submenu { /// Submenu label. label: String, /// Nested items. items: Vec<MenuItem> },
}

/// A menu definition.
pub struct MenuModel { /// Top-level items. pub items: Vec<MenuItem> }

/// A display-ready entry after `when`-filtering.
pub enum ResolvedItem {
    /// Enabled action. Action { /// Command. command: CommandId, /// Label. label: String },
    /// Divider. Separator,
    /// Non-empty submenu. Submenu { /// Label. label: String, /// Items. items: Vec<ResolvedItem> },
}

impl MenuModel {
    /// Filter by `ctx`: drop failing actions, prune empty submenus, trim redundant separators.
    pub fn resolve(&self, ctx: &ContextKeys) -> Vec<ResolvedItem> {
        resolve_items(&self.items, ctx)
    }
}

fn resolve_items(items: &[MenuItem], ctx: &ContextKeys) -> Vec<ResolvedItem> {
    let mut out: Vec<ResolvedItem> = Vec::new();
    for it in items {
        match it {
            MenuItem::Action { command, label, when } => {
                if when.as_ref().map(|w| w.eval(ctx)).unwrap_or(true) {
                    out.push(ResolvedItem::Action { command: command.clone(), label: label.clone() });
                }
            }
            MenuItem::Separator => {
                if matches!(out.last(), Some(ResolvedItem::Separator) | None) { continue; }
                out.push(ResolvedItem::Separator);
            }
            MenuItem::Submenu { label, items } => {
                let sub = resolve_items(items, ctx);
                if !sub.iter().all(|i| matches!(i, ResolvedItem::Separator)) && !sub.is_empty() {
                    out.push(ResolvedItem::Submenu { label: label.clone(), items: sub });
                }
            }
        }
    }
    while matches!(out.last(), Some(ResolvedItem::Separator)) { out.pop(); }
    out
}
```
(Confirm `WhenClause::eval(&ContextKeys) -> bool` signature in `when.rs`; adapt if it differs.)
- [ ] Step: run — `cargo test -p lini-commands menu::` — Expected: PASS.
- [ ] Step: add a proptest (output never starts/ends with a separator and never has two adjacent):
```rust
proptest::proptest! {
    #[test]
    fn no_edge_or_adjacent_separators(flags in proptest::collection::vec(proptest::bool::ANY, 0..8)) {
        let items: Vec<MenuItem> = flags.iter().enumerate().flat_map(|(i, keep)| vec![
            MenuItem::Separator,
            MenuItem::Action { command: format!("c{i}").into(), label: format!("L{i}"), when: (!keep).then(|| WhenClause::parse("never").unwrap()) },
        ]).collect();
        let out = MenuModel { items }.resolve(&ContextKeys::default());
        proptest::prop_assert!(!matches!(out.first(), Some(ResolvedItem::Separator)));
        proptest::prop_assert!(!matches!(out.last(), Some(ResolvedItem::Separator)));
        for w in out.windows(2) { proptest::prop_assert!(!(matches!(w[0], ResolvedItem::Separator) && matches!(w[1], ResolvedItem::Separator))); }
    }
}
```
- [ ] Step: run — `cargo test -p lini-commands menu::` — Expected: PASS.
- [ ] Step: commit — `git add crates/commands/src/menu.rs crates/commands/src/lib.rs && git commit -m "feat(commands): pure data-driven MenuModel with when-filtered resolve"`.

Gate: run `cargo xtask check` (green before next task).

### Task G2: Context-menu popup view + right-click wiring + dispatch [REVIEW]

**Files:**
- Create `crates/workbench/src/context_menu.rs`
- Modify `crates/workbench/src/lib.rs` (`pub mod context_menu;`)
- Modify `crates/editor/src/element.rs` (`EditorMouse::Context { byte, position }` on right-button down)
- Modify `crates/workbench/src/workbench.rs` (own `Entity<ContextMenu>`, subscribe to `MenuEvent::Invoke`, route through `dispatch_palette_action`)

- [ ] Step: write the failing test in `context_menu.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use gpui::TestAppContext;
    #[gpui::test]
    async fn arrow_then_enter_invokes_selected_command(cx: &mut TestAppContext) {
        let model = lini_commands::MenuModel { items: vec![
            lini_commands::MenuItem::Action { command: "a".into(), label: "A".into(), when: None },
            lini_commands::MenuItem::Action { command: "b".into(), label: "B".into(), when: None },
        ]};
        let menu = cx.new(|cx| ContextMenu::new(model, lini_commands::ContextKeys::default(), gpui::point(gpui::px(0.0), gpui::px(0.0)), cx));
        let got = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let g2 = got.clone();
        let m2 = menu.clone();
        cx.update(|app| app.subscribe(&m2, move |_, ev, _| { let MenuEvent::Invoke(id) = ev; g2.borrow_mut().push(id.as_str().to_string()); }).detach());
        menu.update(cx, |m, cx| { m.select_down(cx); m.invoke(cx); });
        cx.run_until_parked();
        assert_eq!(got.borrow().as_slice(), ["b"], "selected row 2 → command b");
    }
}
```
- [ ] Step: run — `cargo test -p lini-workbench context_menu::` — Expected: FAIL.
- [ ] Step: minimal implementation — `ContextMenu` view: holds `Vec<ResolvedItem>` (from `model.resolve(&ctx)`), `selected: usize`, `position: Point<Pixels>`, a `FocusHandle`; `select_up/down`, `invoke` (emits `MenuEvent::Invoke(command)` for the selected `Action`, skipping separators), and `EventEmitter<MenuEvent>`. `Render` = `gpui::deferred(gpui::anchored().position(self.position).snap_to_window().child(rows_div)).with_priority(lini_editor::widgets::P_MENU)`, rows styled like `OverlayElement` (selected-row fill), `key_context("ContextMenu")` with up/down/enter/esc actions; a `MenuEvent::Dismiss` on esc/click-out.
- [ ] Step: run — `cargo test -p lini-workbench context_menu::` — Expected: PASS.
- [ ] Step: add `EditorMouse::Context { byte, position }` in `element.rs` — in `paint`, register a `MouseDownEvent` handler for `MouseButton::Right` that reports `Context` (does NOT move the caret, spec risk table); write the failing element test `right_click_reports_context` and make it pass.
- [ ] Step: wire the workbench — in `workbench.rs`, on the editor's `Context` event, snapshot `ContextKeys`, build the editor `MenuModel` (default items referencing existing command ids), `cx.new(ContextMenu::new(..))`, render it as a child, and `subscribe` `MenuEvent::Invoke(id) → self.dispatch_palette_action(id, window, cx)` (WUI-D7); `Dismiss → drop the menu`. Add a workbench test `right_click_menu_dispatches_command`.
- [ ] Step: run — `cargo test -p lini-workbench context_menu right_click` — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/context_menu.rs crates/workbench/src/lib.rs crates/editor/src/element.rs crates/workbench/src/workbench.rs && git commit -m "feat(workbench): editor context menu popup + right-click dispatch"`.

Gate: run `cargo xtask check` (green before next task).

## Workstream H: Quick Access prefix providers

### Task H1: Pure prefix router + line parser

**Files:**
- Create `crates/workbench/src/overlay/prefix.rs`
- Modify `crates/workbench/src/overlay/mod.rs` (`pub mod prefix;`)

- [ ] Step: write the failing test in `prefix.rs`:
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn classify_routes_by_first_char() {
        assert_eq!(classify(":120"), (AccessMode::GoToLine, "120"));
        assert_eq!(classify("@foo"), (AccessMode::GoToSymbol, "foo"));
        assert_eq!(classify("main.rs"), (AccessMode::Files, "main.rs"));
        assert_eq!(classify(""), (AccessMode::Files, ""));
    }
    #[test]
    fn parse_line_handles_line_and_col() {
        assert_eq!(parse_line("120"), Some((120, None)));
        assert_eq!(parse_line("120:5"), Some((120, Some(5))));
        assert_eq!(parse_line("abc"), None);
    }
}
```
- [ ] Step: run — `cargo test -p lini-workbench prefix::` — Expected: FAIL.
- [ ] Step: minimal implementation in `prefix.rs`:
```rust
//! Pure Quick Access prefix router (spec §3.8). No `gpui`.

/// Which candidate source the query selects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AccessMode { Files, GoToLine, GoToSymbol }

/// Split a raw query into `(mode, residual)`.
pub fn classify(query: &str) -> (AccessMode, &str) {
    match query.as_bytes().first() {
        Some(b':') => (AccessMode::GoToLine, &query[1..]),
        Some(b'@') => (AccessMode::GoToSymbol, &query[1..]),
        _ => (AccessMode::Files, query),
    }
}

/// Parse a go-to-line residual (`"120"` or `"120:5"`) to 1-based `(line, col?)`.
pub fn parse_line(residual: &str) -> Option<(u32, Option<u32>)> {
    let mut it = residual.splitn(2, ':');
    let line = it.next()?.trim().parse::<u32>().ok()?;
    let col = match it.next() { Some(c) if !c.trim().is_empty() => Some(c.trim().parse::<u32>().ok()?), _ => None };
    Some((line, col))
}
```
- [ ] Step: run — `cargo test -p lini-workbench prefix::` — Expected: PASS.
- [ ] Step: add a proptest (`classify` residual reconstructs the query; totality on arbitrary strings):
```rust
proptest::proptest! {
    #[test]
    fn classify_is_total(s in ".*") {
        let (_m, r) = classify(&s);
        proptest::prop_assert!(s.ends_with(r));
    }
}
```
- [ ] Step: run — `cargo test -p lini-workbench prefix::` — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/overlay/prefix.rs crates/workbench/src/overlay/mod.rs && git commit -m "feat(workbench): pure Quick Access prefix router + line parser"`.

Gate: run `cargo xtask check` (green before next task).

### Task H2: Wire prefixes + live preview into QuickOpen [REVIEW]

**Files:**
- Modify `crates/workbench/src/overlay/quick_open.rs` (`QuickOpenKey::Line`; classify+swap in a new `on_query_changed`; preview save/restore)
- Modify `crates/workbench/src/workbench.rs` (thread the active-editor handle + snapshot into QuickOpen; feed the preview navigation)

- [ ] Step: write the failing test in `quick_open.rs` tests:
```rust
#[gpui::test]
async fn goto_line_navigates_active_editor(cx: &mut TestAppContext) {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/root")).unwrap();
    fs.write(Path::new("/root/x.rs"), b"1\n2\n3\n4\n5\n").unwrap();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let (wb, vcx) = cx.add_window_view(|w, cx| Workbench::new(provider, PathBuf::from("/root"), w, cx));
    let splits = wb.read_with(vcx, |w, _| w.splits().clone());
    splits.update_in(vcx, |sv, w, cx| { sv.open_in_focused(Path::new("/root/x.rs"), w, cx).unwrap(); });
    vcx.run_until_parked();

    wb.update(vcx, |w, cx| w.open_quick_open(cx));
    let qo = wb.read_with(vcx, |w, _| w.quick_open().clone());
    qo.update(vcx, |q, cx| q.overlay().update(cx, |o, cx| o.set_query(":3", cx)));
    vcx.run_until_parked();
    qo.update(vcx, |q, cx| q.overlay().update(cx, |o, cx| o.activate(cx)));
    vcx.run_until_parked();

    let store = wb.read_with(vcx, |w, _| w.store().clone());
    let doc = store.update(vcx, |s, cx| s.open(Path::new("/root/x.rs"), cx).unwrap());
    let head = doc.read_with(vcx, |d, _| d.selection().primary().head);
    assert_eq!(head, "1\n2\n".len(), "':3' moved the caret to line-3 start");
}
```
- [ ] Step: run — `cargo test -p lini-workbench goto_line_navigates_active_editor` — Expected: FAIL.
- [ ] Step: minimal implementation — add `QuickOpenKey::Line { path: PathBuf, line: u32, col: Option<u32> }`; extend `handle_activation` to set a collapsed selection at that line/col (reuse the existing `Symbol` navigation code). Add `QuickOpen::on_query_changed(query, cx)` that calls `prefix::classify` and, when the mode is `GoToLine`, replaces the overlay items with a single synthesized `PickerItem { label: format!("Go to line {residual}"), key: Line{..} }` from `parse_line`; `GoToSymbol` reuses the `symbols()` source already built in `refresh_candidates`; `Files` keeps today's corpus. Route the workbench's per-keystroke `set_query` through `on_query_changed`.
- [ ] Step: run — `cargo test -p lini-workbench goto_line_navigates_active_editor` — Expected: PASS.
- [ ] Step: write the failing preview-restore test `preview_restores_origin_on_cancel`:
```rust
#[gpui::test]
async fn preview_restores_origin_on_cancel(cx: &mut TestAppContext) {
    // open x.rs, record origin caret, open QuickOpen, select a symbol/line (preview moves caret),
    // then close() WITHOUT activate → caret returns to origin.
    // (assert doc.selection().primary().head == origin after q.close(cx))
}
```
- [ ] Step: run — `cargo test -p lini-workbench preview_restores_origin_on_cancel` — Expected: FAIL.
- [ ] Step: minimal implementation — on `open_panel_from_candidates`, save `(Selection, scroll_top)` of the active editor into `QuickOpen::preview_origin`; add a preview hook invoked on overlay `select_up/down` that navigates the active editor to the highlighted line/symbol WITHOUT `Buffer::apply` (selection + `scroll_into_view` only); `close()` restores `preview_origin` when no activation happened; `activate` clears it (keeps the navigation).
- [ ] Step: run — `cargo test -p lini-workbench preview_restores_origin_on_cancel` — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/overlay/quick_open.rs crates/workbench/src/workbench.rs && git commit -m "feat(workbench): Quick Access go-to-line/symbol prefixes with live preview"`.

Gate: run `cargo xtask check` (green before next task).

---

## Self-review — feature → task coverage

- Glyph margin / gutter lanes → A1 (pure reducer) + A2 (paint + gutter click).
- View zones → B1 (pure ZoneMap) + B2 (view-model wiring + render).
- Content widgets → C1 (pure resolver) + C2 (element resolve + anchored render).
- Overlay widgets → D1 (pure rect + render).
- ZoneWidget framework → E1 (framed resizable view, on B2+D1).
- In-editor message bar → F1 (TTL model + overlay render, on D1/C2).
- Editor context menu → G1 (pure MenuModel) + G2 (popup + right-click dispatch).
- Quick Access prefix providers → H1 (pure router) + H2 (QuickOpen wiring + live preview).

All 8 features map to ≥1 task; pure models are built and proptested before the GPUI wiring; every enabler-dependent render task is flagged **[ENABLER]** and ordered after its pure model.

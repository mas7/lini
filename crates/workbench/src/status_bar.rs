//! `status_bar` — the workbench status-bar model + element (Phase 6, spec §3.5).
//!
//! `StatusModel` is the GPU-free data behind the bar: the cursor `line:col`, the active
//! language label, and the ordered set of host-contributed items (`set-status-item`, §3.3).
//! It is pure so it is unit-testable headlessly; `StatusBarElement` (Task C2) renders it.

use gpui::{
    App, Bounds, Element, Font, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId,
    Pixels, ShapedLine, Style, TextAlign, TextRun, Window,
};
use lini_core::Point;

/// A single host-contributed status-bar item: a stable `id` plus its current `text`.
///
/// Items render right-of the built-in cursor/language segments, in first-insertion order.
/// Re-setting an existing `id` updates its `text` in place (no reorder) — so a live counter
/// (the `word-count` example) does not jitter as it updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    /// Stable contribution id (e.g. `"word-count.count"`); unique within the bar.
    pub id: String,
    /// The text the guest set via `set-status-item`.
    pub text: String,
}

/// The status-bar model: cursor position, active language, contributed items.
#[derive(Debug, Clone, Default)]
pub struct StatusModel {
    /// 1-based cursor line (`Point.row + 1`); `None` when no editor is focused.
    line: Option<u32>,
    /// 1-based cursor column (`Point.col + 1`); `None` when no editor is focused.
    col: Option<u32>,
    /// Active language label (e.g. `"Rust"`), or `None` for plain text / no editor.
    language: Option<String>,
    /// Host-contributed items, in first-insertion order, deduped by `id`.
    items: Vec<StatusItem>,
}

impl StatusModel {
    /// An empty model: no cursor, no language, no items.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the cursor from a 0-based `Point`, converting to the 1-based `line:col` shown.
    pub fn set_cursor(&mut self, head: Point) {
        self.line = Some(head.row.saturating_add(1) as u32);
        self.col = Some(head.col.saturating_add(1) as u32);
    }

    /// Clear the cursor (no editor focused).
    pub fn clear_cursor(&mut self) {
        self.line = None;
        self.col = None;
    }

    /// Set the active-language label (`None` ⇒ plain text / hidden).
    pub fn set_language(&mut self, language: Option<String>) {
        self.language = language;
    }

    /// The rendered cursor segment, e.g. `"Ln 12, Col 4"`, or `None` when no editor is focused.
    pub fn cursor_text(&self) -> Option<String> {
        match (self.line, self.col) {
            (Some(l), Some(c)) => Some(format!("Ln {l}, Col {c}")),
            _ => None,
        }
    }

    /// The active-language label, if any.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    /// Insert or update a contributed item (the `set-status-item` sink). A new `id` is
    /// appended; an existing `id` updates its `text` in place without reordering.
    pub fn set_item(&mut self, id: impl Into<String>, text: impl Into<String>) {
        let id = id.into();
        let text = text.into();
        if let Some(existing) = self.items.iter_mut().find(|it| it.id == id) {
            existing.text = text;
        } else {
            self.items.push(StatusItem { id, text });
        }
    }

    /// Remove a contributed item by id (e.g. when a guest deactivates); no-op if absent.
    pub fn remove_item(&mut self, id: &str) {
        self.items.retain(|it| it.id != id);
    }

    /// The contributed items in render order (first-insertion).
    pub fn items(&self) -> &[StatusItem] {
        &self.items
    }
}

// ── Chrome color/metric constants ───────────────────────────────────────────────
//
// The status bar is IDE chrome (not syntax-highlighted content), so colors are named chrome consts
// — not theme lookups, mirroring `ExplorerElement`. A future theme-wiring pass can replace these
// without touching layout/paint logic.

/// Foreground color for status-bar text (light grey, readable on a dark background).
const STATUS_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.78,
    a: 1.0,
};

/// Font size of the status-bar text, in logical px.
const STATUS_FONT_PX: f32 = 12.0;

/// Horizontal gap painted between adjacent segments, in logical px.
const SEGMENT_GAP_PX: f32 = 16.0;

// ── StatusPrepaint ──────────────────────────────────────────────────────────────

/// Per-frame state produced by `prepaint`: the shaped segment lines, in render order.
pub struct StatusPrepaint {
    /// Shaped text lines, one per segment, painted left-to-right in `paint`.
    shaped: Vec<ShapedLine>,
}

// ── StatusBarElement ────────────────────────────────────────────────────────────

/// A non-virtualizing GPUI `Element` rendering a [`StatusModel`] left-to-right.
///
/// Mirrors `ExplorerElement`'s identity-less, shape-in-`prepaint`/draw-in-`paint` model
/// (`id() -> None`, `source_location() -> None`); durable state lives in the view's model. The
/// item count is bounded, so every segment is shaped each frame — O(visible) trivially, no
/// virtualization needed. Reports `a11y_role() = Group` so the status bar is an a11y landmark.
pub struct StatusBarElement {
    /// The status model to render, shared from the view via a cheap `Rc` clone.
    model: std::rc::Rc<StatusModel>,
}

impl StatusBarElement {
    /// Build an element over the shared status model.
    pub fn new(model: std::rc::Rc<StatusModel>) -> Self {
        Self { model }
    }

    /// The ordered text segments: cursor (if any), language (if any), then contributed items.
    pub fn segments(model: &StatusModel) -> Vec<String> {
        let mut segs = Vec::new();
        if let Some(c) = model.cursor_text() {
            segs.push(c);
        }
        if let Some(l) = model.language() {
            segs.push(l.to_string());
        }
        for it in model.items() {
            segs.push(it.text.clone());
        }
        segs
    }

    /// The font used by the status bar (system default; monospace bundling is a later task).
    fn font() -> Font {
        Font::default()
    }
}

impl IntoElement for StatusBarElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for StatusBarElement {
    type RequestLayoutState = ();
    type PrepaintState = StatusPrepaint;

    /// Durable state lives in the view's model, so the element is identity-less (mirrors Zed).
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location: the element is constructed by the view, not a `div!` site.
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    /// The status bar is an a11y landmark group (spec §3.6); v1 reports the role only.
    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        Some(gpui::accesskit::Role::Group)
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Fill the available space; the real bounds arrive in prepaint. Mirrors the explorer.
        let style = Style {
            size: gpui::Size::full(),
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let font = Self::font();
        let shaped = Self::segments(&self.model)
            .into_iter()
            .map(|seg| {
                // One `TextRun` covering the entire segment string.
                let runs = if seg.is_empty() {
                    Vec::new()
                } else {
                    vec![TextRun {
                        len: seg.len(),
                        font: font.clone(),
                        color: STATUS_FG,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }]
                };
                window.text_system().shape_line(
                    gpui::SharedString::from(seg),
                    Pixels::from(STATUS_FONT_PX),
                    &runs,
                    None,
                )
            })
            .collect();
        StatusPrepaint { shaped }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Advance a "pen" left-to-right, drawing each segment then a fixed inter-segment gap.
        let mut x = bounds.origin.x;
        let row_height = bounds.size.height;
        for line in &prepaint.shaped {
            if let Err(e) = line.paint(
                gpui::point(x, bounds.origin.y),
                row_height,
                TextAlign::Left,
                None,
                window,
                cx,
            ) {
                log_paint_error(&e);
            }
            x += line.width() + Pixels::from(SEGMENT_GAP_PX);
        }
    }
}

/// Log a segment-paint error without panicking. Takes a `Display` (gpui's `paint` returns
/// `anyhow::Error`) so this module needs no direct `anyhow` dependency. A dropped segment is
/// preferable to a crash (AGENTS.md error rule — no `unwrap`/`expect` on the draw path).
fn log_paint_error(_e: &impl std::fmt::Display) {
    lini_editor::diag::error("status bar segment paint", _e);
}

#[cfg(test)]
mod element_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use gpui::{px, size, AvailableSpace, Element, TestAppContext};
    use lini_core::Point;

    #[gpui::test]
    fn element_draws_segments_without_panic(cx: &mut TestAppContext) {
        let mut model = StatusModel::new();
        model.set_cursor(Point { row: 0, col: 0 });
        model.set_language(Some("Rust".into()));
        model.set_item("word-count.count", "3 words");

        let (_view, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        let space = size(
            AvailableSpace::Definite(px(800.0)),
            AvailableSpace::Definite(px(24.0)),
        );
        // The real request_layout → prepaint → paint path; must not panic.
        let model_rc = std::rc::Rc::new(model);
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _c| {
            StatusBarElement::new(model_rc.clone())
        });
    }

    #[test]
    fn element_reports_group_role_for_a11y() {
        // The status bar is an a11y landmark group (Task C7 asserts via the chrome roster).
        let el = StatusBarElement::new(std::rc::Rc::new(StatusModel::new()));
        assert_eq!(el.a11y_role(), Some(gpui::accesskit::Role::Group));
    }

    #[test]
    fn segments_join_built_in_then_items() {
        let mut model = StatusModel::new();
        model.set_cursor(Point { row: 4, col: 1 });
        model.set_language(Some("Markdown".into()));
        model.set_item("word-count.count", "12 words");
        assert_eq!(
            StatusBarElement::segments(&model),
            vec![
                "Ln 5, Col 2".to_string(),
                "Markdown".to_string(),
                "12 words".to_string(),
            ],
            "segments render cursor, then language, then contributed items in order"
        );
    }
}

// ── StatusBarView ────────────────────────────────────────────────────────────────

use gpui::{div, prelude::*, Context, Entity, Render};

/// Height of the status bar in logical px.
pub const STATUS_BAR_HEIGHT_PX: f32 = 24.0;

/// The status-bar view: owns the [`StatusModel`] entity and renders [`StatusBarElement`].
///
/// The workbench wires `update_cursor`/`set_language` from the focused editor's selection +
/// active document, and the host's `HostStatusBar` impl (workstream S) calls `set_item`. All
/// three write through the single `model` entity, so the rendered bar is always consistent.
pub struct StatusBarView {
    model: Entity<StatusModel>,
}

impl StatusBarView {
    /// Build a status-bar view over a fresh, empty model.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            model: cx.new(|_| StatusModel::new()),
        }
    }

    /// The backing model entity (the host sink + cursor updates share it).
    pub fn model(&self) -> &Entity<StatusModel> {
        &self.model
    }

    /// Update the cursor segment from the active editor's primary selection head (0-based).
    pub fn update_cursor(&self, head: lini_core::Point, cx: &mut Context<Self>) {
        self.model.update(cx, |m, _| m.set_cursor(head));
        cx.notify();
    }

    /// Clear the cursor (no editor focused).
    pub fn clear_cursor(&self, cx: &mut Context<Self>) {
        self.model.update(cx, |m, _| m.clear_cursor());
        cx.notify();
    }

    /// Set the active-language label.
    pub fn set_language(&self, language: Option<String>, cx: &mut Context<Self>) {
        self.model.update(cx, |m, _| m.set_language(language));
        cx.notify();
    }

    /// The host-mediated contributed-item sink (`set-status-item`, §3.3).
    pub fn set_item(&self, id: impl Into<String>, text: impl Into<String>, cx: &mut Context<Self>) {
        self.model.update(cx, |m, _| m.set_item(id, text));
        cx.notify();
    }

    /// Remove a contributed item by id.
    pub fn remove_item(&self, id: &str, cx: &mut Context<Self>) {
        self.model.update(cx, |m, _| m.remove_item(id));
        cx.notify();
    }
}

impl Render for StatusBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::a11y::ChromeSurface;
        let model = std::rc::Rc::new(self.model.read(cx).clone());
        // The status-bar container carries the AccessKit `Group` role + "Status bar" label (spec
        // §3.6 roster); `.id("status-bar")` makes the role/label builders attach. The inner
        // `StatusBarElement` also reports `Group` via `a11y_role` (complementary).
        div()
            .id("status-bar")
            .role(ChromeSurface::StatusBar.role())
            .aria_label(ChromeSurface::StatusBar.label())
            .h(Pixels::from(STATUS_BAR_HEIGHT_PX))
            .w_full()
            .px(Pixels::from(8.0))
            .child(StatusBarElement::new(model))
    }
}

#[cfg(test)]
mod view_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use gpui::TestAppContext;
    use lini_core::Point;

    #[gpui::test]
    fn view_reflects_cursor_language_and_contributed_items(cx: &mut TestAppContext) {
        let (view, vcx) = cx.add_window_view(|_w, c| StatusBarView::new(c));

        // Active editor reports a cursor at (row 7, col 2) and language Rust.
        view.update(vcx, |v, cx| {
            v.update_cursor(Point { row: 7, col: 2 }, cx);
            v.set_language(Some("Rust".into()), cx);
        });
        vcx.run_until_parked();
        view.read_with(vcx, |v, cx| {
            let m = v.model().read(cx);
            assert_eq!(m.cursor_text().as_deref(), Some("Ln 8, Col 3"));
            assert_eq!(m.language(), Some("Rust"));
        });

        // The host-mediated `set-status-item` sink writes through the same model entity.
        view.update(vcx, |v, cx| v.set_item("word-count.count", "5 words", cx));
        vcx.run_until_parked();
        view.read_with(vcx, |v, cx| {
            assert_eq!(
                v.model().read(cx).items(),
                &[StatusItem {
                    id: "word-count.count".into(),
                    text: "5 words".into()
                }]
            );
        });
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::Point;

    #[test]
    fn cursor_text_is_one_based_and_formatted() {
        let mut m = StatusModel::new();
        assert_eq!(m.cursor_text(), None, "no cursor before any editor focus");
        m.set_cursor(Point { row: 11, col: 3 });
        assert_eq!(
            m.cursor_text().as_deref(),
            Some("Ln 12, Col 4"),
            "0-based Point (11,3) must render as 1-based Ln 12, Col 4"
        );
        m.clear_cursor();
        assert_eq!(
            m.cursor_text(),
            None,
            "clearing the cursor hides the segment"
        );
    }

    #[test]
    fn set_item_appends_then_updates_in_place() {
        let mut m = StatusModel::new();
        m.set_item("word-count.count", "0 words");
        m.set_item("lsp.status", "ready");
        m.set_item("word-count.count", "42 words"); // update existing — no reorder
        assert_eq!(
            m.items(),
            &[
                StatusItem {
                    id: "word-count.count".into(),
                    text: "42 words".into()
                },
                StatusItem {
                    id: "lsp.status".into(),
                    text: "ready".into()
                },
            ],
            "an existing id updates text in place and keeps first-insertion order"
        );
        m.remove_item("lsp.status");
        assert_eq!(m.items().len(), 1, "remove_item drops the item by id");
    }

    #[test]
    fn language_label_roundtrips() {
        let mut m = StatusModel::new();
        assert_eq!(m.language(), None);
        m.set_language(Some("Rust".into()));
        assert_eq!(m.language(), Some("Rust"));
        m.set_language(None);
        assert_eq!(m.language(), None);
    }

    #[test]
    fn remove_item_is_noop_when_absent() {
        let mut m = StatusModel::new();
        m.set_item("a", "alpha");
        m.remove_item("nonexistent"); // must not panic
        assert_eq!(m.items().len(), 1, "absent id remove_item is a no-op");
        m.remove_item("a");
        assert_eq!(m.items().len(), 0, "remove_item drops the only item");
    }
}

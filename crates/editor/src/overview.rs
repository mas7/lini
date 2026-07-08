//! Overview ruler: full-document projection of decorations onto a thin strip + a custom Element.
//!
//! `overview_ticks` is the pure projection function (headless-testable; no gpui import beyond
//! `Hsla`). `OverviewRuler` is the custom GPUI `Element` that paints the tick strip and a
//! translucent viewport rectangle reflecting the current scroll position.

use crate::decorations::DecorationTable;
use lini_text::{DecorationStore, Snapshot};

/// A colored mark on the overview strip.
///
/// `y` is the vertical pixel offset within the strip (in logical pixels).
/// `height` is the height of the tick mark in logical pixels (typically 2 px).
/// `color` is the resolved `Hsla` color from the decoration's `overview` channel.
pub struct OverviewTick {
    /// Vertical pixel offset from the top of the strip.
    pub y: f32,
    /// Height of the tick mark in logical pixels.
    pub height: f32,
    /// The `Hsla` color for this tick.
    pub color: gpui::Hsla,
}

/// Project every overview-bearing decoration's start row onto `[0, strip_height)`.
///
/// For each decoration in `store` whose `DecorationStyle::overview` is `Some(color)`,
/// converts the decoration's start byte to its line row (via `snap.byte_to_point`), then
/// maps `row / line_count` onto the `[0, strip_height)` range.  Returns an empty `Vec` when
/// `line_count == 0` to avoid a division-by-zero.
pub fn overview_ticks(
    snap: &Snapshot,
    store: &DecorationStore,
    table: &DecorationTable,
    line_count: usize,
    strip_height: f32,
) -> Vec<OverviewTick> {
    if line_count == 0 {
        return Vec::new();
    }
    store
        .all()
        .iter()
        .filter_map(|d| {
            let color = table.get(d.id)?.overview?;
            let row = snap.byte_to_point(d.range.start).row;
            Some(OverviewTick {
                y: (row as f32 / line_count as f32) * strip_height,
                height: 2.0,
                color,
            })
        })
        .collect()
}

/// Width of the overview ruler strip in logical pixels.
///
/// A named constant so all layout math references a single source of truth (AGENTS.md "No magic
/// values" rule). 12 px is the VS Code default for the overview ruler column.
pub(crate) const RULER_WIDTH_PX: f32 = 12.0;

/// Translucent color for the viewport indicator rectangle (shows the currently-visible region).
///
/// A dim white-on-dark tint so the indicator is visible without overwhelming the tick marks.
const VIEWPORT_COLOR: gpui::Hsla = gpui::Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.08,
};

/// Background color of the overview ruler strip itself.
///
/// A very dark translucent band to distinguish the ruler from the editor content.
const STRIP_BG_COLOR: gpui::Hsla = gpui::Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.25,
};

/// Per-frame prepaint state for `OverviewRuler`.
///
/// The tick list is computed in `prepaint` (reads the document snapshot + decoration store)
/// and consumed in `paint` (draw quads). The viewport fraction pair `(vp_top, vp_height)` is
/// also stored here so `paint` can draw the indicator without repeating the math.
pub struct OverviewPrepaint {
    /// The computed tick marks for this frame.
    ticks: Vec<OverviewTick>,
    /// Top of the viewport indicator in logical pixels (within the strip).
    vp_top: f32,
    /// Height of the viewport indicator in logical pixels (within the strip).
    vp_height: f32,
}

/// Custom GPUI `Element` that renders the overview ruler: a thin fixed-width strip on the right
/// edge of the editor, showing colored tick marks at decoration rows and a translucent rectangle
/// indicating the currently-visible scroll region.
///
/// `prepaint` computes the ticks and viewport indicator from the `Document`'s snapshot and
/// the `DecorationTable`.  `paint` issues the quad draw calls. No durable state lives here —
/// all per-frame state flows through `OverviewPrepaint`.
pub struct OverviewRuler {
    /// The document to read decorations and line count from.
    document: gpui::Entity<crate::Document>,
    /// Per-view decoration style table (maps `DecorationId` → `DecorationStyle`).
    table: DecorationTable,
    /// Current scroll offset in fractional lines (mirrors `EditorView::scroll.top_lines`).
    scroll_top_lines: f32,
    /// Current rows-in-view (mirrors `EditorView::viewport_rows`).
    viewport_rows: f32,
}

impl OverviewRuler {
    /// Construct an `OverviewRuler` element for the given `document`.
    ///
    /// `table` is the view's decoration style table, passed by value each frame (cheap: it is a
    /// thin `HashMap` wrapper that only grows when decorations are registered).
    /// `scroll_top_lines` and `viewport_rows` mirror the view's ephemeral scroll state so the
    /// viewport indicator rectangle reflects the current position.
    pub fn new(
        document: gpui::Entity<crate::Document>,
        table: DecorationTable,
        scroll_top_lines: f32,
        viewport_rows: f32,
    ) -> Self {
        Self {
            document,
            table,
            scroll_top_lines,
            viewport_rows,
        }
    }
}

impl gpui::IntoElement for OverviewRuler {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for OverviewRuler {
    type RequestLayoutState = ();
    type PrepaintState = OverviewPrepaint;

    /// No element id — all durable state lives in the `Document` entity.
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location (the element is constructed by the view, not a macro site).
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        // Fixed-width strip; height fills the parent (the flex-row container is full-height).
        // `flex_shrink: 0.0` prevents the ruler from collapsing when the editor content expands.
        let style = gpui::Style {
            size: gpui::Size {
                width: gpui::Length::Definite(gpui::DefiniteLength::Absolute(
                    gpui::AbsoluteLength::Pixels(gpui::Pixels::from(RULER_WIDTH_PX)),
                )),
                height: gpui::Length::Definite(gpui::DefiniteLength::Fraction(1.0)),
            },
            flex_shrink: 0.0,
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request: &mut Self::RequestLayoutState,
        _window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let doc = self.document.read(cx);
        let snap = doc.snapshot();
        let store = doc.decorations();
        let line_count = snap.len_lines();
        let strip_height = f32::from(bounds.size.height);

        let ticks = overview_ticks(&snap, store, &self.table, line_count, strip_height);

        // Viewport indicator: map [scroll_top_lines, scroll_top_lines + viewport_rows] onto
        // [0, strip_height).  Clamp to [0, strip_height] so the indicator never escapes the strip.
        let (vp_top, vp_height) = if line_count == 0 {
            (0.0, strip_height)
        } else {
            let top_frac = self.scroll_top_lines / line_count as f32;
            let bot_frac = (self.scroll_top_lines + self.viewport_rows) / line_count as f32;
            let top = (top_frac * strip_height).clamp(0.0, strip_height);
            let bot = (bot_frac * strip_height).clamp(0.0, strip_height);
            (top, (bot - top).max(0.0))
        };

        OverviewPrepaint {
            ticks,
            vp_top,
            vp_height,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) {
        // 1. Draw the strip background.
        window.paint_quad(gpui::fill(bounds, STRIP_BG_COLOR));

        // 2. Draw each tick mark as a full-width quad at its projected y position.
        for tick in &prepaint.ticks {
            let origin =
                bounds.origin + gpui::point(gpui::Pixels::ZERO, gpui::Pixels::from(tick.y));
            let q = gpui::Bounds {
                origin,
                size: gpui::size(bounds.size.width, gpui::Pixels::from(tick.height)),
            };
            window.paint_quad(gpui::fill(q, tick.color));
        }

        // 3. Draw the viewport indicator rectangle on top of the ticks.
        let vp_origin =
            bounds.origin + gpui::point(gpui::Pixels::ZERO, gpui::Pixels::from(prepaint.vp_top));
        let vp_q = gpui::Bounds {
            origin: vp_origin,
            size: gpui::size(bounds.size.width, gpui::Pixels::from(prepaint.vp_height)),
        };
        window.paint_quad(gpui::fill(vp_q, VIEWPORT_COLOR));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use gpui::AppContext as _;
    use lini_core::{Bias, DecorationId};
    use lini_text::{Buffer, Decoration, DecorationStore};

    use crate::decorations::{DecorationStyle, DecorationTable};

    #[test]
    fn ticks_project_rows_onto_strip() {
        let _snap = Buffer::new(&"x\n".repeat(100)).snapshot();
        let mut store = DecorationStore::default();
        store.insert(Decoration {
            id: DecorationId(1),
            range: 100..101, // ~row 50
            start_bias: Bias::Right,
            end_bias: Bias::Left,
            collapse: false,
        });
        let mut table = DecorationTable::default();
        table.set(
            DecorationId(1),
            DecorationStyle {
                overview: Some(gpui::hsla(0.0, 0.8, 0.5, 1.0)),
                ..Default::default()
            },
        );
        let ticks = overview_ticks(&_snap, &store, &table, 100, 200.0);
        assert_eq!(ticks.len(), 1);
        assert!(
            (ticks[0].y - 100.0).abs() < 5.0,
            "row 50/100 maps to ~mid strip"
        );
    }

    #[test]
    fn ticks_empty_when_line_count_zero() {
        let snap = Buffer::new("").snapshot();
        let store = DecorationStore::default();
        let table = DecorationTable::default();
        let ticks = overview_ticks(&snap, &store, &table, 0, 200.0);
        assert!(ticks.is_empty(), "zero line_count must return empty ticks");
    }

    #[test]
    fn ticks_skips_decorations_without_overview_color() {
        let snap = Buffer::new("hello\nworld\n").snapshot();
        let mut store = DecorationStore::default();
        store.insert(Decoration {
            id: DecorationId(2),
            range: 0..5,
            start_bias: Bias::Right,
            end_bias: Bias::Left,
            collapse: false,
        });
        // No overview color — only a background color.
        let mut table = DecorationTable::default();
        table.set(
            DecorationId(2),
            DecorationStyle {
                background: Some(gpui::hsla(0.5, 0.5, 0.5, 0.5)),
                overview: None,
                minimap: None,
            },
        );
        let ticks = overview_ticks(&snap, &store, &table, 2, 100.0);
        assert!(
            ticks.is_empty(),
            "decoration without overview color must not produce a tick"
        );
    }

    #[gpui::test]
    fn overview_ruler_draws_without_panic(cx: &mut gpui::TestAppContext) {
        use crate::Document;
        // Build a 3-line document with one overview-decorated range.
        let doc = cx.new(|_cx| {
            let mut d = Document::from_str("aaa\nbbb\nccc");
            d.add_decoration(Decoration {
                id: DecorationId(10),
                range: 4..7,
                start_bias: Bias::Right,
                end_bias: Bias::Left,
                collapse: false,
            });
            d
        });
        let mut table = DecorationTable::default();
        table.set(
            DecorationId(10),
            DecorationStyle {
                overview: Some(gpui::hsla(0.0, 0.8, 0.5, 1.0)),
                ..Default::default()
            },
        );

        // Drive the element through the real request_layout → prepaint → paint pipeline.
        let (_, vcx) = cx.add_window_view(|_w, _cx| gpui::Empty);
        vcx.draw(
            gpui::point(gpui::px(0.0), gpui::px(0.0)),
            gpui::size(
                gpui::AvailableSpace::Definite(gpui::px(12.0)),
                gpui::AvailableSpace::Definite(gpui::px(400.0)),
            ),
            |_w, _cx| OverviewRuler::new(doc.clone(), table, 0.0, 10.0),
        );
        // No panic = pass.
    }
}

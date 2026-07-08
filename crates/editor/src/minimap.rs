//! Pure minimap layout + color-block downsampling. No gpui imports in the pure math functions.
//!
//! `minimap_layout` computes the per-frame geometry (rows-per-pixel, visible range, slider rect).
//! `minimap_blocks` downsamples the whole-file `LineColorDigest` into a flat `Vec<MinimapBlock>`.
//! The `Minimap` GPUI `Element` consumes these to paint the minimap strip.

use crate::decorations::DecorationTable;
use crate::syntax_state::LineColorDigest;
use lini_text::DecorationStore;
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

/// Per-frame minimap geometry.
///
/// `row_px` is the logical-pixel height of one document row in the minimap strip.
/// `visible` is the row range `[first, last)` currently in the minimap's scroll view.
/// `slider` is the vertical pixel range `[top, bottom)` of the viewport indicator rectangle.
pub struct MinimapLayout {
    /// Logical-pixel height of one document row in the minimap strip.
    pub row_px: f32,
    /// Document row range currently rendered in the strip.
    ///
    /// Reserved for future use: the paint path currently renders all lines via `minimap_blocks`.
    /// Kept in the layout struct so callers can clamp rendering to the visible window later.
    #[allow(dead_code)]
    pub visible: Range<usize>,
    /// Vertical pixel range of the viewport slider within the strip.
    pub slider: Range<f32>,
}

/// Compute the minimap geometry for a frame.
///
/// `line_count` is the total number of lines in the document.
/// `minimap_height` is the logical-pixel height of the minimap strip.
/// `scroll_top` is the current scroll offset in fractional lines.
/// `rows_in_view` is the number of editor rows currently visible in the main editor.
///
/// Returns a [`MinimapLayout`] with `row_px` capped at 4.0 so small files don't stretch.
pub fn minimap_layout(
    line_count: usize,
    minimap_height: f32,
    scroll_top: f32,
    rows_in_view: f32,
) -> MinimapLayout {
    let lc = line_count.max(1) as f32;
    let row_px = (minimap_height / lc).min(4.0);
    let slider_start = scroll_top * row_px;
    let slider_end = (scroll_top + rows_in_view) * row_px;
    let first = scroll_top.floor().max(0.0) as usize;
    let last = ((scroll_top + rows_in_view).ceil() as usize).min(line_count);
    MinimapLayout {
        row_px,
        visible: first..last,
        slider: slider_start..slider_end.min(minimap_height),
    }
}

/// One colored bar to paint in the minimap (a downsampled run).
///
/// `y` and `x` are logical-pixel offsets from the minimap strip's top-left corner.
/// `w` and `h` are the block's logical-pixel dimensions.
/// `color_style` is the `StyleId` whose resolved color should be used to paint the block.
pub struct MinimapBlock {
    /// Vertical pixel offset from the top of the minimap strip.
    pub y: f32,
    /// Horizontal pixel offset from the left of the minimap strip.
    pub x: f32,
    /// Width in logical pixels.
    pub w: f32,
    /// Height in logical pixels (equals `MinimapLayout::row_px`).
    pub h: f32,
    /// The style to use for painting (resolved via `Theme::style`).
    pub color_style: lini_core::StyleId,
}

/// Downsample the whole-file `LineColorDigest` into a flat list of `MinimapBlock`s.
///
/// For each line in the digest, emits one block per (StyleId, byte-length) run, positioned at
/// `y = row * layout.row_px` and `x` accumulating at `0.5 px per byte` (sub-pixel char scale).
/// `_table` and `_store` are reserved for future decoration tint support.
pub fn minimap_blocks(
    digest: &LineColorDigest,
    layout: &MinimapLayout,
    _table: &DecorationTable,
    _store: &DecorationStore,
) -> Vec<MinimapBlock> {
    let mut out = Vec::new();
    for row in 0..digest.line_count() {
        let y = row as f32 * layout.row_px;
        let mut x = 0.0_f32;
        for &(style, len) in digest.line(row) {
            let w = len as f32 * 0.5;
            out.push(MinimapBlock {
                y,
                x,
                w,
                h: layout.row_px,
                color_style: style,
            });
            x += w;
        }
    }
    out
}

/// Callback type for minimap click-to-scroll.
///
/// Receives the target scroll offset in fractional lines; wired up by `EditorView::render`.
type ScrollCallback = Box<dyn Fn(f32, &mut gpui::Window, &mut gpui::App)>;

/// Width of the minimap strip in logical pixels.
///
/// 80 px matches VS Code's default minimap width. A named constant so all layout math
/// references a single source of truth (AGENTS.md "No magic values" rule).
pub(crate) const MINIMAP_WIDTH_PX: f32 = 80.0;

/// Translucent color for the minimap viewport slider (shows the currently-visible region).
const SLIDER_COLOR: gpui::Hsla = gpui::Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.12,
};

/// Background color of the minimap strip itself.
const MINIMAP_BG_COLOR: gpui::Hsla = gpui::Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.20,
};

/// Per-frame prepaint state for the `Minimap` element.
///
/// The layout and block list are computed in `prepaint` from the document's `LineColorDigest`
/// and consumed in `paint` to draw colored quads and the slider rectangle.
pub struct MinimapPrepaint {
    /// The computed geometry for this frame.
    layout: MinimapLayout,
    /// The downsampled color blocks.
    blocks: Vec<MinimapBlock>,
    /// Height of the strip in logical pixels (from `bounds.size.height`).
    strip_height: f32,
    /// Line count at prepaint time (needed by the mouse handler).
    line_count: usize,
}

/// Custom GPUI `Element` that renders the minimap: a fixed-width strip on the right edge
/// showing a downsampled view of the document's syntax-colored content plus a translucent
/// slider indicating the currently-visible scroll region. Clicking or dragging the strip
/// scrolls the editor via the optional `on_scroll` callback.
///
/// `prepaint` reads the document's `LineColorDigest` (the plain-text fallback is used when
/// no highlighted digest is available) and builds `MinimapLayout` + `Vec<MinimapBlock>`.
/// `paint` issues quad draw calls colored via `theme.style(block.color_style)`.
pub struct Minimap {
    /// The document to read content and line count from.
    document: gpui::Entity<crate::document::Document>,
    /// Current scroll offset in fractional lines.
    scroll_top: f32,
    /// Current rows-in-view (mirrors `EditorView::viewport_rows`).
    viewport_rows: Rc<Cell<f32>>,
    /// Active theme for resolving `StyleId` → color.
    theme: Rc<lini_config::Theme>,
    /// Optional callback invoked when the user clicks or drags the minimap to scroll.
    /// Receives the target scroll offset in fractional lines.
    on_scroll: Option<ScrollCallback>,
}

impl Minimap {
    /// Construct a `Minimap` element.
    ///
    /// `document` is the shared document entity.
    /// `scroll_top` is the current scroll offset in fractional lines.
    /// `viewport_rows` is a shared cell written each frame by `EditorElement::prepaint`.
    /// `theme` is the active theme for color resolution.
    /// `on_scroll` is an optional callback receiving the target scroll offset in fractional lines.
    pub fn new(
        document: gpui::Entity<crate::document::Document>,
        scroll_top: f32,
        viewport_rows: Rc<Cell<f32>>,
        theme: Rc<lini_config::Theme>,
        on_scroll: Option<ScrollCallback>,
    ) -> Self {
        Self {
            document,
            scroll_top,
            viewport_rows,
            theme,
            on_scroll,
        }
    }
}

impl gpui::IntoElement for Minimap {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for Minimap {
    type RequestLayoutState = ();
    type PrepaintState = MinimapPrepaint;

    /// No element id — all durable state lives in the `Document` entity.
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    /// No inspector source location.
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
        // Fixed-width strip; height fills the parent flex-row container.
        let style = gpui::Style {
            size: gpui::Size {
                width: gpui::Length::Definite(gpui::DefiniteLength::Absolute(
                    gpui::AbsoluteLength::Pixels(gpui::Pixels::from(MINIMAP_WIDTH_PX)),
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
        let line_count = snap.len_lines();
        let strip_height = f32::from(bounds.size.height);
        let rows_in_view = self.viewport_rows.get().max(1.0);

        // Use the plain-text digest (monochrome minimap). A whole-file highlighted digest
        // is a future enhancement — the plain fallback gives a correct v1 minimap.
        // TODO(minimap): whole-file highlighted digest
        let digest = LineColorDigest::from_snapshot_plain(&snap);
        let layout = minimap_layout(line_count, strip_height, self.scroll_top, rows_in_view);

        let table = crate::decorations::DecorationTable::default();
        let store = DecorationStore::default();
        let blocks = minimap_blocks(&digest, &layout, &table, &store);

        MinimapPrepaint {
            layout,
            blocks,
            strip_height,
            line_count,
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
        window.paint_quad(gpui::fill(bounds, MINIMAP_BG_COLOR));

        // 2. Draw each color block.
        for block in &prepaint.blocks {
            let color = rgba_to_hsla(self.theme.style(block.color_style).color);
            let origin = bounds.origin
                + gpui::point(gpui::Pixels::from(block.x), gpui::Pixels::from(block.y));
            let q = gpui::Bounds {
                origin,
                size: gpui::size(gpui::Pixels::from(block.w), gpui::Pixels::from(block.h)),
            };
            window.paint_quad(gpui::fill(q, color));
        }

        // 3. Draw the viewport slider rectangle.
        let slider_origin = bounds.origin
            + gpui::point(
                gpui::Pixels::ZERO,
                gpui::Pixels::from(prepaint.layout.slider.start),
            );
        let slider_height = (prepaint.layout.slider.end - prepaint.layout.slider.start).max(0.0);
        let slider_q = gpui::Bounds {
            origin: slider_origin,
            size: gpui::size(bounds.size.width, gpui::Pixels::from(slider_height)),
        };
        window.paint_quad(gpui::fill(slider_q, SLIDER_COLOR));

        // 4. Register mouse-down handler for click-to-scroll.
        if let Some(on_scroll) = self.on_scroll.take() {
            let line_count = prepaint.line_count;
            let strip_height = prepaint.strip_height;
            window.on_mouse_event(move |ev: &gpui::MouseDownEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble
                    && ev.button == gpui::MouseButton::Left
                    && bounds.contains(&ev.position)
                {
                    let y = f32::from(ev.position.y) - f32::from(bounds.origin.y);
                    let frac = (y / strip_height).clamp(0.0, 1.0);
                    let target = frac * line_count as f32;
                    on_scroll(target, window, cx);
                }
            });
        }
    }
}

/// Convert a `lini_config::Rgba` (u8 channels, 0–255) to a `gpui::Hsla`.
fn rgba_to_hsla(c: lini_config::Rgba) -> gpui::Hsla {
    gpui::Rgba {
        r: c.r as f32 / 255.0,
        g: c.g as f32 / 255.0,
        b: c.b as f32 / 255.0,
        a: c.a as f32 / 255.0,
    }
    .into()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn layout_slider_tracks_scroll() {
        let l = minimap_layout(1000, 400.0, 100.0, 40.0);
        assert!(
            l.slider.start > 0.0,
            "scrolled 100 lines => slider offset > 0"
        );
        assert!(l.slider.end > l.slider.start);
        assert!(l.row_px > 0.0);
    }

    #[test]
    fn layout_small_doc_fits() {
        let l = minimap_layout(10, 400.0, 0.0, 40.0);
        assert_eq!(l.slider.start, 0.0);
    }

    #[gpui::test]
    fn minimap_draws_without_panic(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        let doc = cx.new(|_cx| crate::document::Document::from_str(&"let x = 1;\n".repeat(60)));
        let (_, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
        vcx.draw(
            gpui::point(gpui::px(0.0), gpui::px(0.0)),
            gpui::size(
                gpui::AvailableSpace::Definite(gpui::px(80.0)),
                gpui::AvailableSpace::Definite(gpui::px(400.0)),
            ),
            |_w, _c| {
                Minimap::new(
                    doc.clone(),
                    0.0,
                    std::rc::Rc::new(std::cell::Cell::new(20.0)),
                    std::rc::Rc::new(lini_config::default_dark_theme()),
                    None,
                )
            },
        );
    }
}

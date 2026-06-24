//! Tab-strip render helper for [`Pane`].
//!
//! [`render_tab_strip`] produces a horizontal row of tab chips from the pane's open
//! tabs.  Each chip shows the file name, an optional dirty indicator dot, and a close
//! button (×).  Clicking the label area activates the tab; clicking the × closes it.
//!
//! ## v1 design decisions
//!
//! - The close button (×) is always visible.  A hover-only close would require tracking
//!   per-chip hover state, which is unnecessary complexity for v1.
//! - The label area and × button are wired to separate `on_click` handlers on separate
//!   sibling elements.  This avoids event-bubbling conflicts between activate and close.

use gpui::{div, prelude::*, px, Context, Hsla, IntoElement};

use crate::a11y::ChromeSurface;
use crate::pane::view::Pane;

// ── Named constants ────────────────────────────────────────────────────────────

/// Height of the tab strip in logical pixels.
const TAB_STRIP_HEIGHT_PX: f32 = 36.0;

/// Horizontal padding inside each tab chip.
const TAB_CHIP_PADDING_X_PX: f32 = 12.0;

/// Vertical padding inside each tab chip.
const TAB_CHIP_PADDING_Y_PX: f32 = 6.0;

/// Diameter of the dirty indicator dot.
const DIRTY_DOT_SIZE_PX: f32 = 6.0;

/// Gap between the dirty dot / label and the close button, in logical pixels.
const CLOSE_MARGIN_LEFT_PX: f32 = 6.0;

/// Gap between the dirty dot and the file-name label, in logical pixels.
const DIRTY_DOT_MARGIN_RIGHT_PX: f32 = 4.0;

/// Tab strip background color (dark).
const TAB_BAR_BG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.13,
    a: 1.0,
};

/// Inactive tab background.
const TAB_INACTIVE_BG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.16,
    a: 1.0,
};

/// Active tab background.
const TAB_ACTIVE_BG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.22,
    a: 1.0,
};

/// Tab label foreground (light gray).
const TAB_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.75,
    a: 1.0,
};

/// Dirty indicator dot color (orange accent).
const DIRTY_DOT_COLOR: Hsla = Hsla {
    h: 0.08,
    s: 0.8,
    l: 0.6,
    a: 1.0,
};

/// Close button foreground.
const CLOSE_FG: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.6,
    a: 1.0,
};

// ── Render ─────────────────────────────────────────────────────────────────────

/// Render the horizontal tab strip for `pane`.
///
/// Returns a `div` row containing one chip per open tab.  Chips use `.id(i)` so
/// GPUI can track per-chip interactivity state.
pub(crate) fn render_tab_strip(pane: &Pane, cx: &mut Context<Pane>) -> impl IntoElement {
    let active = pane.active_index();

    let chips: Vec<_> = (0..pane.tab_count())
        .map(|i| {
            let is_active = active == Some(i);
            let chip_bg = if is_active {
                TAB_ACTIVE_BG
            } else {
                TAB_INACTIVE_BG
            };

            // File-name label (falls back to full path display if no file_name).
            let name: String = pane
                .tab_path(i)
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| {
                    pane.tab_path(i)
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                });

            let is_dirty = pane.tab_is_dirty(i, cx);

            // Dirty dot — rendered only when the buffer has unsaved changes.
            let dirty_dot = if is_dirty {
                div()
                    .w(px(DIRTY_DOT_SIZE_PX))
                    .h(px(DIRTY_DOT_SIZE_PX))
                    .rounded_full()
                    .bg(DIRTY_DOT_COLOR)
                    .mr(px(DIRTY_DOT_MARGIN_RIGHT_PX))
                    .into_any_element()
            } else {
                div().into_any_element()
            };

            // Label area — clicking activates the tab.
            let label = div()
                .id(("tab-label", i))
                .flex()
                .items_center()
                .text_color(TAB_FG)
                .on_click(cx.listener(move |pane, _ev, _window, cx| {
                    pane.activate(i, cx);
                }))
                .child(dirty_dot)
                .child(name);

            // Close button — clicking closes the tab.
            // v1: always visible (simpler; hover-only is a later refinement).
            let close_btn = div()
                .id(("tab-close", i))
                .ml(px(CLOSE_MARGIN_LEFT_PX))
                .text_color(CLOSE_FG)
                .on_click(cx.listener(move |pane, _ev, _window, cx| {
                    pane.close(i, cx);
                }))
                .child("×");

            // Chip: label area + close button, side by side. Carries the AccessKit `Tab` role
            // (spec §3.6 roster) and `aria_selected` reflecting the active tab.
            div()
                .id(("tab", i))
                .role(ChromeSurface::Tab.role())
                .aria_selected(is_active)
                .flex()
                .items_center()
                .px(px(TAB_CHIP_PADDING_X_PX))
                .py(px(TAB_CHIP_PADDING_Y_PX))
                .bg(chip_bg)
                .child(label)
                .child(close_btn)
        })
        .collect();

    // The strip container carries the AccessKit `TabList` role + label (spec §3.6 roster); it needs
    // a stable `.id` so the role/label builders (on `StatefulInteractiveElement`) attach.
    div()
        .id("tab-strip")
        .role(ChromeSurface::TabList.role())
        .aria_label(ChromeSurface::TabList.label())
        .flex()
        .flex_row()
        .h(px(TAB_STRIP_HEIGHT_PX))
        .bg(TAB_BAR_BG)
        .children(chips)
}

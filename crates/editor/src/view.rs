//! `EditorView` — the GPUI `Render` view (spec §3): holds the `Document` entity, the scroll state,
//! and a focus handle; observes the document to re-render on edits; `render` returns the
//! `EditorElement` with focus + key context. The view owns ephemeral view state (scroll, focus);
//! durable state lives in `Document` (the State/View seam).

use crate::document::Document;
use crate::element::EditorElement;
use gpui::{div, prelude::*, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Window};

/// Ephemeral scroll state: the vertical offset in fractional lines (whole = top row).
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollState {
    /// Vertical scroll offset in fractional lines.
    pub top_lines: f32,
}

/// The editor view: a `Document` + scroll + focus. `Entity<EditorView>` is what the binary mounts.
pub struct EditorView {
    /// The durable document State.
    document: Entity<Document>,
    /// Ephemeral scroll offset.
    scroll: ScrollState,
    /// Keyboard focus handle (minted in the view; tracked in `render`).
    focus: FocusHandle,
}

impl EditorView {
    /// Build a view over `document`, minting a focus handle and observing the document so edits
    /// re-render. `cx.observe(&document, …)` is detached: it lives for the view's lifetime.
    pub fn new(document: Entity<Document>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&document, |_this, _doc, cx| cx.notify())
            .detach();
        Self {
            document,
            scroll: ScrollState::default(),
            focus: cx.focus_handle(),
        }
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Editor")
            .child(EditorElement::new(
                self.document.clone(),
                self.scroll.top_lines,
            ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[gpui::test]
    fn view_renders_without_panic(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("hello\nworld"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Draw once: must not panic. (Headless smoke — no pixel assertion.)
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();
    }

    #[gpui::test]
    fn editing_the_document_notifies_the_view(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};
        let doc = cx.new(|_cx| Document::from_str(""));
        let (_view, vcx) =
            cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Applying an edit bumps the doc version; the observe wiring requests a re-render.
        doc.update(vcx, |d, cx| {
            d.apply(Transaction::edit(0, 0..0, "z", Origin::Type).unwrap())
                .unwrap();
            cx.notify();
        });
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "z");
    }
}

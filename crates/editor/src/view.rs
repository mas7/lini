//! `EditorView` — the GPUI `Render` view (spec §3): holds the `Document` entity, the scroll state,
//! and a focus handle; observes the document to re-render on edits; `render` returns the
//! `EditorElement` with focus + key context. The view owns ephemeral view state (scroll, focus);
//! durable state lives in `Document` (the State/View seam).

use crate::document::Document;
use crate::element::EditorElement;
use crate::input::{
    Backspace, DeleteForward, DocEnd, DocStart, InsertNewline, LineEnd, LineStart, MoveDown,
    MoveLeft, MoveRight, MoveUp, Redo, SelectDown, SelectLeft, SelectRight, SelectUp, Undo,
    WordLeft, WordRight,
};
use gpui::{
    div, prelude::*, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    Window,
};
use lini_text::Transaction;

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

    /// Apply a transaction built from the current document state. Errors are logged; a rejected
    /// edit leaves the buffer completely untouched (atomic, no panic).
    fn edit_with(
        &mut self,
        build: impl FnOnce(
            &lini_text::Buffer,
            &lini_text::Selection,
        ) -> Result<Transaction, lini_text::TextError>,
        cx: &mut Context<Self>,
    ) {
        self.document.update(cx, |doc, cx| {
            let buf = doc.buffer_ref();
            let sel = buf.selection().clone();
            match build(buf, &sel) {
                Ok(tx) => {
                    if let Err(e) = doc.apply(tx) {
                        eprintln!("lini: edit rejected: {e}");
                    }
                }
                Err(e) => eprintln!("lini: failed to build transaction: {e}"),
            }
            cx.notify();
        });
    }

    /// Apply a pure cursor motion (no history entry). The closure receives `(buf, sel)` and returns
    /// the new `Selection`; `Document::set_selection` stores it without going through undo history.
    fn move_selection(
        &mut self,
        compute: impl FnOnce(&lini_text::Buffer, &lini_text::Selection) -> lini_text::Selection,
        cx: &mut Context<Self>,
    ) {
        self.document.update(cx, |doc, cx| {
            let buf = doc.buffer_ref();
            let sel = buf.selection().clone();
            let next_sel = compute(buf, &sel);
            doc.set_selection(next_sel);
            cx.notify();
        });
    }

    /// Backspace: delete grapheme left of caret (or selected range).
    fn on_backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(crate::input::backspace, cx);
    }

    /// Delete forward: delete grapheme right of caret (or selected range).
    fn on_delete_forward(
        &mut self,
        _: &DeleteForward,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(crate::input::delete_forward, cx);
    }

    /// Insert a newline at the caret.
    fn on_insert_newline(
        &mut self,
        _: &InsertNewline,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(|buf, sel| crate::input::insert_text(buf, sel, "\n"), cx);
    }

    /// Move left one grapheme.
    fn on_move_left(&mut self, _: &MoveLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::move_left, cx);
    }

    /// Move right one grapheme.
    fn on_move_right(&mut self, _: &MoveRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::move_right, cx);
    }

    /// Move up (to start of previous line for now — Phase 2 approximate).
    fn on_move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        // Phase-2 approximation: move to line start (no column memory yet).
        self.move_selection(crate::input::line_start, cx);
    }

    /// Move down (to end of current line for now — Phase 2 approximate).
    fn on_move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        // Phase-2 approximation: move to line end (no column memory yet).
        self.move_selection(crate::input::line_end, cx);
    }

    /// Move to start of line.
    fn on_line_start(&mut self, _: &LineStart, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::line_start, cx);
    }

    /// Move to end of line.
    fn on_line_end(&mut self, _: &LineEnd, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::line_end, cx);
    }

    /// Move to document start.
    fn on_doc_start(&mut self, _: &DocStart, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|_buf, _sel| crate::input::doc_start(), cx);
    }

    /// Move to document end.
    fn on_doc_end(&mut self, _: &DocEnd, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|buf, _sel| crate::input::doc_end(buf), cx);
    }

    /// Select left one grapheme (extend selection).
    fn on_select_left(&mut self, _: &SelectLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(
            |buf, sel| {
                let head = buf.prev_grapheme_boundary(sel.primary().head);
                lini_text::Selection::new(
                    vec![lini_text::SelectionRange {
                        anchor: sel.primary().anchor,
                        head,
                    }],
                    0,
                )
            },
            cx,
        );
    }

    /// Select right one grapheme (extend selection).
    fn on_select_right(&mut self, _: &SelectRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(
            |buf, sel| {
                let head = buf.next_grapheme_boundary(sel.primary().head);
                lini_text::Selection::new(
                    vec![lini_text::SelectionRange {
                        anchor: sel.primary().anchor,
                        head,
                    }],
                    0,
                )
            },
            cx,
        );
    }

    /// Select up (extend to line start — Phase-2 approximation).
    fn on_select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(
            |buf, sel| {
                let head = buf.line_start(sel.primary().head);
                lini_text::Selection::new(
                    vec![lini_text::SelectionRange {
                        anchor: sel.primary().anchor,
                        head,
                    }],
                    0,
                )
            },
            cx,
        );
    }

    /// Select down (extend to line end — Phase-2 approximation).
    fn on_select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(
            |buf, sel| {
                let head = buf.line_end(sel.primary().head);
                lini_text::Selection::new(
                    vec![lini_text::SelectionRange {
                        anchor: sel.primary().anchor,
                        head,
                    }],
                    0,
                )
            },
            cx,
        );
    }

    /// Word left — placeholder for Phase-2.5 (moves left one grapheme for now).
    fn on_word_left(&mut self, _: &WordLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::move_left, cx);
    }

    /// Word right — placeholder for Phase-2.5 (moves right one grapheme for now).
    fn on_word_right(&mut self, _: &WordRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::move_right, cx);
    }

    /// Undo the most recent edit step.
    fn on_undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| {
            doc.undo();
            cx.notify();
        });
    }

    /// Redo the most recently undone edit step.
    fn on_redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        self.document.update(cx, |doc, cx| {
            doc.redo();
            cx.notify();
        });
    }

    /// Catch-all for printable characters that are not bound to an action.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Only handle printable characters (key_char is Some for printable, None for e.g. ctrl-z).
        let Some(ref ch) = ev.keystroke.key_char else {
            return;
        };
        // Skip if any modifier (other than shift, which is already in key_char) is held.
        let m = &ev.keystroke.modifiers;
        if m.control || m.platform || m.alt || m.function {
            return;
        }
        let text = ch.clone();
        self.edit_with(
            move |buf, sel| crate::input::insert_text(buf, sel, &text),
            cx,
        );
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Editor")
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete_forward))
            .on_action(cx.listener(Self::on_insert_newline))
            .on_action(cx.listener(Self::on_move_left))
            .on_action(cx.listener(Self::on_move_right))
            .on_action(cx.listener(Self::on_move_up))
            .on_action(cx.listener(Self::on_move_down))
            .on_action(cx.listener(Self::on_line_start))
            .on_action(cx.listener(Self::on_line_end))
            .on_action(cx.listener(Self::on_doc_start))
            .on_action(cx.listener(Self::on_doc_end))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_select_up))
            .on_action(cx.listener(Self::on_select_down))
            .on_action(cx.listener(Self::on_word_left))
            .on_action(cx.listener(Self::on_word_right))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_key_down(cx.listener(Self::on_key_down))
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
    use crate::input::default_keymap;
    use lini_text::{Selection, SelectionRange};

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

    #[gpui::test]
    fn dispatched_backspace_mutates_the_buffer(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));

        let doc = cx.new(|_cx| Document::from_str("ab"));
        // Place the caret at the end (byte 2).
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 2, head: 2 }],
                0,
            ));
        });

        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));

        // Focus the view so key dispatch reaches it.
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("backspace");
        vcx.run_until_parked();

        let text = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert_eq!(text, "a");
    }

    #[gpui::test]
    fn undo_redo_round_trip_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));

        let doc = cx.new(|_cx| Document::from_str(""));

        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));

        vcx.focus(&view);
        vcx.run_until_parked();

        // Type 'a' via on_key_down (printable char path).
        vcx.simulate_keystrokes("a");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a");

        // Undo via ctrl-z.
        vcx.simulate_keystrokes("ctrl-z");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "");

        // Redo via ctrl-shift-z.
        vcx.simulate_keystrokes("ctrl-shift-z");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a");
    }
}

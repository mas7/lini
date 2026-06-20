//! Headless smoke: the editor view builds over an empty AND a loaded Document and renders without
//! panic. Pixel output is validated manually; this only asserts the wiring constructs cleanly.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use gpui::AppContext as _;
use lini_editor::{Document, EditorView};

#[gpui::test]
fn empty_document_view_builds(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::empty());
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    // Trigger a render cycle; must not panic.
    view.update(vcx, |_v, cx| cx.notify());
    vcx.run_until_parked();
}

#[gpui::test]
fn loaded_document_view_builds(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("line one\nline two\nline three\n"));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    // Trigger a render cycle; must not panic.
    view.update(vcx, |_v, cx| cx.notify());
    vcx.run_until_parked();
}

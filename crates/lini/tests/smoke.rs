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

#[gpui::test]
fn rust_file_view_builds_with_syntax(cx: &mut gpui::TestAppContext) {
    // A `.rs` path resolves to the Rust language; the themed view renders after the parse lands.
    let language = lini_syntax::language_for_path(std::path::Path::new("example.rs"));
    assert_eq!(language, Some(lini_syntax::LanguageId::Rust));
    let doc = cx.new(|_cx| Document::from_str("fn main() {}\n"));
    let (view, vcx) = cx.add_window_view(|window, cx| {
        EditorView::with_language(
            doc.clone(),
            language,
            lini_config::default_dark_theme(),
            window,
            cx,
        )
    });
    view.update(vcx, |_v, cx| cx.notify());
    vcx.run_until_parked(); // the off-thread parse lands; must not panic
}

#[gpui::test]
fn plain_file_view_builds_without_syntax(cx: &mut gpui::TestAppContext) {
    // A non-code extension resolves to no language; the view still builds and renders.
    let language = lini_syntax::language_for_path(std::path::Path::new("notes.txt"));
    assert_eq!(language, None);
    let doc = cx.new(|_cx| Document::from_str("just text\n"));
    let (view, vcx) = cx.add_window_view(|window, cx| {
        EditorView::with_language(
            doc.clone(),
            language,
            lini_config::default_dark_theme(),
            window,
            cx,
        )
    });
    view.update(vcx, |_v, cx| cx.notify());
    vcx.run_until_parked();
}

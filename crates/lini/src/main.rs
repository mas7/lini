//! The Lini binary: boots GPUI, opens a window, mounts an `EditorView`. An optional path arg loads
//! a file into the Document via std::fs (a dev convenience to exercise the 120 Hz gate on a real
//! large file — NOT the explorer; the fs provider is Phase 4).

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use gpui_platform::application;
use lini_editor::{Document, EditorView};

/// Build the initial document and pick a syntax language from the path's extension.
/// A read error is reported (not fatal) and falls back to an empty document with no language.
fn initial_document() -> (Document, Option<lini_syntax::LanguageId>) {
    match std::env::args().nth(1) {
        Some(path) => {
            let language = lini_syntax::language_for_path(std::path::Path::new(&path));
            match std::fs::read_to_string(&path) {
                Ok(text) => (Document::from_str(&text), language),
                Err(e) => {
                    eprintln!("lini: could not read {path:?}: {e} — opening empty");
                    (Document::empty(), None)
                }
            }
        }
        None => (Document::empty(), None),
    }
}

fn main() {
    let (seed, language) = initial_document();
    let theme = lini_config::default_dark_theme();
    application().run(move |cx: &mut App| {
        cx.bind_keys(lini_editor::default_keymap());
        let document = cx.new(|_cx| seed);
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    EditorView::with_language(document.clone(), language, theme, window, cx)
                })
            },
        );
        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }
        cx.activate(true);
    });
}

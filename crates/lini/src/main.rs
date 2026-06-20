//! The Lini binary: boots GPUI, opens a window, mounts an `EditorView`. An optional path arg loads
//! a file into the Document via std::fs (a dev convenience to exercise the 120 Hz gate on a real
//! large file — NOT the explorer; the fs provider is Phase 4).

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use gpui_platform::application;
use lini_editor::{Document, EditorView};

/// Build the initial document: the file at `argv[1]` if present and readable, else empty.
/// A read error is reported (not fatal) and falls back to an empty document.
fn initial_document() -> Document {
    match std::env::args().nth(1) {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => Document::from_str(&text),
            Err(e) => {
                eprintln!("lini: could not read {path:?}: {e} — opening empty");
                Document::empty()
            }
        },
        None => Document::empty(),
    }
}

fn main() {
    let seed = initial_document();
    application().run(move |cx: &mut App| {
        cx.bind_keys(lini_editor::default_keymap());
        let document = cx.new(|_cx| seed);
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| EditorView::new(document.clone(), window, cx)),
        );
        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }
        cx.activate(true);
    });
}

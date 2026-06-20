//! The Lini binary: boots GPUI, opens a window, mounts an `EditorView` over one `Document`.

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use gpui_platform::application;
use lini_editor::{Document, EditorView};

fn main() {
    application().run(|cx: &mut App| {
        cx.bind_keys(lini_editor::default_keymap());
        let document = cx.new(|_cx| Document::empty());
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

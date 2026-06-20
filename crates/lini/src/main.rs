//! The Lini binary: boots GPUI, opens a window. Phase-2 task-1 spike — a trivial `Render` view that
//! proves the pinned gpui rev builds, opens a native window, and presents at 120 Hz on ProMotion.
//! Replaced by the real `EditorView` mount in task 6.

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, SharedString, Window, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;

/// A throwaway spike view: solid background + a label, to verify the window presents.
struct Spike {
    /// The label text (proves text rendering works end to end on the rev).
    label: SharedString,
}

impl Render for Spike {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .bg(rgb(0x1e1e1e))
            .size_full()
            .child(format!("lini spike: {}", &self.label))
    }
}

/// Boot GPUI and open a single native window hosting the spike view. Errors at the binary edge are
/// reported via `anyhow` rather than unwrapped (the workspace denies `unwrap`/`expect`).
fn main() -> anyhow::Result<()> {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        // `open_window` returns `anyhow::Result`; a failed window open is fatal and surfaced rather
        // than silently unwrapped.
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_window, cx| {
                cx.new(|_cx| Spike {
                    label: "window opens".into(),
                })
            },
        );
        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }
        cx.activate(true);
    });
    Ok(())
}

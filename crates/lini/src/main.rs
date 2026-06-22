//! The Lini binary: boots GPUI, opens a window, and mounts the full [`Workbench`] IDE shell
//! over a [`LocalFs`]-backed workspace.
//!
//! An optional path argument determines the workspace root:
//! - **No argument** — the current working directory becomes the root.
//! - **A directory** — that directory is used as the root.
//! - **A file** — the file's parent directory is the root; the file is opened in the focused pane.
//! - **A non-existent path** — treated as if no argument was passed (a warning is emitted).
//!
//! The live filesystem watcher is started once immediately after the `Workbench` is mounted.
//! The composed keymap (editor + explorer + pane + workbench actions) is registered with GPUI
//! before the window is opened.

use std::{path::PathBuf, sync::Arc};

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use gpui_platform::application;
use lini_fs::{FileSystemProvider, LocalFs};
use lini_workbench::Workbench;

/// Resolve the CLI argument to a workspace root and an optional initial file to open.
///
/// # Resolution rules
///
/// | Argument          | `root`              | `initial_file`        |
/// |-------------------|---------------------|-----------------------|
/// | None              | current dir (or `.`)| `None`                |
/// | Existing directory| that directory      | `None`                |
/// | Existing file     | file's parent dir   | `Some(canonical path)`|
/// | Non-existent path | current dir (or `.`)| `None` (warning emitted)|
///
/// Paths are canonicalized where the OS allows.  Non-existent paths fall back
/// gracefully rather than aborting.
fn resolve_target(arg: Option<String>) -> (PathBuf, Option<PathBuf>) {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    let Some(raw) = arg else {
        return (cwd, None);
    };

    let path = PathBuf::from(&raw);

    // Resolve symlinks / `.` / `..` where possible; fall back to the raw path.
    let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());

    if canonical.is_dir() {
        return (canonical, None);
    }

    if canonical.is_file() {
        let root = canonical.parent().map(|p| p.to_path_buf()).unwrap_or(cwd);
        return (root, Some(canonical));
    }

    // Path does not exist (yet) or cannot be canonicalized.
    eprintln!("lini: {raw:?} does not exist — opening workspace at current directory");
    (cwd, None)
}

fn main() {
    let arg = std::env::args().nth(1);
    let (root, initial_file) = resolve_target(arg);

    application().run(move |cx: &mut App| {
        // Register the full composed keymap exactly once.
        cx.bind_keys(lini_workbench::default_keymap());

        // A single Arc<dyn FileSystemProvider> shared by the Workbench and the watcher pump.
        let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());

        let bounds = Bounds::centered(None, size(px(1200.0), px(800.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            {
                let provider = provider.clone();
                let root = root.clone();
                let initial_file = initial_file.clone();
                move |window, cx| {
                    cx.new(|cx| {
                        let mut wb = Workbench::new(provider.clone(), root.clone(), window, cx);

                        // Start the live fs-watcher pump (blocking recv on a background thread;
                        // do NOT call this in gpui tests — `run_until_parked` would hang).
                        wb.start_file_watcher(provider.clone(), root.clone(), cx);

                        // If the user passed a file path, open it in the focused pane.
                        if let Some(ref file) = initial_file {
                            if let Err(e) = wb.open_path(file, window, cx) {
                                eprintln!("lini: could not open {file:?}: {e}");
                            }
                        }

                        wb
                    })
                }
            },
        );

        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }

        cx.activate(true);
    });
}

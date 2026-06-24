//! `word-count` — the Phase-6 dogfood extension. A `wasm32-wasip2` component implementing the
//! `lini:ext@0.1.0` world: on activate and on every active-document change it reads the buffer via
//! the host (`editor:read` capability), counts words, and sets the contributed status-bar item. It
//! declares NO `fs:read`; a test-only command arm pokes `read-file` so the host can prove the
//! default-deny path. Built standalone for wasm32-wasip2 by `cargo xtask build-fixtures`.

// On the host target the guest bindings are cfg-gated out, leaving `count_words` (used only by the
// wasm guest + the `#[path]`-included test) unreferenced — that's expected, not dead in the build
// that ships.
#![allow(dead_code)]

// The pure counter is ALWAYS compiled (both host `cargo test` and the wasm guest use it). On the
// host target the guest bindings below are cfg-gated out, so the counter is the lib's only content
// — keep it warning-clean there.
mod count;

#[cfg(target_arch = "wasm32")]
mod guest {
    use crate::count::count_words;

    wit_bindgen::generate!({
        world: "extension",
        path: "../../crates/extension/wit", // canonical frozen WIT — one source of truth, no drift
    });

    /// The contributed status-bar item id (must match `manifest.json`'s `contributes.statusBarItems`).
    const ITEM_ID: &str = "word-count.count";

    /// Test-only command id the host fires to exercise the (denied) `read-file`/`fs:read` path.
    const POKE_FS_CMD: &str = "word-count.__poke_fs";

    struct WordCount;

    impl WordCount {
        /// Recompute the count from the live buffer and push it to the status bar.
        fn refresh() {
            let text = read_text();
            let n = count_words(&text);
            let label = if n == 1 {
                "1 word".to_string()
            } else {
                format!("{n} words")
            };
            set_status_item(ITEM_ID, &label);
        }
    }

    impl Guest for WordCount {
        fn activate() {
            log(Level::Info, "word-count activating");
            WordCount::refresh();
        }

        fn on_change() {
            WordCount::refresh();
        }

        fn on_command(id: String) {
            if id == POKE_FS_CMD {
                // Default-deny proof: the manifest grants no fs:read, so the host MUST return
                // io-error::denied here and never touch the real filesystem.
                match read_file("/etc/hosts") {
                    Ok(_) => log(Level::Error, "fs read unexpectedly SUCCEEDED — sandbox breach"),
                    Err(_) => log(Level::Warn, "fs read denied (expected)"),
                }
            }
        }
    }

    export!(WordCount);
}

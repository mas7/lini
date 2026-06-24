//! Phase-5.1 Definition-of-Done integration gate.
//!
//! WS-A headline remediations (ungated — run in every `cargo test` invocation):
//! - `ws_a_when_depth_bomb_is_typed_error_not_crash` — a 100 000-`!` when-clause
//!   produces `Err(WhenParseError::TooDeep {..})` and a keymap carrying it
//!   degrades (binding skipped, one error recorded) rather than crashing.
//! - `ws_a_fs_seam_rejects_traversal_name` — `Workspace::create_file` and
//!   `create_dir` reject traversal names (`../escape`, `a/b`) with
//!   `Err(FsError::InvalidPath(_))`.
//!
//! WS-C probe tests (require `--features perf-probe`):
//! - `ws_c_picker_materialization_is_o_visible` — O(visible) picker gate.
//! - `ws_c_corpus_clone_is_o1_per_keystroke` — O(1)-per-keystroke corpus gate.
//!
//! # DoD coverage map
//!
//! | Probe             | Assertion                         | Where                                  |
//! |-------------------|-----------------------------------|----------------------------------------|
//! | picker_materialized | O(visible): 50 vs 5000 items    | `ws_c_picker_materialization_is_o_visible` (this file) |
//! | corpus_materialized | O(1) per keystroke               | `ws_c_corpus_clone_is_o1_per_keystroke` (this file)    |
//! | group_materialized  | O(1) per batch                   | `batches_do_not_reclone_the_whole_model` in `crates/workbench/src/search/panel.rs` |
//! | bytes_shaped / degraded shaping | O(visible) draw  | C1/C2 unit tests in `crates/editor/src/` gated by `--features perf-probe` on `lini-editor`. |
//! | when-depth bomb    | `WhenParseError::TooDeep`        | `ws_a_when_depth_bomb_is_typed_error_not_crash` (this file) |
//! | fs traversal name  | `FsError::InvalidPath`           | `ws_a_fs_seam_rejects_traversal_name` (this file) |
//!
//! Later tasks (G1) may append their own test functions to this file.
#![allow(clippy::unwrap_used, clippy::expect_used)]

// ── WS-A imports (ungated) ────────────────────────────────────────────────────

use std::path::PathBuf;
use std::sync::Arc;

use lini_commands::{Keymap, WhenClause, WhenParseError};
use lini_fs::{FileSystemProvider, FsError, InMemoryFs, NoIgnore, Workspace};

// ── WS-C probe imports (perf-probe only) ──────────────────────────────────────

#[cfg(feature = "perf-probe")]
use std::cell::Cell;
#[cfg(feature = "perf-probe")]
use std::rc::Rc;

#[cfg(feature = "perf-probe")]
use gpui::{px, size, AppContext as _, AvailableSpace, TestAppContext};
#[cfg(feature = "perf-probe")]
use lini_workbench::{
    corpus_materialized, corpus_materialized_reset, overlay::OverlayElement, picker_materialized,
    picker_materialized_reset, FuzzyOverlay, PickerItem,
};

// ── WS-A tests (ungated) ──────────────────────────────────────────────────────

/// DoD §4.8 WS-A: a 100 000-`!` when-clause must produce a typed
/// `WhenParseError::TooDeep` error, never a stack overflow or panic.
/// A keymap layer carrying that when-clause must degrade gracefully:
/// the bad binding is skipped and one error is recorded.
#[test]
fn ws_a_when_depth_bomb_is_typed_error_not_crash() {
    let bomb = "!".repeat(100_000);
    assert!(
        matches!(
            WhenClause::parse(&bomb),
            Err(WhenParseError::TooDeep { .. })
        ),
        "a 100 000-`!` depth bomb must return WhenParseError::TooDeep, not panic"
    );

    // A keymap carrying the bomb binding must degrade: skip the binding and
    // record exactly one error, leaving the keymap empty but usable.
    let layer = format!(
        "[[binding]]\nkey = \"cmd-s\"\ncommand = \"x.y\"\nwhen = \"{}\"\n",
        "!".repeat(100_000)
    );
    let (keymap, errors) = Keymap::parse_layered(&[&layer]);
    assert!(keymap.is_empty(), "the bad binding must be skipped");
    assert_eq!(
        errors.len(),
        1,
        "exactly one depth error must be recorded, not fatal"
    );
}

/// DoD §4.8 WS-A: the fs seam (`Workspace::create_file` / `create_dir`) must
/// reject traversal names at the authoritative validation gate, returning
/// `FsError::InvalidPath` rather than allowing escape or a panic.
#[test]
fn ws_a_fs_seam_rejects_traversal_name() {
    // Build a minimal in-memory workspace over an InMemoryFs root — the same
    // construction idiom used in `crates/fs/src/tree.rs::tests::simple_workspace`.
    let fs = InMemoryFs::new();
    use std::path::Path;
    fs.create_dir(Path::new("/root")).unwrap();
    let ws_provider = Arc::new(fs);
    let mut ws = Workspace::open(PathBuf::from("/root"), ws_provider, Box::new(NoIgnore));
    let root = ws.root_id();

    // `../escape` contains `..` — a traversal component — must be rejected.
    let result = ws.create_file(root, "../escape");
    assert!(
        matches!(result, Err(FsError::InvalidPath(_))),
        "create_file with `../escape` must return FsError::InvalidPath, got {result:?}"
    );

    // `a/b` contains a `/` path separator — not a single component — must be rejected.
    let result = ws.create_dir(root, "a/b");
    assert!(
        matches!(result, Err(FsError::InvalidPath(_))),
        "create_dir with `a/b` must return FsError::InvalidPath, got {result:?}"
    );
}

// ── WS-C helpers (perf-probe only) ───────────────────────────────────────────

/// Build an `n`-item corpus and identity scored order (`0..n`) through the
/// PUBLIC `PickerItem` type. Mirrors the unit-test `make_corpus` helper in
/// `overlay/element.rs`.
#[cfg(feature = "perf-probe")]
fn make_corpus(n: usize) -> (Rc<[PickerItem<u32>]>, Rc<[u32]>) {
    let items: Vec<PickerItem<u32>> = (0..n)
        .map(|i| PickerItem {
            label: format!("item-{i:04}"),
            detail: Some(format!("detail-{i}")),
            key: i as u32,
        })
        .collect();
    let order: Vec<u32> = (0..n as u32).collect();
    (items.into(), order.into())
}

/// Draw an `n`-item corpus through the real `request_layout → prepaint → paint`
/// cycle via the public `OverlayElement` API and return `picker_materialized()`.
///
/// Viewport: 220 px tall at 22 px row height = 10 visible rows maximum.
/// The bound assertion in the test uses `<= 11` (10 rows + 1 partial).
#[cfg(feature = "perf-probe")]
fn materialized_for(cx: &mut TestAppContext, n: usize) -> usize {
    let (items, order) = make_corpus(n);
    let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
    let space = size(
        AvailableSpace::Definite(px(400.0)),
        AvailableSpace::Definite(px(220.0)),
    );
    picker_materialized_reset();
    let content_top = Rc::new(Cell::new(0.0_f32));
    vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _cx| {
        OverlayElement::<u32>::new(items.clone(), order.clone(), 0.0, 0, content_top.clone())
    });
    picker_materialized()
}

// ── WS-C: picker O(visible) gate ─────────────────────────────────────────────

/// HIGH-2 guard: the picker must materialize owned label strings only for the
/// VISIBLE window (O(visible)), not once per scored candidate. A 50-item corpus
/// and a 5000-item corpus must materialize the same bounded count through the
/// real draw path.
#[cfg(feature = "perf-probe")]
#[gpui::test]
fn ws_c_picker_materialization_is_o_visible(cx: &mut TestAppContext) {
    let small = materialized_for(cx, 50);
    let huge = materialized_for(cx, 5000);
    assert_eq!(
        small, huge,
        "picker materializations must be O(visible), not O(N) (got {small} vs {huge})"
    );
    // 10 visible rows from a 220 px / 22 px viewport; allow 1 partial row.
    assert!(
        huge <= 11,
        "materialized {huge} labels — must be bounded by the 10-row viewport, not by N=5000"
    );
}

// ── WS-C: corpus clone O(1)-per-keystroke gate ────────────────────────────────

/// R2 guard: per-keystroke `set_query` dispatch must NOT deep-clone the corpus
/// (an `Arc` bump is the only permitted operation). Four keystrokes over a
/// 5000-item corpus must produce zero `corpus_materialized` increments.
///
/// This drives the `FuzzyOverlay` view model through its public `set_query` API,
/// mirroring `keystrokes_do_not_materialize_the_corpus` from `overlay/mod.rs`.
#[cfg(feature = "perf-probe")]
#[gpui::test]
async fn ws_c_corpus_clone_is_o1_per_keystroke(cx: &mut TestAppContext) {
    let overlay = cx.new(|cx| {
        let mut o = FuzzyOverlay::<u32>::new(cx);
        let big: Vec<PickerItem<u32>> = (0..5000_u32)
            .map(|i| PickerItem {
                label: "candidate".to_string(),
                detail: None,
                key: i,
            })
            .collect();
        o.set_items(big, cx);
        o
    });
    cx.run_until_parked();

    corpus_materialized_reset();
    for q in ["c", "ca", "can", "cand"] {
        overlay.update(cx, |o, cx| o.set_query(q, cx));
        cx.run_until_parked();
    }
    // Four keystrokes over a 5000-item corpus → zero full-corpus clones (Arc refcount bumps only).
    assert_eq!(
        corpus_materialized(),
        0,
        "per-keystroke dispatch must not deep-clone the 5000-item corpus"
    );
}

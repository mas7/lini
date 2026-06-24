//! Phase-5.1 Definition-of-Done integration gate (WS-C half): the work/materialization probes
//! and degraded shaping, asserted through real surfaces so they cannot silently regress.
//! Built only with `--features perf-probe`.
//!
//! # DoD coverage map
//!
//! | Probe             | Assertion                         | Where                                  |
//! |-------------------|-----------------------------------|----------------------------------------|
//! | picker_materialized | O(visible): 50 vs 5000 items    | `ws_c_picker_materialization_is_o_visible` (this file) |
//! | corpus_materialized | O(1) per keystroke               | `ws_c_corpus_clone_is_o1_per_keystroke` (this file)    |
//! | group_materialized  | O(1) per batch                   | `batches_do_not_reclone_the_whole_model` in `crates/workbench/src/search/panel.rs` — `append_batch` is `pub(crate)` and cannot be driven through the public integration surface; the unit test is already gated by `--features perf-probe`. |
//! | bytes_shaped / degraded shaping | O(visible) draw  | C1/C2 unit tests in `crates/editor/src/` gated by `--features perf-probe` on `lini-editor`. |
//!
//! Later tasks (A5, G1) append their own `#[gpui::test]` functions to this file.
#![cfg(feature = "perf-probe")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::Cell;
use std::rc::Rc;

use gpui::{px, size, AppContext as _, AvailableSpace, TestAppContext};
use lini_workbench::{
    corpus_materialized, corpus_materialized_reset, overlay::OverlayElement, picker_materialized,
    picker_materialized_reset, FuzzyOverlay, PickerItem,
};

// ── helpers ──────────────────────────────────────────────────────────────────

/// Build an `n`-item corpus and identity scored order (`0..n`) through the
/// PUBLIC `PickerItem` type. Mirrors the unit-test `make_corpus` helper in
/// `overlay/element.rs`.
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

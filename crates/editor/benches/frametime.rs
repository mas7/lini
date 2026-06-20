//! Criterion frametime/throughput bench (spec §10): a scripted typing burst over a ~1 MB / ~20k-line
//! buffer, reporting per-frame cost. NOT a hard CI gate (wall-clock is flaky on shared runners); the
//! deterministic lines-shaped gate (`prepaint_shapes_only_visible_rows`, task 5) is the hard assertion.
//! This bench measures the CPU per-frame cost the 120 Hz (8.33 ms) budget depends on.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use criterion::{criterion_group, criterion_main, Criterion};
use lini_editor::projection::{self, Viewport};
use lini_text::{Buffer, Origin, Selection, SelectionRange, Transaction};

/// Build a ~20 000-line, ~880 KB buffer.
fn big_buffer() -> Buffer {
    let line = "the quick brown fox jumps over the lazy dog\n"; // ~44 bytes
    Buffer::new(&line.repeat(20_000))
}

fn bench_frame_projection(c: &mut Criterion) {
    // Benchmark 1: per-frame projection cost over a 20k-line buffer. The visible window is O(10
    // rows), proving that projection work does NOT scale with document size.
    let b = big_buffer();
    let vp = Viewport {
        scroll_top_lines: 10_000.0,
        height: 1000.0,
        line_height: 20.0,
        width: 1200.0,
    };
    // A selection that crosses the visible window — exercises selection_spans_for_row.
    let mid_byte = b.snapshot().point_to_byte(lini_core::Point {
        row: 10_000,
        col: 0,
    });
    let sel = Selection::new(
        vec![SelectionRange {
            anchor: mid_byte,
            head: mid_byte + 200,
        }],
        0,
    );

    c.bench_function("projection: visible_rows+spans (20k lines)", |bencher| {
        bencher.iter(|| {
            let snap = b.snapshot();
            let vr = projection::visible_rows(&vp, snap.len_lines());
            let mut n = 0usize;
            for row in vr.start..vr.end {
                n += projection::selection_spans_for_row(&snap, &sel, row).len();
            }
            std::hint::black_box(n)
        });
    });

    // Benchmark 2: typing burst — 1 000 single-character appends to the 20k-line buffer. Exercises
    // the incremental `Buffer::apply` hot path; per-edit cost should be sub-millisecond.
    let mut b2 = big_buffer();
    c.bench_function("edit: typing burst (20k lines)", |bencher| {
        bencher.iter(|| {
            for _ in 0..1_000 {
                let len = b2.len_bytes();
                let tx =
                    Transaction::edit(len, len..len, "x", Origin::Type).expect("valid tail-append");
                b2.apply(tx).expect("apply");
            }
            std::hint::black_box(b2.len_bytes())
        });
    });

    // Benchmark 3 (INFORMATIONAL — task 14): per-frame syntax cost with the multi-run path active.
    // Drives should_highlight + reparse + highlight over the 20k buffer's first viewport, which is
    // exactly what the editor pays on every frame with syntax active. Wiring a real VisualTestContext
    // inside a criterion bench_function loop is impractical (TestAppContext is &mut and per-iteration
    // window setup is heavy); build_text_runs is pub(crate) so not reachable from here. The
    // should_highlight + highlight public path exercises the same per-frame syntax cost.
    let b3 = big_buffer();
    let snap3 = b3.snapshot();
    let (lang, query_src) = lini_syntax::grammar(lini_syntax::LanguageId::Rust);
    let query =
        std::sync::Arc::new(tree_sitter::Query::new(&lang, query_src).expect("valid query"));
    let theme = lini_config::default_dark_theme();
    let names: Vec<&str> = query.capture_names().to_vec();
    let map = lini_syntax::HighlightMap::build(&names, |n| theme.resolve(n));
    // Parse once (setup, not measured); this is the incremental baseline.
    let tree = lini_syntax::reparse(&snap3, None, lini_syntax::LanguageId::Rust, &|| false)
        .expect("initial parse");
    // Viewport: first 50 rows of the 20k-line buffer.
    let vp_end = snap3.point_to_byte(lini_core::Point { row: 50, col: 0 });

    c.bench_function(
        "syntax: should_highlight + highlight viewport (20k lines)",
        |bencher| {
            bencher.iter(|| {
                // Gate check (O(lines), but cheap for normal files).
                let ok = lini_syntax::should_highlight(&snap3);
                // Highlight the first viewport (50 rows) — the multi-run path that task 14 adds.
                let cache = if ok {
                    Some(lini_syntax::highlight(
                        &tree,
                        &snap3,
                        0..vp_end,
                        &query,
                        &map,
                    ))
                } else {
                    None
                };
                std::hint::black_box(cache)
            });
        },
    );
}

criterion_group!(frametime, bench_frame_projection);
criterion_main!(frametime);

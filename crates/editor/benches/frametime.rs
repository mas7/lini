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

    c.bench_function("visible_rows+spans over 20k lines", |bencher| {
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
    c.bench_function("typing burst 1000 chars into 20k-line buffer", |bencher| {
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
}

criterion_group!(frametime, bench_frame_projection);
criterion_main!(frametime);

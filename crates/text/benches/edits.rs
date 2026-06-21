//! Edit-throughput micro-bench for the buffer (the editor's hottest path).
#![allow(missing_docs)]

use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use lini_text::{Buffer, Origin, Transaction};

/// The original "grow from empty" bench (kept for continuity).
fn bench_inserts(c: &mut Criterion) {
    c.bench_function("insert_1000_chars", |bencher| {
        bencher.iter(|| {
            let mut b = Buffer::new("");
            for _ in 0..1000usize {
                let len = b.len_bytes();
                if let Ok(tx) = Transaction::edit(len, len..len, "x", Origin::Type) {
                    let _ = b.apply(tx);
                }
            }
            std::hint::black_box(b.len_bytes())
        });
    });
}

/// The case the old bench hid (review C1): insert ONE char into a pre-loaded ~1 MB buffer. With the
/// incremental apply this should be O(edit). The wall-time is INFORMATIONAL — the deterministic
/// O(edit) scaling gate (`apply_into_is_o_edit_independent_of_size` in change.rs) is the hard
/// assertion; this just tracks the absolute cost.
fn bench_apply_into_1mb(c: &mut Criterion) {
    let mb = "lorem ipsum dolor sit amet\n".repeat(40_000); // ~1.08 MB
    c.bench_function("apply_into_1mb", |bencher| {
        // `iter_batched`: the ~1 MB rope construction is the UNTIMED setup; only the single O(edit)
        // apply is timed. (The old bench rebuilt the rope inside the timed closure, so it measured
        // O(n) rope construction, not the O(edit) apply it claimed — audit perf-2.)
        bencher.iter_batched(
            || Buffer::new(&mb),
            |mut b| {
                let len = b.len_bytes();
                let mid = len / 2;
                if let Ok(tx) = Transaction::edit(len, mid..mid, "z", Origin::Type) {
                    let _ = b.apply(tx);
                }
                std::hint::black_box(b.len_bytes())
            },
            BatchSize::PerIteration,
        );
    });
}

criterion_group!(benches, bench_inserts, bench_apply_into_1mb);
criterion_main!(benches);

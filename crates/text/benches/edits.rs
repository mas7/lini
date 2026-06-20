//! Edit-throughput micro-bench for the buffer (the editor's hottest path).
#![allow(missing_docs, clippy::expect_used)]

use criterion::{criterion_group, criterion_main, Criterion};
use lini_text::{Buffer, Origin, Transaction};

fn bench_inserts(c: &mut Criterion) {
    c.bench_function("insert_1000_chars", |bencher| {
        bencher.iter(|| {
            let mut b = Buffer::new("");
            for _ in 0..1000usize {
                let len = b.len_bytes();
                // Ignore the Result: this edit is always valid (no `.unwrap()` — bench is lint-gated).
                let _ = b.apply(
                    Transaction::edit(len, len..len, "x", Origin::Type)
                        .expect("bench edit is valid"),
                );
            }
            std::hint::black_box(b.len_bytes())
        });
    });
}

criterion_group!(benches, bench_inserts);
criterion_main!(benches);

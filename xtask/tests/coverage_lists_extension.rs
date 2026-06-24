//! The Phase-6 `extension` crate is a PURE_CRATE: it must be under the ≥90% coverage gate. This
//! guards that `coverage.rs` lists it (mechanical, mirrors the preflight LAYERS/INTERNAL_DEPS slot
//! that already reserves `extension`), so a future refactor cannot silently drop it from the gate.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

#[test]
fn coverage_pure_crates_includes_extension() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/coverage.rs");
    let src = std::fs::read_to_string(p).expect("coverage.rs must exist");
    assert!(
        src.contains("\"extension\""),
        "PURE_CRATES must include the extension crate for the coverage gate"
    );
}

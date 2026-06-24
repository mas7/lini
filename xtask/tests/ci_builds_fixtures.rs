//! Guards that CI installs the wasm32-wasip2 target and runs `cargo xtask build-fixtures` before
//! the test step (so the host integration test has the component). Plain string assertion over the
//! committed workflow — cheap insurance against silently dropping the fixture build.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

fn ci_yml() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask under root")
        .join(".github/workflows/ci.yml");
    std::fs::read_to_string(p).expect("ci.yml must exist")
}

#[test]
fn ci_installs_wasm_target_and_builds_fixtures() {
    let yml = ci_yml();
    assert!(
        yml.contains("wasm32-wasip2"),
        "CI must install the wasm32-wasip2 target"
    );
    assert!(
        yml.contains("xtask build-fixtures"),
        "CI must build the wasm fixture before testing"
    );
}

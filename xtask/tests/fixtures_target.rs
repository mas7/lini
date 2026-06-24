//! Guards that the workspace toolchain declares the `wasm32-wasip2` target the Phase-6
//! `word-count` fixture is built against (so `cargo xtask build-fixtures` + CI never fail on a
//! missing target). Pure string assertion over the committed `rust-toolchain.toml`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

#[test]
fn rust_toolchain_declares_wasm32_wasip2() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives under the workspace root")
        .to_path_buf();
    let toml = std::fs::read_to_string(root.join("rust-toolchain.toml"))
        .expect("rust-toolchain.toml must exist");
    assert!(
        toml.contains("wasm32-wasip2"),
        "rust-toolchain.toml must list the wasm32-wasip2 target for the Phase-6 fixture build"
    );
}

//! `cargo xtask build-fixtures` builds the `word-count` guest to a wasm32-wasip2 component and
//! places it at the canonical path the host integration test loads.
//!
//! The guest references the canonical frozen WIT directly (`extensions/word-count/src/lib.rs` points
//! `wit_bindgen::generate!` at `../../crates/extension/wit`) — one source of truth, no copy, no
//! drift, so there is nothing to assert about WIT equality here.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask under root")
        .to_path_buf()
}

fn wasm_target_installed() -> bool {
    Command::new("rustc")
        .args(["--print", "target-list"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("wasm32-wasip2"))
        .unwrap_or(false)
}

/// Fast, always-on guard: the `word-count` guest is a detached micro-workspace built standalone for
/// wasm32-wasip2 (it must never join the host workspace and see native deps). Pure string assertion,
/// no build.
#[test]
fn word_count_fixture_is_a_detached_micro_workspace() {
    let manifest = root().join("extensions/word-count/Cargo.toml");
    let contents = std::fs::read_to_string(&manifest).expect("word-count Cargo.toml must exist");
    assert!(
        contents.contains("[workspace]"),
        "word-count Cargo.toml must carry the empty [workspace] detach table"
    );
    assert!(
        contents.contains(r#"crate-type = ["cdylib"]"#),
        "word-count must be a cdylib so it compiles to a wasm component"
    );
}

/// Expensive — shells out to a wasm32-wasip2 build. Run explicitly via
/// `cargo test -p xtask -- --ignored`, or rely on CI's `cargo xtask build-fixtures` (Task X5); the
/// host integration test (X6) consumes the artifact.
#[test]
#[ignore]
fn build_fixtures_produces_the_component() {
    if !wasm_target_installed() {
        eprintln!("skipping: wasm32-wasip2 target not installed");
        return;
    }
    let r = root();
    let status = Command::new(env!("CARGO"))
        .args(["run", "-p", "xtask", "--", "build-fixtures"])
        .current_dir(&r)
        .status()
        .expect("xtask build-fixtures runs");
    assert!(status.success(), "build-fixtures must succeed");
    let artifact = r.join("extensions/word-count/target/wasm32-wasip2/release/word_count.wasm");
    assert!(artifact.exists(), "expected component at {artifact:?}");
}

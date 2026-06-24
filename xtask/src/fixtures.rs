//! `cargo xtask build-fixtures`: build the Phase-6 example extension(s) to wasm32-wasip2 components
//! for the host integration test + CI.
//!
//! The guest references the canonical frozen WIT directly (`extensions/word-count/src/lib.rs` points
//! `wit_bindgen::generate!` at `../../crates/extension/wit`), so there is one source of truth and no
//! per-fixture WIT copy to keep in sync — this step only compiles the guest.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// The `word-count` guest crate directory, relative to the workspace root.
const WORD_COUNT_DIR: &str = "extensions/word-count";

/// The `spin-and-grow` adversarial limits guest crate directory, relative to the workspace root.
const SPIN_AND_GROW_DIR: &str = "extensions/spin-and-grow";

fn workspace_root() -> PathBuf {
    #[allow(
        clippy::expect_used,
        reason = "xtask always lives under the workspace root"
    )]
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live under the workspace root")
        .to_path_buf()
}

/// Build every bundled fixture extension. Builds them in order and returns FAILURE on the first
/// build error (reporting `ok -> <path>` for each artifact). Idempotent: re-running just rebuilds.
pub fn run() -> ExitCode {
    let root = workspace_root();
    for build in [build_word_count, build_spin_and_grow] {
        match build(&root) {
            Ok(path) => println!("build-fixtures: ok -> {}", path.display()),
            Err(msg) => {
                eprintln!("build-fixtures: {msg}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

/// Build a standalone wasm32-wasip2 guest component (each guest pulls the canonical WIT directly, so
/// there is no per-fixture WIT copy to sync — this just compiles it). Returns the artifact path.
fn build_guest(guest_dir: &Path, artifact_name: &str, label: &str) -> Result<PathBuf, String> {
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "--manifest-path"])
        .arg(guest_dir.join("Cargo.toml"))
        .args(["--target", "wasm32-wasip2", "--release"])
        .status()
        .map_err(|e| format!("spawn cargo build: {e}"))?;
    if !status.success() {
        return Err(format!("{label} component build failed"));
    }
    let artifact = guest_dir
        .join("target/wasm32-wasip2/release")
        .join(artifact_name);
    if !artifact.exists() {
        return Err(format!("expected component at {artifact:?}"));
    }
    Ok(artifact)
}

/// Build the `word-count` component to wasm32-wasip2 and return the artifact path.
fn build_word_count(root: &Path) -> Result<PathBuf, String> {
    build_guest(&root.join(WORD_COUNT_DIR), "word_count.wasm", "word-count")
}

/// Build the `spin-and-grow` adversarial limits component to wasm32-wasip2 and return the artifact
/// path. Drives X8's deterministic epoch-interrupt + memory-cap denial integration tests.
fn build_spin_and_grow(root: &Path) -> Result<PathBuf, String> {
    build_guest(
        &root.join(SPIN_AND_GROW_DIR),
        "spin_and_grow.wasm",
        "spin-and-grow",
    )
}

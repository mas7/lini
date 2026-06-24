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

/// Build every bundled fixture extension. Returns FAILURE on the first build error.
pub fn run() -> ExitCode {
    let root = workspace_root();
    match build_word_count(&root) {
        Ok(path) => {
            println!("build-fixtures: ok -> {}", path.display());
            ExitCode::SUCCESS
        }
        Err(msg) => {
            eprintln!("build-fixtures: {msg}");
            ExitCode::FAILURE
        }
    }
}

/// Build the `word-count` component to wasm32-wasip2 and return the artifact path. The guest pulls
/// the canonical WIT directly, so no copy is needed here.
fn build_word_count(root: &Path) -> Result<PathBuf, String> {
    let guest_dir = root.join(WORD_COUNT_DIR);

    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["build", "--manifest-path"])
        .arg(guest_dir.join("Cargo.toml"))
        .args(["--target", "wasm32-wasip2", "--release"])
        .status()
        .map_err(|e| format!("spawn cargo build: {e}"))?;
    if !status.success() {
        return Err("word-count component build failed".into());
    }
    let artifact = guest_dir.join("target/wasm32-wasip2/release/word_count.wasm");
    if !artifact.exists() {
        return Err(format!("expected component at {artifact:?}"));
    }
    Ok(artifact)
}

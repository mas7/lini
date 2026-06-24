//! `cargo xtask coverage`: run cargo-llvm-cov over the pure crates, failing under 90% line coverage.
//! Pure crates that do not exist yet are skipped, so this passes vacuously until Phase 1.

use std::process::{Command, ExitCode};

/// Library crates the coverage gate applies to (must stay GPU-free / headless).
///
/// `fs` is included: although its `LocalFs` adapter does real `std::fs`/`notify`/`trash` IO, that
/// surface is exercised by `tempfile` fixtures + a real `watch` integration test, and the crate as a
/// whole clears the 90% line bar (its pure tree/diff model is oracle-proptested). It is GPU-free and
/// headless like the other pure crates.
const PURE_CRATES: &[&str] = &[
    "core",
    "text",
    "fs",
    "config",
    "syntax",
    "search",
    "commands",
    "extension",
];

/// Run the coverage gate. Returns SUCCESS if all present pure crates meet 90% (or none exist yet).
pub fn run(root: &std::path::Path) -> ExitCode {
    let present: Vec<&str> = PURE_CRATES
        .iter()
        .copied()
        .filter(|c| root.join("crates").join(c).join("Cargo.toml").is_file())
        .collect();
    if present.is_empty() {
        println!("coverage: no pure crates yet — skipping (gate activates in Phase 1)");
        return ExitCode::SUCCESS;
    }
    // NOTE: `--fail-under-lines 90` is a CRATE AGGREGATE threshold, not a per-file floor.
    // A 100%-covered sibling file (e.g., `edit.rs`) can mask a weakly-covered one (e.g.,
    // `parse.rs` at 58%) and still pass this gate.  The correct mitigation is NOT a
    // per-file-floor rewrite of this gate (follow-up task) but writing direct unit tests
    // for every module so each file's own coverage stays high regardless of the aggregate.
    let mut args: Vec<String> = vec!["llvm-cov".into(), "--fail-under-lines".into(), "90".into()];
    for c in &present {
        args.push("-p".into());
        args.push(format!("lini-{c}"));
    }
    match Command::new("cargo").args(&args).status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(_) => {
            eprintln!("coverage: below 90% on pure crates");
            ExitCode::FAILURE
        }
        Err(_) => {
            eprintln!("coverage: cargo-llvm-cov not installed (`cargo install cargo-llvm-cov`)");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_is_a_pure_crate() {
        assert!(
            PURE_CRATES.contains(&"extension"),
            "lini-extension is a headless L3 crate and must be coverage-gated (spec §4.1)"
        );
    }
}

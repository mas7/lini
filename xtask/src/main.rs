//! Lini workspace dev task-runner. Run via `cargo xtask <subcommand>`.

mod bench;
mod commit_lint;
mod coverage;
mod fixtures;
mod new_crate;
mod perf;
mod preflight;

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("preflight") => preflight::run(),
        Some("check") => cmd_check(),
        Some("book") => cmd_book(),
        Some("new-crate") => match args.get(1) {
            Some(name) => {
                let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                #[allow(
                    clippy::expect_used,
                    reason = "xtask always lives under the workspace root"
                )]
                let root = root.parent().expect("xtask is under the workspace root");
                match new_crate::scaffold(root, name) {
                    Ok(()) => {
                        println!("created crate `{name}` (fill in its AGENTS.md before coding)");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("new-crate: {e:#}");
                        ExitCode::FAILURE
                    }
                }
            }
            None => {
                eprintln!("usage: cargo xtask new-crate <name>");
                ExitCode::FAILURE
            }
        },
        Some("commit-lint") => match args.get(1) {
            Some(range) => commit_lint::run(range),
            None => {
                eprintln!("usage: cargo xtask commit-lint <range>");
                ExitCode::FAILURE
            }
        },
        Some("coverage") => {
            let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            #[allow(
                clippy::expect_used,
                reason = "xtask always lives under the workspace root"
            )]
            let root = root.parent().expect("xtask is under the workspace root");
            coverage::run(root)
        }
        Some("bench") => bench::run(),
        Some("perf") => perf::run(),
        Some("build-fixtures") => fixtures::run(),
        Some(other) => {
            eprintln!("xtask: unknown subcommand `{other}`");
            ExitCode::FAILURE
        }
        None => {
            eprintln!(
                "usage: cargo xtask <preflight|check|new-crate|book|commit-lint|coverage|bench|perf|build-fixtures>"
            );
            ExitCode::FAILURE
        }
    }
}

/// Build the mdBook (requires `mdbook` on PATH).
fn cmd_book() -> ExitCode {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    #[allow(
        clippy::expect_used,
        reason = "xtask always lives under the workspace root"
    )]
    let book = root
        .parent()
        .expect("xtask is under the workspace root")
        .join("docs/book");
    match Command::new("mdbook").arg("build").arg(&book).status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        _ => {
            eprintln!("book: mdbook build failed (is `mdbook` installed?)");
            ExitCode::FAILURE
        }
    }
}

/// CI mirror: fmt, clippy, test, then preflight. Stops at the first failure.
fn cmd_check() -> ExitCode {
    let steps: &[(&str, &[&str])] = &[
        ("cargo", &["fmt", "--all", "--check"]),
        (
            "cargo",
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        ("cargo", &["test", "--workspace"]),
    ];
    for (bin, sub) in steps {
        eprintln!("check: {bin} {}", sub.join(" "));
        let status = Command::new(bin).args(*sub).status();
        match status {
            Ok(s) if s.success() => {}
            _ => return ExitCode::FAILURE,
        }
    }
    preflight::run()
}

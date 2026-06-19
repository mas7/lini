//! Lini workspace dev task-runner. Run via `cargo xtask <subcommand>`.
//!
//! Subcommands are added across Phase 0:
//! - `preflight` — governance checks (Task 3)
//! - `check`     — CI mirror (Task 6)
//! - `new-crate` — scaffold a crate + charter (Task 6)
//! - `book`      — build the mdBook (Task 7)

mod preflight;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("preflight") => preflight::run(),
        Some(other) => {
            eprintln!("xtask: unknown subcommand `{other}`");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("usage: cargo xtask <preflight>");
            ExitCode::FAILURE
        }
    }
}

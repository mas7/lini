//! `cargo xtask bench`: run criterion benches across the workspace.
//! No benches exist yet (they land with `text` in Phase 1); this is a no-op until then.

use std::process::{Command, ExitCode};

/// Run `cargo bench --workspace`.
pub fn run() -> ExitCode {
    match Command::new("cargo")
        .args(["bench", "--workspace"])
        .status()
    {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

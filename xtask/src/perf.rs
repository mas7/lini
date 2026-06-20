//! `cargo xtask perf`: run the criterion edit benches and print a budget reminder. Informational,
//! not a hard gate — the hard CI assertion is the deterministic scaling test in `lini-text`.

use std::process::{Command, ExitCode};

/// The 8.33 ms/frame (120 Hz) budget, in milliseconds, reported alongside the bench run.
const FRAME_BUDGET_MS: f64 = 8.33;

/// Run `cargo bench -p lini-text` and print the budget context.
pub fn run() -> ExitCode {
    eprintln!(
        "perf: frame budget is {FRAME_BUDGET_MS} ms/frame (120 Hz); see criterion output below"
    );
    let status = Command::new("cargo")
        .args(["bench", "-p", "lini-text"])
        .status();
    match status {
        Ok(s) if s.success() => {
            eprintln!("perf: benches complete (compare apply_into_1mb against the {FRAME_BUDGET_MS} ms budget)");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("perf: `cargo bench -p lini-text` failed");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    #[test]
    fn frame_budget_is_120hz() {
        // 1000ms / 120Hz == 8.33ms (to 2dp).
        assert!((super::FRAME_BUDGET_MS - (1000.0 / 120.0)).abs() < 0.01);
    }
}

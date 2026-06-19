//! Governance preflight. Real checks are implemented in Task 3.

use std::process::ExitCode;

pub fn run() -> ExitCode {
    println!("preflight: ok");
    ExitCode::SUCCESS
}

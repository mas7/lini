//! `cargo xtask commit-lint <range>`: validate that each commit subject in a git range follows
//! Conventional Commits (<https://www.conventionalcommits.org/>).

use std::process::{Command, ExitCode};

/// Allowed Conventional Commit types.
const TYPES: &[&str] = &[
    "feat", "fix", "docs", "style", "refactor", "test", "chore", "perf", "ci", "build", "revert",
];

/// True if `subject` is a valid Conventional Commit subject: `type(optional-scope)!: description`.
/// Auto-generated `Merge …` / `Revert …` subjects are accepted.
pub fn is_conventional(subject: &str) -> bool {
    if subject.starts_with("Merge ") || subject.starts_with("Revert ") {
        return true;
    }
    let Some((prefix, desc)) = subject.split_once(": ") else {
        return false;
    };
    if desc.is_empty() {
        return false;
    }
    // Optional trailing `!` breaking-change marker.
    let prefix = prefix.strip_suffix('!').unwrap_or(prefix);
    // Optional `(scope)`.
    let type_part = match prefix.split_once('(') {
        Some((t, scope)) => {
            if !scope.ends_with(')') || scope.len() < 2 {
                return false;
            }
            t
        }
        None => prefix,
    };
    TYPES.contains(&type_part)
}

/// Validate every commit subject in `range` (e.g. `origin/main..HEAD`).
pub fn run(range: &str) -> ExitCode {
    let output = match Command::new("git")
        .args(["log", "--format=%s", range])
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        _ => {
            eprintln!("commit-lint: failed to run `git log {range}`");
            return ExitCode::FAILURE;
        }
    };
    let text = String::from_utf8_lossy(&output);
    let bad: Vec<&str> = text.lines().filter(|s| !is_conventional(s)).collect();
    if bad.is_empty() {
        println!("commit-lint: ok");
        ExitCode::SUCCESS
    } else {
        for s in &bad {
            eprintln!("commit-lint: not a Conventional Commit: {s}");
        }
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn accepts_valid_subjects() {
        for s in [
            "feat: add x",
            "fix(editor): correct y",
            "docs(governance): update the constitution",
            "feat(text)!: breaking change",
            "ci: add workflow",
            "Merge pull request #1 from foo/bar",
            "Revert \"feat: x\"",
        ] {
            assert!(is_conventional(s), "should accept: {s}");
        }
    }

    #[test]
    fn rejects_invalid_subjects() {
        for s in [
            "add a thing",
            "wip: stuff",
            "feat add x",
            "feat: ",
            "feat(): x",
            "FEAT: x",
        ] {
            assert!(!is_conventional(s), "should reject: {s}");
        }
    }
}

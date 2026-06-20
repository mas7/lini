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

    #[test]
    fn types_match_constitution() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
        let line = agents
            .lines()
            .find(|l| l.trim_start().starts_with("Types:"))
            .expect("AGENTS.md has a `Types:` line");
        // Extract the backtick-quoted tokens (odd split indices).
        let mut documented: Vec<String> = line
            .split('`')
            .enumerate()
            .filter(|(i, _)| i % 2 == 1)
            .map(|(_, t)| t.to_string())
            .collect();
        documented.sort();
        let mut declared: Vec<String> = TYPES.iter().map(|s| s.to_string()).collect();
        declared.sort();
        assert_eq!(
            documented, declared,
            "AGENTS.md `Types:` list must equal commit_lint::TYPES"
        );
    }
}

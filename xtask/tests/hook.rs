//! Integration tests for the create-first PreToolUse hook (.claude/hooks/create-first.sh).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};

fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Pipe a JSON payload to the hook with CLAUDE_PROJECT_DIR set; return its exit code.
fn run_hook(json: &str) -> i32 {
    let repo = repo_root();
    let hook = repo.join(".claude/hooks/create-first.sh");
    let mut child = Command::new("bash")
        .arg(&hook)
        .env("CLAUDE_PROJECT_DIR", &repo)
        .current_dir(&repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(json.as_bytes())
        .unwrap();
    child.wait().unwrap().code().unwrap_or(-1)
}

#[test]
fn blocks_absolute_path_to_charterless_crate() {
    let p = repo_root().join("crates/ghost/src/lib.rs");
    assert_eq!(
        run_hook(&format!(
            r#"{{"tool_input":{{"file_path":"{}"}}}}"#,
            p.display()
        )),
        2
    );
}

#[test]
fn blocks_bare_relative_path() {
    assert_eq!(
        run_hook(r#"{"tool_input":{"file_path":"crates/ghost/src/lib.rs"}}"#),
        2
    );
}

#[test]
fn allows_outside_crates() {
    assert_eq!(
        run_hook(r#"{"tool_input":{"file_path":"xtask/src/main.rs"}}"#),
        0
    );
}

#[test]
fn allows_authoring_the_charter_itself() {
    assert_eq!(
        run_hook(r#"{"tool_input":{"file_path":"crates/ghost/AGENTS.md"}}"#),
        0
    );
}

#[test]
fn blocks_multiedit_targeting_charterless_crate() {
    assert_eq!(
        run_hook(r#"{"tool_input":{"edits":[{"file_path":"crates/ghost/src/a.rs"}]}}"#),
        2
    );
}

#[test]
fn allows_malformed_stdin() {
    assert_eq!(run_hook("not json"), 0);
}

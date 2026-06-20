//! `cargo xtask new-crate <name>`: scaffold a crate charter-first and register it in the index.

use anyhow::{bail, Context};
use std::path::Path;

/// A valid Cargo-compatible crate name: lowercase alphanumerics in dash-separated, non-empty segments.
fn is_valid_crate_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('-').all(|seg| {
            !seg.is_empty()
                && seg
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

/// Scaffold a new crate under `<root>/crates/<name>`: Cargo.toml, src/lib.rs, AGENTS.md (from the
/// template), and insert it into the root AGENTS.md "Crate index". Returns an error on failure.
pub fn scaffold(root: &Path, name: &str) -> anyhow::Result<()> {
    if !is_valid_crate_name(name) {
        bail!("invalid crate name `{name}` (must match ^[a-z0-9]+(-[a-z0-9]+)*$)");
    }
    let crate_dir = root.join("crates").join(name);
    if crate_dir.exists() {
        bail!("crate `{name}` already exists");
    }
    std::fs::create_dir_all(crate_dir.join("src")).context("create crate src dir")?;

    let cargo = format!(
        "[package]\nname = \"lini-{name}\"\nversion = \"0.0.0\"\nedition.workspace = true\nlicense.workspace = true\n\n[lints]\nworkspace = true\n"
    );
    std::fs::write(crate_dir.join("Cargo.toml"), cargo).context("write Cargo.toml")?;
    std::fs::write(
        crate_dir.join("src/lib.rs"),
        format!("//! `lini-{name}` — see AGENTS.md for this crate's charter.\n"),
    )
    .context("write src/lib.rs")?;

    let template = root.join("docs/templates/crate-AGENTS.md");
    let charter = std::fs::read_to_string(&template)
        .context("missing docs/templates/crate-AGENTS.md")?
        .replace("<name>", name);
    std::fs::write(crate_dir.join("AGENTS.md"), charter).context("write AGENTS.md")?;

    insert_into_index(root, name)
}

/// Insert `- <name> — crates/<name>/AGENTS.md` under the "Crate index" heading (any level).
fn insert_into_index(root: &Path, name: &str) -> anyhow::Result<()> {
    // Assumes the bullet is not already present (callers guard via `crate_dir.exists()`); this does
    // not dedup, so calling it twice for the same name would append a duplicate bullet.
    let path = root.join("AGENTS.md");
    let body = std::fs::read_to_string(&path).context("read root AGENTS.md")?;
    let line = format!("- {name} \u{2014} crates/{name}/AGENTS.md");
    let mut out = String::new();
    let mut inserted = false;
    for l in body.lines() {
        out.push_str(l);
        out.push('\n');
        // Match the "Crate index" heading at any level (## or ###), matching preflight's parser.
        if l.trim_start().trim_start_matches('#').trim() == "Crate index" && !inserted {
            out.push('\n');
            out.push_str(&line);
            out.push('\n');
            inserted = true;
        }
    }
    if !inserted {
        bail!("root AGENTS.md has no `Crate index` heading");
    }
    std::fs::write(&path, out).context("write root AGENTS.md")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::preflight;
    use std::fs;
    use tempfile::TempDir;

    fn skeleton() -> TempDir {
        let d = TempDir::new().unwrap();
        let root = d.path();
        fs::create_dir_all(root.join("crates")).unwrap();
        fs::create_dir_all(root.join("docs/templates")).unwrap();
        // Real template: banner line + required section headers (mirrors docs/templates/crate-AGENTS.md).
        let mut tmpl = String::from(
            "# `lini-<name>` — Charter\n\n> Copy this file to `crates/<name>/AGENTS.md` and fill every section.\n\n",
        );
        for s in [
            "Purpose",
            "Public API contract",
            "Allowed dependencies",
            "Invariants",
            "Patterns",
            "Anti-patterns",
            "How to extend",
            "Tests",
        ] {
            tmpl.push_str(&format!("## {s}\n\nfill me\n\n"));
        }
        fs::write(root.join("docs/templates/crate-AGENTS.md"), tmpl).unwrap();
        // Mirrors the real Constitution's nested heading structure.
        fs::write(
            root.join("AGENTS.md"),
            "# C\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n",
        )
        .unwrap();
        d
    }

    #[test]
    fn scaffold_pends_until_charter_filled() {
        let d = skeleton();
        let root = d.path();
        scaffold(root, "demo").unwrap();
        assert!(root.join("crates/demo/Cargo.toml").is_file());
        assert!(root.join("crates/demo/src/lib.rs").is_file());
        assert!(root.join("crates/demo/AGENTS.md").is_file());
        // A freshly scaffolded charter still carries the template banner -> preflight flags it
        // (create-first pressure to fill the charter before the crate counts as governed).
        let vs = preflight::check(root);
        assert!(
            vs.iter()
                .any(|v| v.0.contains("demo") && v.0.contains("template")),
            "expected a 'template' violation, got {vs:?}"
        );
        // After the author fills it (removes the banner line), preflight is clean.
        let charter = std::fs::read_to_string(root.join("crates/demo/AGENTS.md")).unwrap();
        let filled: String = charter
            .lines()
            .filter(|l| !l.contains("Copy this file to"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(root.join("crates/demo/AGENTS.md"), filled).unwrap();
        assert_eq!(preflight::check(root), vec![]);
    }

    #[test]
    fn scaffold_twice_errors() {
        let d = skeleton();
        let root = d.path();
        scaffold(root, "demo").unwrap();
        let err = scaffold(root, "demo").unwrap_err();
        assert!(err.to_string().contains("already exists"), "got {err}");
    }

    #[test]
    fn insert_into_index_without_heading_errors() {
        let d = TempDir::new().unwrap();
        std::fs::write(d.path().join("AGENTS.md"), "# C\n\nno index here\n").unwrap();
        let err = insert_into_index(d.path(), "demo").unwrap_err();
        assert!(err.to_string().contains("Crate index"), "got {err}");
    }

    #[test]
    fn rejects_invalid_names() {
        let d = skeleton();
        for bad in [
            "my crate", "feat: x", "name/sub", "--x", "Name", "a--b", "-x", "x-",
        ] {
            assert!(scaffold(d.path(), bad).is_err(), "should reject `{bad}`");
            assert!(
                !d.path().join("crates").join(bad).exists(),
                "must not create dir for `{bad}`"
            );
        }
    }

    #[test]
    fn accepts_valid_names() {
        let d = skeleton();
        for ok in ["core", "text", "source-control", "lsp2"] {
            assert!(scaffold(d.path(), ok).is_ok(), "should accept `{ok}`");
        }
    }
}

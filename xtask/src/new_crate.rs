//! `cargo xtask new-crate <name>`: scaffold a crate charter-first and register it in the index.

use anyhow::{bail, Context};
use std::path::Path;

/// Scaffold a new crate under `<root>/crates/<name>`: Cargo.toml, src/lib.rs, AGENTS.md (from the
/// template), and insert it into the root AGENTS.md "Crate index". Returns an error on failure.
pub fn scaffold(root: &Path, name: &str) -> anyhow::Result<()> {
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
        // Minimal template containing the required section headers.
        let mut tmpl = String::new();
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
    fn scaffold_creates_charter_and_passes_preflight() {
        let d = skeleton();
        let root = d.path();
        scaffold(root, "demo").unwrap();
        assert!(root.join("crates/demo/Cargo.toml").is_file());
        assert!(root.join("crates/demo/src/lib.rs").is_file());
        assert!(root.join("crates/demo/AGENTS.md").is_file());
        // Charter has all required sections, and the crate is now indexed → preflight clean.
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
}

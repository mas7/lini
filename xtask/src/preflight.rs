//! Governance preflight: mechanical enforcement of the governance docs.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Required `## ` section headers every crate charter (`crates/<X>/AGENTS.md`) must contain.
const REQUIRED_CHARTER_SECTIONS: &[&str] = &[
    "Purpose",
    "Public API contract",
    "Allowed dependencies",
    "Invariants",
    "Patterns",
    "Anti-patterns",
    "How to extend",
    "Tests",
];

/// A single governance violation (human-readable).
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Violation(pub String);

/// Entry point for `cargo xtask preflight`.
pub fn run() -> ExitCode {
    let root = workspace_root();
    let violations = check(&root);
    if violations.is_empty() {
        println!("preflight: ok");
        ExitCode::SUCCESS
    } else {
        for v in &violations {
            eprintln!("preflight: {}", v.0);
        }
        eprintln!("preflight: {} violation(s)", violations.len());
        ExitCode::FAILURE
    }
}

/// Pure, testable check: given a repo root, return every governance violation (sorted, stable).
pub fn check(root: &Path) -> Vec<Violation> {
    let mut v = Vec::new();
    check_crate_charters(root, &mut v);
    check_root_index(root, &mut v);
    check_layering(root, &mut v);
    check_package_names(root, &mut v);
    v.sort();
    v
}

fn workspace_root() -> PathBuf {
    // xtask lives at <root>/xtask, so the workspace root is its parent.
    #[allow(
        clippy::expect_used,
        reason = "xtask always lives under the workspace root"
    )]
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live under the workspace root")
        .to_path_buf()
}

fn check_crate_charters(root: &Path, out: &mut Vec<Violation>) {
    let crates_dir = root.join("crates");
    let Ok(entries) = std::fs::read_dir(&crates_dir) else {
        return; // no crates yet — vacuously fine
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.join("Cargo.toml").is_file() {
            continue; // not a crate
        }
        // read_dir entries always have a final path component.
        #[allow(
            clippy::expect_used,
            reason = "read_dir entries always have a final path component"
        )]
        let name = path
            .file_name()
            .expect("read_dir entries always have a final component")
            .to_string_lossy()
            .to_string();
        let charter = path.join("AGENTS.md");
        let Ok(body) = std::fs::read_to_string(&charter) else {
            out.push(Violation(format!(
                "crate `{name}` is missing its charter: crates/{name}/AGENTS.md"
            )));
            continue;
        };
        if body.contains("Copy this file to") {
            out.push(Violation(format!(
                "crate `{name}` charter is still the unfilled template (remove the 'Copy this file to' banner)"
            )));
        }
        let titles = charter_titles(&body);
        for section in REQUIRED_CHARTER_SECTIONS {
            if !titles.contains(*section) {
                out.push(Violation(format!(
                    "crate `{name}` charter is missing required section: ## {section}"
                )));
            }
        }
    }
}

fn check_root_index(root: &Path, out: &mut Vec<Violation>) {
    let agents = root.join("AGENTS.md");
    let Ok(body) = std::fs::read_to_string(&agents) else {
        out.push(Violation("root Constitution AGENTS.md is missing".into()));
        return;
    };

    match index_entries(&body, "Crate index") {
        None => out.push(Violation(
            "root Constitution is missing the `Crate index` section".into(),
        )),
        Some(listed) => reconcile_crates(root, &listed, out),
    }
    match index_entries(&body, "Workflow playbooks") {
        None => out.push(Violation(
            "root Constitution is missing the `Workflow playbooks` section".into(),
        )),
        Some(listed) => reconcile_playbooks(root, &listed, out),
    }
}

/// Index lists a crate ⇒ its charter must exist; a crate on disk ⇒ it must be in the index.
fn reconcile_crates(root: &Path, listed: &[String], out: &mut Vec<Violation>) {
    report_duplicates("crate", listed, out);
    for c in listed {
        if !root.join("crates").join(c).join("AGENTS.md").is_file() {
            out.push(Violation(format!(
                "root index lists crate `{c}` but crates/{c}/AGENTS.md does not exist"
            )));
        }
    }
    if let Ok(entries) = std::fs::read_dir(root.join("crates")) {
        for entry in entries.flatten() {
            if entry.path().join("Cargo.toml").is_file() {
                // read_dir entries always have a final path component.
                let name = entry.file_name().to_string_lossy().to_string();
                if !listed.contains(&name) {
                    out.push(Violation(format!(
                        "crate `{name}` exists but is absent from the root index"
                    )));
                }
            }
        }
    }
}

/// Index lists a playbook ⇒ the file must exist; a *.md on disk ⇒ it must be in the index.
fn reconcile_playbooks(root: &Path, listed: &[String], out: &mut Vec<Violation>) {
    report_duplicates("playbook", listed, out);
    for p in listed {
        if !root
            .join("docs/workflows")
            .join(format!("{p}.md"))
            .is_file()
        {
            out.push(Violation(format!(
                "root index references missing playbook: docs/workflows/{p}.md (`{p}`)"
            )));
        }
    }
    const PLAYBOOK_ALLOWLIST: &[&str] = &["README", "readme"];
    if let Ok(entries) = std::fs::read_dir(root.join("docs/workflows")) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_md = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("md"))
                .unwrap_or(false);
            if !is_md {
                continue;
            }
            #[allow(clippy::expect_used, reason = "*.md paths always have a file stem")]
            let stem = p
                .file_stem()
                .expect("md path has stem")
                .to_string_lossy()
                .to_string();
            if PLAYBOOK_ALLOWLIST.contains(&stem.as_str()) {
                continue;
            }
            if !listed.contains(&stem) {
                out.push(Violation(format!(
                    "playbook `{stem}` exists but is absent from the root index"
                )));
            }
        }
    }
}

/// Collect `- <name> …` bullet entries under the markdown heading whose *title* is `title`,
/// at ANY heading level (`## Crate index`, `### Crate index`, … all match). The section ends at
/// the next markdown heading. Returns `None` if no heading with that title exists — so the caller
/// flags a missing section loudly instead of silently treating it as "zero entries".
/// Each bullet's name is its first token, split on whitespace or em-dash (`- foo — desc` → `foo`).
fn index_entries(body: &str, title: &str) -> Option<Vec<String>> {
    let body = strip_fences(body);
    let mut entries = Vec::new();
    let mut in_section = false;
    let mut found = false;
    for line in body.lines() {
        if let Some(h) = heading_title(line.trim_start()) {
            in_section = h == title;
            found |= in_section;
            continue;
        }
        if in_section {
            if let Some(rest) = line.trim().strip_prefix("- ") {
                let name = rest
                    .split([' ', '\t', '\u{2014}'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !name.is_empty() {
                    entries.push(name.to_string());
                }
            }
        }
    }
    found.then_some(entries)
}

/// If `line` (already left-trimmed) is an ATX markdown heading (`#`…`######` then a space and
/// text), return its trimmed title text; otherwise `None`.
fn heading_title(line: &str) -> Option<&str> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if hashes == 0 {
        return None;
    }
    line[hashes..].strip_prefix(' ').map(str::trim)
}

/// Returns the markdown body with fenced code regions blanked out, so heading/bullet parsing
/// never sees content inside ``` or ~~~ fences.
/// An unterminated fence blanks the rest of the document (fail-closed: a missing index/section
/// then surfaces a loud violation rather than silently passing).
fn strip_fences(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_fence = false;
    for line in body.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            out.push('\n');
            continue;
        }
        if !in_fence {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// The explicit per-crate internal-dependency allow-list, mirroring the AGENTS.md layering arrows.
/// An internal dep NOT in the source crate's allowed set is a violation — even if it points to a
/// lower numeric layer (review H5: the coarse numeric rule let `editor→fs`, `search→text` pass).
/// AGENTS.md §"The layering law" is the source of truth; this table is reconciled against it.
const CRATE_DEPS: &[(&str, &[&str])] = &[
    ("core", &[]),
    ("text", &["core"]),
    ("fs", &["core"]),
    ("config", &["core"]),
    ("syntax", &["core", "text"]),
    ("search", &["core", "fs"]),
    ("commands", &["core", "config"]),
    ("extension", &["core", "config", "commands"]),
    ("editor", &["core", "text", "syntax", "config", "commands"]),
    (
        "workbench",
        // AGENTS.md "L5 workbench → core, all services, editor, extension, gpui"
        // "all services" = fs, config, syntax, search, commands (L1–L2 support crates).
        &[
            "core",
            "text",
            "fs",
            "config",
            "syntax",
            "search",
            "commands",
            "editor",
            "extension",
        ],
    ),
    (
        "lini",
        // AGENTS.md "L6 lini (bin) → workbench, editor, services"
        // "services" = fs, config, syntax, search, commands (L1–L2 support crates).
        &[
            "core",
            "text",
            "fs",
            "config",
            "syntax",
            "search",
            "commands",
            "workbench",
            "editor",
            "extension",
        ],
    ),
];

/// The allowed internal deps for `crate_name`, if it is a known crate.
fn allowed_deps_of(crate_name: &str) -> Option<&'static [&'static str]> {
    CRATE_DEPS
        .iter()
        .find(|(n, _)| *n == crate_name)
        .map(|(_, deps)| *deps)
}

/// The layer index of each workspace crate (L0 lowest). Used as a redundant sanity assertion
/// against the adjacency allow-list in `CRATE_DEPS`; the two tables must agree.
const LAYERS: &[(&str, u8)] = &[
    ("core", 0),
    ("text", 1),
    ("fs", 1),
    ("config", 1),
    ("syntax", 2),
    ("search", 2),
    ("commands", 2),
    ("extension", 3),
    ("editor", 4),
    ("workbench", 5),
    ("lini", 6),
];

fn layer_of(crate_name: &str) -> Option<u8> {
    LAYERS
        .iter()
        .find(|(n, _)| *n == crate_name)
        .map(|(_, l)| *l)
}

/// Assert each crate's internal (`lini-*`) dependencies point to a strictly lower layer, and that
/// each is named in the crate's charter "Allowed dependencies" section (doc<->Cargo drift).
fn check_layering(root: &Path, out: &mut Vec<Violation>) {
    // Load [workspace.dependencies] from the root Cargo.toml so workspace-inherited deps
    // (e.g. `lini-text = { workspace = true }`) can be resolved to their effective package names.
    let workspace_deps: Option<toml::Table> = std::fs::read_to_string(root.join("Cargo.toml"))
        .ok()
        .and_then(|s| s.parse::<toml::Table>().ok())
        .and_then(|t| {
            t.get("workspace")
                .and_then(|w| w.as_table())
                .and_then(|w| w.get("dependencies"))
                .and_then(|d| d.as_table())
                .cloned()
        });

    let Ok(entries) = std::fs::read_dir(root.join("crates")) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(text) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
            continue; // not a crate
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(manifest) = text.parse::<toml::Table>() else {
            out.push(Violation(format!(
                "crate `{name}` Cargo.toml is not valid TOML"
            )));
            continue;
        };
        // Collect internal (`lini-*`) deps across all dependency tables (review H6).
        let mut internal_deps: std::collections::BTreeSet<String> =
            std::collections::BTreeSet::new();
        collect_internal_deps(&manifest, workspace_deps.as_ref(), &mut internal_deps);
        if internal_deps.is_empty() {
            // No internal deps in any table — the layering law has no edge to check here.
            // NOTE (deliberate limitation): a crate absent from LAYERS but with no internal deps
            // is NOT flagged for missing layer membership. This is benign — such a crate
            // participates in no layering edge, and the moment any crate depends on it the
            // `unknown internal crate` arm fires. Pinned by tests below.
            continue;
        }
        // The adjacency allow-list is the primary rule.
        let Some(allowed) = allowed_deps_of(&name) else {
            out.push(Violation(format!(
                "crate `{name}` has internal deps but no entry in CRATE_DEPS (add it)"
            )));
            continue;
        };
        let charter = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap_or_default();
        for internal in &internal_deps {
            let internal = internal.as_str();
            if !allowed.contains(&internal) {
                out.push(Violation(format!(
                    "layering violation: crate `{name}` depends on `{internal}`, which is not allowed (allowed: {allowed:?})"
                )));
            }
            // Redundant numeric sanity check: a strictly-lower layer must still hold for any
            // allowed edge. This can only ever AGREE with the allow-list; a disagreement is a bug
            // in one of the two tables and is surfaced loudly.
            if let (Some(from), Some(to)) = (layer_of(&name), layer_of(internal)) {
                if to >= from {
                    out.push(Violation(format!(
                        "layering sanity: crate `{name}` (L{from}) -> `{internal}` (L{to}) is not strictly downward (CRATE_DEPS and LAYERS disagree)"
                    )));
                }
            }
            // Drift check: the charter must name the dep in its canonical `lini-<name>` form.
            // (review G5: the old bare-substring fallback let an unrelated prose mention pass.)
            if !charter.contains(&format!("lini-{internal}")) {
                out.push(Violation(format!(
                    "crate `{name}` depends on `{internal}` but its charter 'Allowed dependencies' does not mention `lini-{internal}`"
                )));
            }
        }
    }
}

/// Collect every internal (`lini-*`) dependency of a manifest by its *package name*, recursing into
/// `[target.'cfg(..)'.{dependencies,dev-dependencies,build-dependencies}]` as well as the three
/// top-level tables. Each dep resolves to its package name: `package = "lini-…"` when present, else
/// the table key (review H6: `[target.*]` tables and renamed deps both evaded the old scan).
///
/// `workspace_deps` is the parsed `[workspace.dependencies]` table from the root `Cargo.toml`.
/// It is used to resolve workspace-inherited renamed deps: when a dep has `workspace = true` and
/// no local `package` key, the key is looked up in the workspace table to find its effective
/// package name (which may carry a `lini-` prefix that local scan would otherwise miss).
fn collect_internal_deps(
    manifest: &toml::Table,
    workspace_deps: Option<&toml::Table>,
    out: &mut std::collections::BTreeSet<String>,
) {
    /// Scan one `[*dependencies]` table, resolving each entry to its package name.
    /// `workspace_deps`: the `[workspace.dependencies]` table for resolving `workspace = true` entries.
    fn scan_table(
        t: &toml::Table,
        workspace_deps: Option<&toml::Table>,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        for (key, val) in t {
            // Resolve the effective package name.  Priority:
            // 1. Local `package = "…"` → use that directly.
            // 2. `workspace = true` (no local `package`) → look up the key in [workspace.dependencies]
            //    and use ITS `package` value (or the key itself if no `package` there either).
            // 3. Fall back to the table key.
            //
            // This ensures `lini-text = { workspace = true }` in a crate manifest is governed
            // even when the workspace manifest carries the `package` rename; external deps like
            // `ropey = { workspace = true }` have no `lini-` prefix and remain unflagged.
            let is_workspace_inherited = val
                .as_table()
                .and_then(|d| d.get("workspace"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let local_package = val
                .as_table()
                .and_then(|d| d.get("package"))
                .and_then(|p| p.as_str());
            let pkg: &str = if let Some(lp) = local_package {
                // Explicit local `package` always wins.
                lp
            } else if is_workspace_inherited {
                // No local `package`; look in [workspace.dependencies] for this key.
                workspace_deps
                    .and_then(|wd| wd.get(key.as_str()))
                    .and_then(|wv| wv.as_table())
                    .and_then(|wt| wt.get("package"))
                    .and_then(|p| p.as_str())
                    .unwrap_or(key.as_str())
            } else {
                key.as_str()
            };
            if let Some(internal) = pkg.strip_prefix("lini-") {
                out.insert(internal.to_string());
            }
        }
    }
    for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(t) = manifest.get(table_name).and_then(|d| d.as_table()) {
            scan_table(t, workspace_deps, out);
        }
    }
    // Recurse into [target.'cfg(..)'.{...}] tables.
    if let Some(target) = manifest.get("target").and_then(|t| t.as_table()) {
        for cfg in target.values() {
            if let Some(cfg_t) = cfg.as_table() {
                for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
                    if let Some(t) = cfg_t.get(table_name).and_then(|d| d.as_table()) {
                        scan_table(t, workspace_deps, out);
                    }
                }
            }
        }
    }
}

/// Assert that every `crates/<dir>` whose `Cargo.toml` exists declares
/// `[package].name == "lini-<dir>"`.
///
/// The layering engine identifies internal dependencies via
/// `pkg.strip_prefix("lini-")` while looking up allowed deps/layers by
/// directory name.  If a crate's package name diverges from `lini-<dir>` the
/// inbound edges are invisible to the layering law, letting any crate depend
/// on it without governance scrutiny.  This check closes that gap by
/// mechanically enforcing the naming convention stated in AGENTS.md.
fn check_package_names(root: &Path, out: &mut Vec<Violation>) {
    let Ok(entries) = std::fs::read_dir(root.join("crates")) else {
        return; // no crates yet — vacuously fine
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let cargo_toml = dir.join("Cargo.toml");
        if !cargo_toml.is_file() {
            continue; // not a crate
        }
        // read_dir entries always have a final path component.
        #[allow(
            clippy::expect_used,
            reason = "read_dir entries always have a final path component"
        )]
        let dir_name = dir
            .file_name()
            .expect("read_dir entries always have a final component")
            .to_string_lossy()
            .to_string();
        let expected = format!("lini-{dir_name}");
        let Ok(text) = std::fs::read_to_string(&cargo_toml) else {
            // Unreadable Cargo.toml — the layering check already handles this.
            continue;
        };
        let Ok(manifest) = text.parse::<toml::Table>() else {
            // Invalid TOML — the layering check already flags this.
            continue;
        };
        let pkg_name = manifest
            .get("package")
            .and_then(|p| p.as_table())
            .and_then(|t| t.get("name"))
            .and_then(|n| n.as_str());
        // Binary-crate exception: a crate that is a pure `[[bin]]` (no `[lib]`) is allowed
        // to carry `name = "<dir_name>"` instead of `"lini-<dir_name>"`.  The product binary
        // `crates/lini` is the canonical example: its package name is `lini`, not `lini-lini`.
        let is_pure_bin = manifest.get("bin").is_some() && manifest.get("lib").is_none();
        let name_matches = match pkg_name {
            Some(found) => found == expected || (is_pure_bin && found == dir_name),
            None => false,
        };
        if name_matches {
            // Correct — no violation.
        } else {
            match pkg_name {
                Some(found) => {
                    out.push(Violation(format!(
                        "crate `{dir_name}` package name mismatch: found `{found}`, expected `{expected}` (crates/<dir> must be named lini-<dir>)"
                    )));
                }
                None => {
                    out.push(Violation(format!(
                        "crate `{dir_name}` Cargo.toml is missing `[package].name` (expected `{expected}`)"
                    )));
                }
            }
        }
    }
}

/// Test/helper entry point: run only the layering check.
#[cfg(test)]
pub(crate) fn check_layering_only(root: &Path) -> Vec<Violation> {
    let mut v = Vec::new();
    check_layering(root, &mut v);
    v
}

/// The set of real ATX heading titles in a (fence-stripped) charter body.
fn charter_titles(body: &str) -> std::collections::BTreeSet<String> {
    let stripped = strip_fences(body);
    stripped
        .lines()
        .filter_map(|l| heading_title(l.trim_start()).map(str::to_string))
        .collect()
}

/// Report any value that appears more than once in `listed`.
fn report_duplicates(kind: &str, listed: &[String], out: &mut Vec<Violation>) {
    let mut seen = std::collections::BTreeSet::new();
    let mut dup = std::collections::BTreeSet::new();
    for x in listed {
        if !seen.insert(x) {
            dup.insert(x.clone());
        }
    }
    for x in dup {
        out.push(Violation(format!(
            "root index lists {kind} `{x}` more than once (duplicate)"
        )));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// A charter body containing all required sections.
    fn full_charter() -> String {
        REQUIRED_CHARTER_SECTIONS
            .iter()
            .map(|s| format!("## {s}\n\nbody\n"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Build a fixture repo: a crate dir (with Cargo.toml) and an optional charter body,
    /// plus a root AGENTS.md whose index lists the given crates and playbooks.
    fn fixture(
        crates: &[(&str, Option<&str>)],
        index_crates: &[&str],
        index_playbooks: &[&str],
    ) -> TempDir {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        for (name, charter) in crates {
            let cdir = root.join("crates").join(name);
            fs::create_dir_all(&cdir).unwrap();
            fs::write(
                cdir.join("Cargo.toml"),
                format!("[package]\nname = \"lini-{name}\"\n"),
            )
            .unwrap();
            if let Some(body) = charter {
                fs::write(cdir.join("AGENTS.md"), body).unwrap();
            }
        }
        for pb in index_playbooks {
            let wdir = root.join("docs/workflows");
            fs::create_dir_all(&wdir).unwrap();
            fs::write(wdir.join(format!("{pb}.md")), "playbook\n").unwrap();
        }
        let mut agents = String::from("# Constitution\n\n## Index\n\n### Crate index\n");
        for c in index_crates {
            agents.push_str(&format!("- {c} — crates/{c}/AGENTS.md\n"));
        }
        agents.push_str("\n### Workflow playbooks\n");
        for p in index_playbooks {
            agents.push_str(&format!("- {p} — docs/workflows/{p}.md\n"));
        }
        fs::write(root.join("AGENTS.md"), agents).unwrap();
        dir
    }

    #[test]
    fn empty_skeleton_passes() {
        // No crates; one playbook listed and present. This is the Phase 0 gate shape.
        let d = fixture(&[], &[], &["add-a-crate"]);
        assert_eq!(check(d.path()), vec![]);
    }

    #[test]
    fn missing_charter_is_violation() {
        let d = fixture(&[("foo", None)], &["foo"], &[]);
        let vs = check(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("foo") && v.0.contains("AGENTS.md")),
            "got {vs:?}"
        );
    }

    #[test]
    fn charter_missing_section_is_violation() {
        let partial = "## Purpose\n\nbody\n"; // missing the other 7 sections
        let d = fixture(&[("foo", Some(partial))], &["foo"], &[]);
        let vs = check(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("foo") && v.0.contains("Tests")),
            "got {vs:?}"
        );
    }

    #[test]
    fn complete_charter_listed_in_index_passes() {
        let body = full_charter();
        let d = fixture(&[("foo", Some(&body))], &["foo"], &[]);
        assert_eq!(check(d.path()), vec![]);
    }

    #[test]
    fn crate_absent_from_index_is_violation() {
        let body = full_charter();
        let d = fixture(&[("foo", Some(&body))], &[], &[]); // crate exists but index omits it
        let vs = check(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("foo") && v.0.contains("index")),
            "got {vs:?}"
        );
    }

    #[test]
    fn index_references_missing_playbook_is_violation() {
        let d_index_only = fixture(&[], &[], &[]);
        // Rewrite AGENTS.md to reference a playbook file that does not exist.
        let root = d_index_only.path();
        std::fs::write(
            root.join("AGENTS.md"),
            "# C\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n- ghost — docs/workflows/ghost.md\n",
        )
        .unwrap();
        let vs = check(root);
        assert!(vs.iter().any(|v| v.0.contains("ghost")), "got {vs:?}");
    }

    #[test]
    fn missing_index_section_is_violation() {
        let d = TempDir::new().unwrap();
        std::fs::write(d.path().join("AGENTS.md"), "# C\n\nno index here\n").unwrap();
        let vs = check(d.path());
        assert!(vs.iter().any(|v| v.0.contains("Crate index")), "got {vs:?}");
        assert!(
            vs.iter().any(|v| v.0.contains("Workflow playbooks")),
            "got {vs:?}"
        );
    }

    #[test]
    fn substring_heading_does_not_satisfy_section() {
        let mut body = String::from("## Purposefully wrong\n\nx\n");
        for s in [
            "Public API contract",
            "Allowed dependencies",
            "Invariants",
            "Patterns",
            "Anti-patterns",
            "How to extend",
            "Tests",
        ] {
            body.push_str(&format!("## {s}\n\nx\n"));
        }
        let d = fixture(&[("foo", Some(&body))], &["foo"], &[]);
        let vs = check(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("foo") && v.0.contains("Purpose")),
            "got {vs:?}"
        );
    }

    #[test]
    fn unfilled_template_charter_is_rejected() {
        let mut body = String::from("# `lini-foo` — Charter\n\n> Copy this file to `crates/<name>/AGENTS.md` and fill every section.\n\n");
        for s in REQUIRED_CHARTER_SECTIONS {
            body.push_str(&format!("## {s}\n\n\n"));
        }
        let d = fixture(&[("foo", Some(&body))], &["foo"], &[]);
        let vs = check(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("foo") && v.0.contains("template")),
            "got {vs:?}"
        );
    }

    #[test]
    fn fenced_index_heading_is_ignored() {
        let d = TempDir::new().unwrap();
        std::fs::write(
            d.path().join("AGENTS.md"),
            "# C\n\n```\n## Crate index\n- ghost — crates/ghost/AGENTS.md\n```\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n",
        ).unwrap();
        let vs = check(d.path());
        assert!(
            !vs.iter().any(|v| v.0.contains("ghost")),
            "fenced heading leaked: {vs:?}"
        );
    }

    #[test]
    fn duplicate_index_entry_is_flagged() {
        let d = TempDir::new().unwrap();
        std::fs::write(
            d.path().join("AGENTS.md"),
            "# C\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n- add-a-crate — docs/workflows/add-a-crate.md\n- add-a-crate — docs/workflows/add-a-crate.md\n",
        ).unwrap();
        std::fs::create_dir_all(d.path().join("docs/workflows")).unwrap();
        std::fs::write(d.path().join("docs/workflows/add-a-crate.md"), "x").unwrap();
        let vs = check(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("duplicate") && v.0.contains("add-a-crate")),
            "got {vs:?}"
        );
    }

    fn crate_with_dep(root: &std::path::Path, name: &str, deps: &[&str]) {
        let cdir = root.join("crates").join(name);
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        let mut cargo =
            format!("[package]\nname = \"lini-{name}\"\nversion=\"0.0.0\"\n\n[dependencies]\n");
        for d in deps {
            cargo.push_str(&format!("lini-{d} = {{ path = \"../{d}\" }}\n"));
        }
        std::fs::write(cdir.join("Cargo.toml"), cargo).unwrap();
        // Charter with all required sections; the deps ARE named under "Allowed dependencies"
        // so the doc<->Cargo drift check is satisfied and only LAYERING is under test.
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\n"));
            if *s == "Allowed dependencies" {
                for d in deps {
                    charter.push_str(&format!("- lini-{d}\n"));
                }
                charter.push('\n');
            } else {
                charter.push_str("body\n\n");
            }
        }
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
    }

    #[test]
    fn forbidden_sideways_layer_edge_is_flagged() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "config", &["text"]); // L1 -> L1 is forbidden
        crate_with_dep(root, "text", &["core"]); // L1 -> L0 is allowed
        let vs = check_layering_only(root);
        assert!(
            vs.iter()
                .any(|v| v.0.contains("config") && v.0.contains("text")),
            "got {vs:?}"
        );
        // The legal `text→core` edge must not appear as a violation on its own (the config→text
        // violation message mentions "core" in the allowed-list printout, so filter to violations
        // whose subject crate is "text" specifically).
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("crate `text`") && v.0.contains("core")),
            "legal edge flagged: {vs:?}"
        );
    }

    #[test]
    fn dep_missing_from_charter_is_flagged() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        // text depends on core in Cargo.toml but its charter omits it:
        let cdir = root.join("crates/text");
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        std::fs::write(cdir.join("Cargo.toml"), "[package]\nname=\"lini-text\"\nversion=\"0.0.0\"\n\n[dependencies]\nlini-core = { path = \"../core\" }\n").unwrap();
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\nbody\n\n"));
        } // no mention of core
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
        let vs = check_layering_only(root);
        assert!(
            vs.iter()
                .any(|v| v.0.contains("text") && v.0.contains("charter")),
            "got {vs:?}"
        );
    }

    #[test]
    fn dev_dependency_upward_edge_is_flagged() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "text", &[]); // L1
                                           // core (L0) DEV-depends on text (L1): an upward edge, even in dev-deps, is forbidden.
        let cdir = root.join("crates/core");
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        std::fs::write(
            cdir.join("Cargo.toml"),
            "[package]\nname=\"lini-core\"\nversion=\"0.0.0\"\n\n[dev-dependencies]\nlini-text = { path = \"../text\" }\n",
        ).unwrap();
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\n"));
            if *s == "Allowed dependencies" {
                charter.push_str("- lini-text\n\n");
            } else {
                charter.push_str("body\n\n");
            }
        }
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
        let vs = check_layering_only(root);
        assert!(
            vs.iter().any(|v| v.0.contains("core")
                && v.0.contains("text")
                && v.0.contains("not allowed")),
            "got {vs:?}"
        );
    }

    #[test]
    fn unregistered_crate_with_internal_dep_is_flagged() {
        let d = TempDir::new().unwrap();
        crate_with_dep(d.path(), "core", &[]);
        crate_with_dep(d.path(), "mystery", &["core"]); // not in LAYERS, has an internal dep
        let vs = check_layering_only(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("mystery") && v.0.contains("CRATE_DEPS")),
            "got {vs:?}"
        );
    }

    #[test]
    fn leaf_crate_absent_from_layers_without_internal_deps_is_not_flagged() {
        let d = TempDir::new().unwrap();
        crate_with_dep(d.path(), "mystery", &[]); // not in LAYERS, no internal deps -> deferral
        let vs = check_layering_only(d.path());
        assert!(!vs.iter().any(|v| v.0.contains("mystery")), "got {vs:?}");
    }

    #[test]
    fn forbidden_per_crate_edge_editor_to_fs_is_flagged() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "fs", &["core"]);
        // editor is allowed core/text/syntax/commands, NOT fs — even though fs is a lower layer.
        crate_with_dep(root, "editor", &["core", "fs"]);
        let vs = check_layering_only(root);
        assert!(
            vs.iter().any(|v| v.0.contains("editor")
                && v.0.contains("fs")
                && v.0.contains("not allowed")),
            "got {vs:?}"
        );
    }

    #[test]
    fn target_specific_internal_dep_is_governed() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "text", &[]); // L1
                                           // core (L0) hides an upward dep on text under a [target.*] table.
        let cdir = root.join("crates/core");
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        std::fs::write(
            cdir.join("Cargo.toml"),
            "[package]\nname=\"lini-core\"\nversion=\"0.0.0\"\n\n[target.'cfg(unix)'.dependencies]\nlini-text = { path = \"../text\" }\n",
        ).unwrap();
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\n"));
            if *s == "Allowed dependencies" {
                charter.push_str("- lini-text\n\n");
            } else {
                charter.push_str("body\n\n");
            }
        }
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
        let vs = check_layering_only(root);
        assert!(
            vs.iter()
                .any(|v| v.0.contains("core") && v.0.contains("text")),
            "target-table evasion missed: {vs:?}"
        );
    }

    #[test]
    fn renamed_internal_dep_is_governed() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "text", &[]); // L1
                                           // core depends on text but renames the table key to hide the lini- prefix.
        let cdir = root.join("crates/core");
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        std::fs::write(
            cdir.join("Cargo.toml"),
            "[package]\nname=\"lini-core\"\nversion=\"0.0.0\"\n\n[dependencies]\nrenamed = { package = \"lini-text\", path = \"../text\" }\n",
        ).unwrap();
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\n"));
            if *s == "Allowed dependencies" {
                charter.push_str("- lini-text\n\n");
            } else {
                charter.push_str("body\n\n");
            }
        }
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
        let vs = check_layering_only(root);
        assert!(
            vs.iter()
                .any(|v| v.0.contains("core") && v.0.contains("text")),
            "rename evasion missed: {vs:?}"
        );
    }

    #[test]
    fn forbidden_per_crate_edge_search_to_text_is_flagged() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "text", &["core"]);
        // search is allowed core/fs, NOT text.
        crate_with_dep(root, "search", &["core", "text"]);
        let vs = check_layering_only(root);
        assert!(
            vs.iter().any(|v| v.0.contains("search")
                && v.0.contains("text")
                && v.0.contains("not allowed")),
            "got {vs:?}"
        );
    }

    #[test]
    fn allowed_per_crate_edge_text_to_core_passes() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "text", &["core"]);
        let vs = check_layering_only(root);
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("text") && v.0.contains("core")),
            "got {vs:?}"
        );
    }

    /// Build a temp root with a workspace Cargo.toml declaring [workspace.dependencies],
    /// and a crate whose Cargo.toml uses `{ workspace = true }` to inherit a dep.
    /// `ws_deps_toml` is the body of the `[workspace.dependencies]` table (key = value lines).
    /// `crate_cargo_deps_toml` is the body of the `[dependencies]` table in the crate manifest.
    fn fixture_with_workspace_deps(
        ws_deps_toml: &str,
        crate_cargo_deps_toml: &str,
        crate_name: &str,
        charter_dep_mention: Option<&str>,
    ) -> TempDir {
        let d = TempDir::new().unwrap();
        let root = d.path();
        // Workspace Cargo.toml
        let ws_toml = format!(
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\n{ws_deps_toml}\n"
        );
        std::fs::write(root.join("Cargo.toml"), ws_toml).unwrap();
        // Crate directory
        let cdir = root.join("crates").join(crate_name);
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        let crate_toml = format!(
            "[package]\nname = \"lini-{crate_name}\"\nversion=\"0.0.0\"\n\n[dependencies]\n{crate_cargo_deps_toml}\n"
        );
        std::fs::write(cdir.join("Cargo.toml"), crate_toml).unwrap();
        // Charter
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\n"));
            if *s == "Allowed dependencies" {
                if let Some(mention) = charter_dep_mention {
                    charter.push_str(&format!("- {mention}\n\n"));
                } else {
                    charter.push_str("body\n\n");
                }
            } else {
                charter.push_str("body\n\n");
            }
        }
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
        d
    }

    #[test]
    fn workspace_inherited_renamed_internal_dep_is_governed() {
        // Workspace manifest: `text = { package = "lini-text", path = "../text" }`
        // Crate manifest: `text = { workspace = true }` (no local `package` key)
        // Without Fix 3, scan_table sees key="text", no local package → pkg="text" → no lini- prefix → missed.
        // With Fix 3, it looks up "text" in [workspace.dependencies], finds package="lini-text" → governs it.
        let ws_deps = r#"text = { package = "lini-text", path = "../text" }"#;
        let crate_deps = r#"text = { workspace = true }"#;
        // core (L0) must NOT depend on text (L1): this is an upward violation.
        let d = fixture_with_workspace_deps(ws_deps, crate_deps, "core", Some("lini-text"));
        let vs = check_layering_only(d.path());
        assert!(
            vs.iter()
                .any(|v| v.0.contains("core") && v.0.contains("text")),
            "workspace-inherited rename evasion missed: {vs:?}"
        );
    }

    #[test]
    fn workspace_inherited_external_dep_is_not_flagged() {
        // `ropey = { workspace = true }` — workspace manifest has `ropey = "1.6"` (no `lini-` prefix).
        // This must NOT be flagged as an internal dep.
        let ws_deps = r#"ropey = "1.6""#;
        let crate_deps = r#"ropey = { workspace = true }"#;
        // Use "core" which has no internal deps here — so the only things to check are the external ones.
        let d = fixture_with_workspace_deps(ws_deps, crate_deps, "core", None);
        let vs = check_layering_only(d.path());
        assert!(
            !vs.iter().any(|v| v.0.contains("ropey")),
            "external workspace dep falsely flagged: {vs:?}"
        );
    }

    #[test]
    fn uppercase_md_orphan_is_flagged_and_readme_is_ignored() {
        let d = TempDir::new().unwrap();
        std::fs::write(
            d.path().join("AGENTS.md"),
            "# C\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n",
        )
        .unwrap();
        let w = d.path().join("docs/workflows");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("ghost.MD"), "x").unwrap();
        std::fs::write(w.join("README.md"), "x").unwrap();
        let vs = check(d.path());
        assert!(
            vs.iter().any(|v| v.0.contains("ghost")),
            "uppercase orphan missed: {vs:?}"
        );
        assert!(
            !vs.iter().any(|v| v.0.contains("README")),
            "README falsely flagged: {vs:?}"
        );
    }

    #[test]
    fn editor_may_depend_on_core_and_text() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "text", &["core"]);
        crate_with_dep(root, "editor", &["core", "text"]); // the Phase-2 editor edge set
        let vs = check_layering_only(root);
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("editor") && v.0.contains("not allowed")),
            "editor->core,text should be allowed, got {vs:?}"
        );
    }

    #[test]
    fn editor_may_not_depend_on_fs() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "fs", &["core"]);
        crate_with_dep(root, "editor", &["core", "fs"]); // fs is NOT in editor's allowed set
        let vs = check_layering_only(root);
        assert!(
            vs.iter().any(|v| v.0.contains("editor")
                && v.0.contains("fs")
                && v.0.contains("not allowed")),
            "got {vs:?}"
        );
    }

    #[test]
    fn lini_may_depend_on_editor() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "text", &["core"]);
        crate_with_dep(root, "editor", &["core", "text"]);
        crate_with_dep(root, "lini", &["editor"]); // the Phase-2 binary edge
        let vs = check_layering_only(root);
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("lini") && v.0.contains("not allowed")),
            "lini->editor should be allowed, got {vs:?}"
        );
    }

    #[test]
    fn bare_substring_does_not_satisfy_drift_check() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        // `text` depends on `core`, but its charter mentions "core" only in unrelated prose
        // ("the core idea"), never as `lini-core`. The tightened check must still flag drift.
        let cdir = root.join("crates/text");
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        std::fs::write(cdir.join("Cargo.toml"), "[package]\nname=\"lini-text\"\nversion=\"0.0.0\"\n\n[dependencies]\nlini-core = { path = \"../core\" }\n").unwrap();
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS {
            charter.push_str(&format!("## {s}\n\n"));
            if *s == "Allowed dependencies" {
                charter.push_str("the core idea is purity\n\n"); // bare "core" in prose, NOT lini-core
            } else {
                charter.push_str("body\n\n");
            }
        }
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
        let vs = check_layering_only(root);
        assert!(
            vs.iter()
                .any(|v| v.0.contains("text") && v.0.contains("charter")),
            "bare-substring drift evasion missed: {vs:?}"
        );
    }

    #[test]
    fn config_may_depend_on_core_only() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "config", &["core"]); // L1 -> L0 allowed
        let vs = check_layering_only(root);
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("crate `config`") && v.0.contains("not allowed")),
            "config->core should be allowed, got {vs:?}"
        );
    }

    #[test]
    fn editor_may_depend_on_config_but_syntax_may_not() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "text", &["core"]);
        crate_with_dep(root, "config", &["core"]);
        crate_with_dep(root, "syntax", &["core", "text"]);
        crate_with_dep(root, "editor", &["core", "text", "syntax", "config"]); // D6: config allowed
        let vs = check_layering_only(root);
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("crate `editor`") && v.0.contains("not allowed")),
            "editor->config should be allowed (spec D6), got {vs:?}"
        );
        // syntax must NOT be allowed to depend on config (theme-agnostic).
        crate_with_dep(root, "syntax", &["core", "text", "config"]);
        let vs2 = check_layering_only(root);
        assert!(
            vs2.iter().any(|v| v.0.contains("crate `syntax`")
                && v.0.contains("config")
                && v.0.contains("not allowed")),
            "syntax->config must be forbidden, got {vs2:?}"
        );
    }

    #[test]
    fn extension_occupies_the_l3_slot_with_core_config_commands() {
        // Pin the `extension` crate's governed position: layer 3, allowed deps exactly
        // {core, config, commands}, and the upward edge into it (commands -> extension) forbidden.
        assert_eq!(layer_of("extension"), Some(3), "extension is L3 (spec §3)");
        let allowed = allowed_deps_of("extension").expect("extension must be in CRATE_DEPS");
        assert_eq!(
            allowed,
            &["core", "config", "commands"],
            "extension's allowed deps are exactly core/config/commands"
        );

        // The allowed downward edges hold end-to-end through the layering engine.
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "config", &["core"]);
        crate_with_dep(root, "commands", &["core", "config"]);
        crate_with_dep(root, "extension", &["core", "config", "commands"]);
        let vs = check_layering_only(root);
        assert!(
            !vs.iter()
                .any(|v| v.0.contains("crate `extension`") && v.0.contains("not allowed")),
            "extension->core,config,commands must be allowed, got {vs:?}"
        );

        // The upward edge `commands -> extension` is forbidden: extension (L3) sits ABOVE
        // commands (L2), so commands must never depend on it.
        crate_with_dep(root, "commands", &["core", "config", "extension"]);
        let vs_up = check_layering_only(root);
        assert!(
            vs_up.iter().any(|v| v.0.contains("crate `commands`")
                && v.0.contains("extension")
                && v.0.contains("not allowed")),
            "commands->extension must be forbidden (upward edge), got {vs_up:?}"
        );
    }

    // ── package-name convention tests ─────────────────────────────────────────

    fn write_cargo_toml(root: &std::path::Path, dir: &str, pkg_name: &str) {
        let cdir = root.join("crates").join(dir);
        fs::create_dir_all(&cdir).unwrap();
        fs::write(
            cdir.join("Cargo.toml"),
            format!("[package]\nname = \"{pkg_name}\"\nversion = \"0.0.0\"\n"),
        )
        .unwrap();
    }

    #[test]
    fn correctly_named_crate_passes_package_name_check() {
        let d = TempDir::new().unwrap();
        write_cargo_toml(d.path(), "foo", "lini-foo");
        let mut v = Vec::new();
        check_package_names(d.path(), &mut v);
        assert!(
            v.is_empty(),
            "correctly named crate should not trigger a violation, got {v:?}"
        );
    }

    #[test]
    fn crate_missing_lini_prefix_is_flagged() {
        let d = TempDir::new().unwrap();
        write_cargo_toml(d.path(), "foo", "foo"); // name="foo", expected "lini-foo"
        let mut v = Vec::new();
        check_package_names(d.path(), &mut v);
        assert!(
            v.iter().any(|viol| viol.0.contains("foo")
                && viol.0.contains("lini-foo")
                && viol.0.contains("mismatch")),
            "missing lini- prefix should be flagged, got {v:?}"
        );
    }

    #[test]
    fn crate_with_wrong_dir_in_name_is_flagged() {
        let d = TempDir::new().unwrap();
        // dir is "foo" but package name is "lini-bar"
        write_cargo_toml(d.path(), "foo", "lini-bar");
        let mut v = Vec::new();
        check_package_names(d.path(), &mut v);
        assert!(
            v.iter().any(|viol| viol.0.contains("foo")
                && viol.0.contains("lini-bar")
                && viol.0.contains("lini-foo")
                && viol.0.contains("mismatch")),
            "wrong dir suffix in name should be flagged, got {v:?}"
        );
    }
}

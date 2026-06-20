# Lini Phase 0.5 — Governance Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the governance scaffold *mechanically* enforce every rule the Constitution claims (layering, no-`unwrap`, rustdoc, charter-authored, coverage) and close the audit's robustness gaps, before Phase 1 builds the first real crates.

**Architecture:** Tighten `[workspace.lints]`, stage shared deps, harden `xtask` (`preflight` parser + new checks, `new-crate` validation, `coverage`/`bench`), harden the create-first hook + add its first tests, harden CI, and reconcile docs with what actually runs. Pure tooling/docs — no feature crates.

**Tech Stack:** Rust (xtask), clippy restriction lints, `toml` + `anyhow` (xtask), `cargo-llvm-cov`, `criterion`, GitHub Actions, bash hook.

**Spec:** [`docs/superpowers/specs/2026-06-20-lini-phase0_5-governance-hardening-design.md`](../specs/2026-06-20-lini-phase0_5-governance-hardening-design.md). **Audit:** [`docs/superpowers/reviews/2026-06-20-phase0-audit.md`](../reviews/2026-06-20-phase0-audit.md).

---

## Conventions

- **Branch:** `harden/governance-scaffold` (already created off `main`).
- **Commits:** Conventional Commits; **append** the trailer `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>` to every commit. No `--no-verify`, no force-push.
- **TDD:** for `xtask` logic, write the failing test first. For lint/config changes, the "test" is `cargo clippy -D warnings` / `cargo xtask check`.
- The create-first hook is now active for this session; none of these tasks edit files under `crates/`, so it will not interfere.

## File structure touched

| Path | Change |
|---|---|
| `Cargo.toml` | `[workspace.lints]` (clippy unwrap/expect, rust missing_docs); `[workspace.dependencies]`. |
| `rust-toolchain.toml` | add `llvm-tools-preview`. |
| `xtask/Cargo.toml` | add `anyhow`, `toml`; (dev) nothing new. |
| `xtask/src/main.rs` | anyhow at edges; add `coverage`/`bench` subcommands; usage strings. |
| `xtask/src/preflight.rs` | charter-authored validation; fence-aware parser; index integrity; layering dep-graph guard. |
| `xtask/src/new_crate.rs` | name validation; anyhow; fence-aware inserter. |
| `xtask/src/commit_lint.rs` | (test) cross-check `TYPES` vs AGENTS.md. |
| `xtask/src/coverage.rs`, `xtask/src/bench.rs` | new subcommands. |
| `xtask/tests/hook.rs` | first create-first hook tests. |
| `.claude/hooks/create-first.sh` | canonicalize path; `/AGENTS.md` exempt; MultiEdit/NotebookEdit. |
| `.github/workflows/ci.yml` | env-indirect base_ref; permissions; SHA-pin; coverage step; pin mdbook. |
| `.github/dependabot.yml`, `.github/CODEOWNERS`, `SECURITY.md`, `.github/pull_request_template.md`, `assets/.gitkeep` | repo hygiene. |
| `AGENTS.md`, `README.md`, `CLAUDE.md`, `docs/workflows/add-a-language.md`, the umbrella spec | doc reconciliation. |

---

## Task 1: Workspace lints, shared deps, toolchain component

**Files:** Modify `Cargo.toml`, `rust-toolchain.toml`. This task *adds the gates*; it is expected to make `cargo clippy -D warnings` FAIL (Task 2 fixes xtask). Commit only after Task 2 — so this task ends "RED, as expected".

- [ ] **Step 1: Add lints and shared deps to `Cargo.toml`**

Replace the file contents with:
```toml
[workspace]
resolver = "2"
members = ["xtask", "crates/*"]

[workspace.package]
edition = "2021"
license = "MIT"
repository = "https://github.com/lini-ide/lini"

[workspace.lints.clippy]
all = "warn"
unwrap_used = "deny"
expect_used = "deny"

[workspace.lints.rust]
missing_docs = "warn"

# Pinned shared dependencies — staged for the Phase 1 `core`/`text` crates.
# (No crate consumes them yet.)
[workspace.dependencies]
ropey = "1.6"
unicode-segmentation = "1.12"
thiserror = "2.0"
anyhow = "1.0"
toml = "0.8"
proptest = "1.5"
criterion = "0.5"
```

- [ ] **Step 2: Add the coverage toolchain component**

Edit `rust-toolchain.toml` so `components` includes `llvm-tools-preview`:
```toml
[toolchain]
channel = "1.93.0"
components = ["rustfmt", "clippy", "llvm-tools-preview"]
```

- [ ] **Step 3: Confirm the new gate fails on xtask (RED)**

Run: `cargo clippy --workspace --all-targets -- -D warnings`
Expected: FAIL — `unwrap_used`/`expect_used` errors at `xtask/src/main.rs:18`, `main.rs:56`, `preflight.rs` (workspace_root `expect`, `file_name().unwrap()`, `file_stem().unwrap()`). This confirms the lints are active. Do NOT commit yet — Task 2 makes it green.

---

## Task 2: Make `xtask` Constitution-compliant (unwrap/expect + anyhow)

**Files:** Modify `xtask/Cargo.toml`, `xtask/src/main.rs`, `xtask/src/new_crate.rs`, `xtask/src/preflight.rs`.

- [ ] **Step 1: Add `anyhow` + `toml` to `xtask/Cargo.toml`**

Add under `[dependencies]` (create the section if absent; keep `[dev-dependencies] tempfile`):
```toml
[dependencies]
anyhow = { workspace = true }
toml = { workspace = true }
```

- [ ] **Step 2: Guard the legitimate-invariant `unwrap`/`expect` sites**

In `xtask/src/main.rs`, replace both `root.parent().unwrap()` calls (lines ~18 and ~56) with an `expect` carrying the invariant, and allow the lint with a reason. At the top of `main.rs` after the `use`, these two sites become:
```rust
// in main(), the new-crate arm:
                let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                #[allow(clippy::expect_used, reason = "xtask always lives under the workspace root")]
                let root = root.parent().expect("xtask is under the workspace root");
```
```rust
// in cmd_book():
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    #[allow(clippy::expect_used, reason = "xtask always lives under the workspace root")]
    let book = root
        .parent()
        .expect("xtask is under the workspace root")
        .join("docs/book");
```

In `xtask/src/preflight.rs`, the three sites get a reason-annotated allow:
- `workspace_root()` — the existing `.expect("xtask must live under the workspace root")`: add above it `#[allow(clippy::expect_used, reason = "xtask always lives under the workspace root")]`.
- `check_crate_charters` — `path.file_name().unwrap()`: replace with `.expect("read_dir entries always have a final component")` and annotate the enclosing `let name = ...` with `#[allow(clippy::expect_used, reason = "read_dir entries always have a final path component")]`.
- `reconcile_playbooks` — `p.file_stem().unwrap()`: same treatment with reason `"*.md paths always have a file stem"`.

(Apply `#[allow(...)]` to the statement, e.g. directly above the `let name = ...` / `let stem = ...` line.)

- [ ] **Step 3: Convert `new_crate` errors to `anyhow`**

In `xtask/src/new_crate.rs`, change `scaffold` and `insert_into_index` signatures from `Result<(), String>` to `anyhow::Result<()>`, replace `.map_err(|e| e.to_string())?` with `.context(...)?` / `?`, and `return Err("...".into())` with `anyhow::bail!("...")`. Top of file:
```rust
use anyhow::{bail, Context};
use std::path::Path;
```
Example conversions:
```rust
pub fn scaffold(root: &Path, name: &str) -> anyhow::Result<()> {
    let crate_dir = root.join("crates").join(name);
    if crate_dir.exists() {
        bail!("crate `{name}` already exists");
    }
    std::fs::create_dir_all(crate_dir.join("src")).context("create crate src dir")?;
    // ... .context("write Cargo.toml")? etc. on each fs call ...
    insert_into_index(root, name)
}
```
```rust
fn insert_into_index(root: &Path, name: &str) -> anyhow::Result<()> {
    // ...
    if !inserted {
        bail!("root AGENTS.md has no `Crate index` heading");
    }
    std::fs::write(&path, out).context("write AGENTS.md")
}
```
Keep the existing `#[cfg(test)]` tests; `scaffold(...).unwrap()` in tests still works (test modules are exempt — see Step 5). Update the test `insert_into_index_without_heading_errors` to assert via `unwrap_err().to_string().contains("Crate index")`.

In `xtask/src/main.rs`, the `new-crate` arm already matches `Ok(())`/`Err(e)`; change the error print to show the anyhow chain: `eprintln!("new-crate: {e:#}");`.

- [ ] **Step 4: Exempt test modules from the restriction lints**

`unwrap`/`expect` are fine in tests. Add to the top of each `#[cfg(test)] mod tests` in `preflight.rs`, `new_crate.rs`, and `commit_lint.rs`:
```rust
    #![allow(clippy::unwrap_used, clippy::expect_used)]
```
(as the first line inside the `mod tests { ... }`).

- [ ] **Step 5: Verify green**

Run:
```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo xtask check
```
Expected: both clean; `cargo xtask check` ends `preflight: ok`, exit 0. (If `missing_docs` flags an undocumented `pub` item in xtask, add a `///` doc comment — every `pub` fn already has one; a `pub struct Violation` field is exempt.)

- [ ] **Step 6: Commit (Tasks 1 + 2 together)**

```bash
git add Cargo.toml rust-toolchain.toml xtask
git commit -m "chore(xtask): enforce no-unwrap/expect + missing_docs lints; adopt anyhow; stage workspace deps"
```

---

## Task 3: Preflight robustness — charter-authored validation, fence-aware parser, index integrity

**Files:** Modify `xtask/src/preflight.rs` (+ its tests). TDD: add the failing tests first, then fix. Read the current `preflight.rs` before editing.

- [ ] **Step 1: Add failing tests for the three gaps**

Add these tests inside `#[cfg(test)] mod tests` in `preflight.rs`:
```rust
    #[test]
    fn substring_heading_does_not_satisfy_section() {
        // "## Purposefully wrong" must NOT satisfy the required "Purpose" section.
        let mut body = String::from("## Purposefully wrong\n\nx\n");
        for s in ["Public API contract","Allowed dependencies","Invariants","Patterns","Anti-patterns","How to extend","Tests"] {
            body.push_str(&format!("## {s}\n\nx\n"));
        }
        let d = fixture(&[("foo", Some(&body))], &["foo"], &[]);
        let vs = check(d.path());
        assert!(vs.iter().any(|v| v.0.contains("foo") && v.0.contains("Purpose")), "got {vs:?}");
    }

    #[test]
    fn unfilled_template_charter_is_rejected() {
        // A charter still containing the template banner must fail.
        let mut body = String::from("# `lini-foo` — Charter\n\n> Copy this file to `crates/<name>/AGENTS.md` and fill every section.\n\n");
        for s in REQUIRED_CHARTER_SECTIONS { body.push_str(&format!("## {s}\n\n\n")); }
        let d = fixture(&[("foo", Some(&body))], &["foo"], &[]);
        let vs = check(d.path());
        assert!(vs.iter().any(|v| v.0.contains("foo") && v.0.contains("template")), "got {vs:?}");
    }

    #[test]
    fn fenced_index_heading_is_ignored() {
        // A fenced "## Crate index" inside a code block must not be parsed as the index section.
        let d = TempDir::new().unwrap();
        std::fs::write(
            d.path().join("AGENTS.md"),
            "# C\n\n```\n## Crate index\n- ghost — crates/ghost/AGENTS.md\n```\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n",
        ).unwrap();
        let vs = check(d.path());
        // 'ghost' is inside a fence, so it must NOT be treated as a listed crate.
        assert!(!vs.iter().any(|v| v.0.contains("ghost")), "fenced heading leaked: {vs:?}");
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
        assert!(vs.iter().any(|v| v.0.contains("duplicate") && v.0.contains("add-a-crate")), "got {vs:?}");
    }

    #[test]
    fn uppercase_md_orphan_is_flagged_and_readme_is_ignored() {
        let d = TempDir::new().unwrap();
        std::fs::write(d.path().join("AGENTS.md"), "# C\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n").unwrap();
        let w = d.path().join("docs/workflows");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("ghost.MD"), "x").unwrap();   // uppercase ext, unlisted
        std::fs::write(w.join("README.md"), "x").unwrap();  // allow-listed, not a playbook
        let vs = check(d.path());
        assert!(vs.iter().any(|v| v.0.contains("ghost")), "uppercase orphan missed: {vs:?}");
        assert!(!vs.iter().any(|v| v.0.contains("README")), "README falsely flagged: {vs:?}");
    }
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p xtask preflight`
Expected: the 5 new tests FAIL (substring still satisfies, template passes, fence leaks, duplicate not flagged, uppercase missed / README flagged).

- [ ] **Step 3: Make the parser fence-aware and add a heading collector**

In `preflight.rs`, add a fence-aware line iterator helper and a charter-title collector. Replace `index_entries` to skip fenced regions, and add `charter_titles`:
```rust
/// Returns the markdown body with fenced code regions blanked out, so heading/bullet parsing
/// never sees content inside ``` or ~~~ fences.
fn strip_fences(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut in_fence = false;
    for line in body.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            out.push('\n'); // keep line count; drop the fence line itself
            continue;
        }
        if !in_fence {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// The set of real ATX heading titles in a (fence-stripped) charter body.
fn charter_titles(body: &str) -> std::collections::BTreeSet<String> {
    let stripped = strip_fences(body);
    stripped
        .lines()
        .filter_map(|l| heading_title(l.trim_start()).map(str::to_string))
        .collect()
}
```
Change `index_entries` to operate on the fence-stripped body — its first line becomes:
```rust
fn index_entries(body: &str, title: &str) -> Option<Vec<String>> {
    let body = strip_fences(body);
    // ... rest unchanged, iterating `body.lines()` ...
```

- [ ] **Step 4: Replace charter validation with heading-membership + banner reject**

Replace the section-checking loop in `check_crate_charters` (the `for section in REQUIRED_CHARTER_SECTIONS { if !body.contains(...) ... }` block) with:
```rust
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
```

- [ ] **Step 5: Index integrity — duplicates, case-insensitive ext, orphan allow-list**

In `reconcile_crates` and `reconcile_playbooks`, detect duplicate listed entries; in `reconcile_playbooks`, lowercase the extension and allow-list non-playbook `*.md`. Replace the duplicate-relevant parts:
```rust
/// Report any value that appears more than once in `listed`.
fn report_duplicates(kind: &str, listed: &[String], out: &mut Vec<Violation>) {
    let mut seen = std::collections::BTreeSet::new();
    let mut dup = std::collections::BTreeSet::new();
    for x in listed {
        if !seen.insert(x) { dup.insert(x.clone()); }
    }
    for x in dup {
        out.push(Violation(format!("root index lists {kind} `{x}` more than once")));
    }
}
```
At the start of `reconcile_crates(root, listed, out)` add: `report_duplicates("crate", listed, out);`
At the start of `reconcile_playbooks(root, listed, out)` add: `report_duplicates("playbook", listed, out);`
In `reconcile_playbooks`, the on-disk scan: lowercase the extension and allow-list README-style files:
```rust
    const PLAYBOOK_ALLOWLIST: &[&str] = &["README", "readme"];
    if let Ok(entries) = std::fs::read_dir(root.join("docs/workflows")) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_md = p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("md")).unwrap_or(false);
            if !is_md { continue; }
            #[allow(clippy::expect_used, reason = "*.md paths always have a file stem")]
            let stem = p.file_stem().expect("md path has stem").to_string_lossy().to_string();
            if PLAYBOOK_ALLOWLIST.contains(&stem.as_str()) { continue; }
            if !listed.contains(&stem) {
                out.push(Violation(format!(
                    "playbook `{stem}` exists but is absent from the root index"
                )));
            }
        }
    }
```

- [ ] **Step 6: Run to verify pass**

Run: `cargo test -p xtask`
Expected: all tests PASS (existing + 5 new). Then `cargo xtask preflight` → still `preflight: ok` on the real repo (the real Constitution has no banner, real headings, no duplicates, no uppercase orphans).

- [ ] **Step 7: Commit**

```bash
git add xtask/src/preflight.rs
git commit -m "feat(xtask): charter-authored validation, fence-aware parser, index integrity in preflight"
```

---

## Task 4: Preflight — layering dependency-graph guard

**Files:** Modify `xtask/src/preflight.rs` (+ tests). The big audit H1 fix. TDD.

- [ ] **Step 1: Failing test for a forbidden non-cyclic edge**

Add to `mod tests` (uses a fixture with two charter'd crates and a forbidden L1→L1 dep):
```rust
    fn crate_with_dep(root: &std::path::Path, name: &str, deps: &[&str]) {
        let cdir = root.join("crates").join(name);
        std::fs::create_dir_all(cdir.join("src")).unwrap();
        let mut cargo = format!("[package]\nname = \"lini-{name}\"\nversion=\"0.0.0\"\n\n[dependencies]\n");
        for d in deps { cargo.push_str(&format!("lini-{d} = {{ path = \"../{d}\" }}\n")); }
        std::fs::write(cdir.join("Cargo.toml"), cargo).unwrap();
        let mut charter = String::new();
        for s in REQUIRED_CHARTER_SECTIONS { charter.push_str(&format!("## {s}\n\nbody\n")); }
        // declare the deps in the charter's Allowed dependencies section
        std::fs::write(cdir.join("AGENTS.md"), charter).unwrap();
    }

    #[test]
    fn forbidden_sideways_layer_edge_is_flagged() {
        let d = TempDir::new().unwrap();
        let root = d.path();
        crate_with_dep(root, "core", &[]);
        crate_with_dep(root, "config", &["text"]); // L1 -> L1 is forbidden
        crate_with_dep(root, "text", &["core"]);   // L1 -> L0 is allowed
        let vs = check_layering_only(root);
        assert!(vs.iter().any(|v| v.0.contains("config") && v.0.contains("text")), "got {vs:?}");
        assert!(!vs.iter().any(|v| v.0.contains("text") && v.0.contains("core")), "legal edge flagged: {vs:?}");
    }
```
(Where `check_layering_only` is a small test helper added next to `check`: `pub(crate) fn check_layering_only(root: &Path) -> Vec<Violation> { let mut v = Vec::new(); check_layering(root, &mut v); v }`.)

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p xtask forbidden_sideways`
Expected: FAIL — `check_layering` does not exist / returns nothing.

- [ ] **Step 3: Implement the layering guard**

Add to `preflight.rs` (and call it from `check`):
```rust
/// The layer index of each workspace crate (L0 lowest). Sideways and upward internal deps are forbidden.
const LAYERS: &[(&str, u8)] = &[
    ("core", 0),
    ("text", 1), ("fs", 1), ("config", 1),
    ("syntax", 2), ("search", 2), ("commands", 2),
    ("extension", 3),
    ("editor", 4),
    ("workbench", 5),
];

fn layer_of(crate_name: &str) -> Option<u8> {
    LAYERS.iter().find(|(n, _)| *n == crate_name).map(|(_, l)| *l)
}

/// Assert each crate's internal (`lini-*`) dependencies only point to a strictly lower layer,
/// and that they match the crate's charter "Allowed dependencies" section.
fn check_layering(root: &Path, out: &mut Vec<Violation>) {
    let Ok(entries) = std::fs::read_dir(root.join("crates")) else { return };
    for entry in entries.flatten() {
        let dir = entry.path();
        let cargo = dir.join("Cargo.toml");
        let Ok(text) = std::fs::read_to_string(&cargo) else { continue };
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(from_layer) = layer_of(&name) else {
            out.push(Violation(format!("crate `{name}` has no declared layer (add it to LAYERS)")));
            continue;
        };
        let Ok(manifest) = text.parse::<toml::Table>() else {
            out.push(Violation(format!("crate `{name}` Cargo.toml is not valid TOML")));
            continue;
        };
        let deps = manifest.get("dependencies").and_then(|d| d.as_table());
        let charter = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap_or_default();
        if let Some(deps) = deps {
            for dep_name in deps.keys() {
                let Some(internal) = dep_name.strip_prefix("lini-") else { continue };
                match layer_of(internal) {
                    Some(to_layer) if to_layer < from_layer => {} // legal: strictly lower
                    Some(_) => out.push(Violation(format!(
                        "layering violation: crate `{name}` (L{from_layer}) depends on `{internal}` (not a strictly lower layer)"
                    ))),
                    None => out.push(Violation(format!(
                        "crate `{name}` depends on unknown internal crate `{internal}`"
                    ))),
                }
                // doc<->Cargo drift: every internal dep must be named in the charter.
                if !charter.contains(&format!("lini-{internal}")) && !charter.contains(internal) {
                    out.push(Violation(format!(
                        "crate `{name}` depends on `{internal}` but its charter 'Allowed dependencies' does not mention it"
                    )));
                }
            }
        }
    }
}
```
Add `check_layering(root, &mut v);` inside `check()` (before `v.sort()`), and add the `check_layering_only` test helper.

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p xtask`
Expected: all pass. `cargo xtask preflight` → `preflight: ok` on the real repo (no crates yet → `check_layering` is a no-op).

- [ ] **Step 5: Commit**

```bash
git add xtask/src/preflight.rs
git commit -m "feat(xtask): enforce the layering DAG against crate Cargo.toml dependencies"
```

---

## Task 5: `new-crate` name validation

**Files:** Modify `xtask/src/new_crate.rs` (+ tests). TDD.

- [ ] **Step 1: Failing test**

Add to `new_crate.rs` `mod tests`:
```rust
    #[test]
    fn rejects_invalid_names() {
        let d = skeleton();
        for bad in ["my crate", "feat: x", "name/sub", "--x", "Name", "a--b", "-x", "x-"] {
            assert!(scaffold(d.path(), bad).is_err(), "should reject `{bad}`");
            assert!(!d.path().join("crates").join(bad).exists(), "must not create dir for `{bad}`");
        }
    }

    #[test]
    fn accepts_valid_names() {
        let d = skeleton();
        for ok in ["core", "text", "source-control", "lsp2"] {
            assert!(scaffold(d.path(), ok).is_ok(), "should accept `{ok}`");
        }
    }
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p xtask new_crate`
Expected: FAIL — e.g. `name/sub` currently succeeds; `my crate` creates a dir.

- [ ] **Step 3: Add validation at the top of `scaffold`**

```rust
pub fn scaffold(root: &Path, name: &str) -> anyhow::Result<()> {
    if !is_valid_crate_name(name) {
        bail!("invalid crate name `{name}` (must match ^[a-z0-9]+(-[a-z0-9]+)*$)");
    }
    // ... existing body ...
}

/// A valid Cargo-compatible crate name: lowercase alphanumerics in dash-separated segments.
fn is_valid_crate_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('-').all(|seg| !seg.is_empty() && seg.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
}
```

- [ ] **Step 4: Run to verify pass**

Run: `cargo test -p xtask`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add xtask/src/new_crate.rs
git commit -m "feat(xtask): validate new-crate names before scaffolding"
```

---

## Task 6: Create-first hook hardening + first hook tests

**Files:** Modify `.claude/hooks/create-first.sh`; Create `xtask/tests/hook.rs`.

- [ ] **Step 1: Write the hook integration test (failing)**

Create `xtask/tests/hook.rs`:
```rust
//! Integration tests for the create-first PreToolUse hook (.claude/hooks/create-first.sh).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};

/// Pipe a JSON payload to the hook; return its exit code.
fn run_hook(json: &str) -> i32 {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo = root.parent().unwrap();
    let hook = repo.join(".claude/hooks/create-first.sh");
    let mut child = Command::new("bash")
        .arg(&hook)
        .env("CLAUDE_PROJECT_DIR", repo)
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(json.as_bytes()).unwrap();
    child.wait().unwrap().code().unwrap_or(-1)
}

#[test]
fn blocks_absolute_path_to_charterless_crate() {
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
    let p = repo.join("crates/ghost/src/lib.rs");
    assert_eq!(run_hook(&format!(r#"{{"tool_input":{{"file_path":"{}"}}}}"#, p.display())), 2);
}

#[test]
fn blocks_bare_relative_path() {
    // The H3 regression: a bare relative crates/... path must still block.
    assert_eq!(run_hook(r#"{"tool_input":{"file_path":"crates/ghost/src/lib.rs"}}"#), 2);
}

#[test]
fn allows_outside_crates() {
    assert_eq!(run_hook(r#"{"tool_input":{"file_path":"xtask/src/main.rs"}}"#), 0);
}

#[test]
fn allows_authoring_the_charter_itself() {
    assert_eq!(run_hook(r#"{"tool_input":{"file_path":"crates/ghost/AGENTS.md"}}"#), 0);
}

#[test]
fn blocks_multiedit_targeting_charterless_crate() {
    assert_eq!(run_hook(r#"{"tool_input":{"edits":[{"file_path":"crates/ghost/src/a.rs"}]}}"#), 2);
}

#[test]
fn allows_malformed_stdin() {
    assert_eq!(run_hook("not json"), 0);
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p xtask --test hook`
Expected: FAIL — `blocks_bare_relative_path`, `allows_authoring_the_charter_itself`, and `blocks_multiedit_targeting_charterless_crate` fail against the current hook.

- [ ] **Step 3: Rewrite the hook**

Replace `.claude/hooks/create-first.sh` with the portable Python-based implementation. Note: the
`mapfile` (bash 4+ process substitution) approach in the original draft is unavailable on macOS's
default `/bin/bash` (version 3.2), hence the Python design below:
```bash
#!/usr/bin/env bash
# PreToolUse hook: block Write/Edit/MultiEdit/NotebookEdit to a file under crates/<X>/ when that
# crate's AGENTS.md charter is missing. Authoring the charter itself is always allowed.
# All parsing/canonicalization is done in Python for portability (no bash-version dependency).
# Reads the tool call as JSON on stdin; exit 2 blocks the call, exit 0 allows it.
exec python3 -c '
import json, os, sys
root = sys.argv[1] if len(sys.argv) > 1 else os.getcwd()
try:
    d = json.load(sys.stdin)
# Fail-open on unparseable input: Claude Code always sends valid JSON, and a governance hook must not brick the session on a parse hiccup; a non-JSON payload is not a crate edit anyway.
except Exception:
    sys.exit(0)
ti = d.get("tool_input", {}) or {}
paths = []
if isinstance(ti.get("file_path"), str):
    paths.append(ti["file_path"])
if isinstance(ti.get("notebook_path"), str):
    paths.append(ti["notebook_path"])
for e in ti.get("edits", []) or []:
    if isinstance(e, dict) and isinstance(e.get("file_path"), str):
        paths.append(e["file_path"])
# Only paths inside this workspace crates/ are governed; absolute paths to other trees are not ours. normpath collapses ".." BEFORE this check, so a charter-bearing crate name cannot be used as cover to reach a charterless one.
crates = os.path.join(root, "crates") + os.sep
for p in paths:
    ap = p if os.path.isabs(p) else os.path.normpath(os.path.join(root, p))
    if not ap.startswith(crates):
        continue
    crate = ap[len(crates):].split(os.sep, 1)[0]
    charter = os.path.join(root, "crates", crate, "AGENTS.md")
    if ap == charter:
        continue  # authoring/repairing the charter is always allowed
    if not os.path.isfile(charter):
        sys.stderr.write(
            "BLOCKED (create-first): crates/%s/AGENTS.md is missing. Per the Prime Directive, "
            "author the crate charter first (docs/workflows/add-a-crate.md) before editing crate source.\n" % crate
        )
        sys.exit(2)
sys.exit(0)
' "${CLAUDE_PROJECT_DIR:-$(pwd)}"
```

- [ ] **Step 4: Update the settings matcher (clarity)**

In `.claude/settings.json`, change the `PreToolUse` matcher to include the multi-edit tools:
```json
        "matcher": "Write|Edit|MultiEdit|NotebookEdit",
```
(Leave the rest of `settings.json` unchanged — preserve `enabledPlugins` and the hook command.)

- [ ] **Step 5: Run to verify pass**

Run:
```bash
cargo test -p xtask --test hook
cargo xtask check
```
Expected: all 6 hook tests pass; `cargo xtask check` still green. Also re-confirm the live behavior:
```bash
echo '{"tool_input":{"file_path":"crates/ghost/src/lib.rs"}}' | CLAUDE_PROJECT_DIR="$PWD" .claude/hooks/create-first.sh; echo "exit=$?"   # exit=2
```

- [ ] **Step 6: Commit**

```bash
git add .claude/hooks/create-first.sh .claude/settings.json xtask/tests/hook.rs
git commit -m "fix(hooks): canonicalize paths, exempt charters, cover MultiEdit; add hook tests"
```

---

## Task 7: Coverage + bench tooling

**Files:** Create `xtask/src/coverage.rs`, `xtask/src/bench.rs`; Modify `xtask/src/main.rs`, `.github/workflows/ci.yml`.

- [ ] **Step 1: Add the `coverage` subcommand**

Create `xtask/src/coverage.rs`:
```rust
//! `cargo xtask coverage`: run cargo-llvm-cov over the pure crates, failing under 90% line coverage.
//! Pure crates that do not exist yet are skipped, so this passes vacuously until Phase 1.

use std::process::{Command, ExitCode};

/// Library crates the coverage gate applies to (must stay GPU-free / headless).
const PURE_CRATES: &[&str] = &["core", "text", "syntax", "search", "config", "commands"];

/// Run the coverage gate. Returns SUCCESS if all present pure crates meet 90% (or none exist yet).
pub fn run(root: &std::path::Path) -> ExitCode {
    let present: Vec<&str> = PURE_CRATES
        .iter()
        .copied()
        .filter(|c| root.join("crates").join(c).join("Cargo.toml").is_file())
        .collect();
    if present.is_empty() {
        println!("coverage: no pure crates yet — skipping (gate activates in Phase 1)");
        return ExitCode::SUCCESS;
    }
    let mut args: Vec<String> = vec!["llvm-cov".into(), "--fail-under-lines".into(), "90".into()];
    for c in &present {
        args.push("-p".into());
        args.push(format!("lini-{c}"));
    }
    match Command::new("cargo").args(&args).status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(_) => { eprintln!("coverage: below 90% on pure crates"); ExitCode::FAILURE }
        Err(_) => { eprintln!("coverage: cargo-llvm-cov not installed (`cargo install cargo-llvm-cov`)"); ExitCode::FAILURE }
    }
}
```

Create `xtask/src/bench.rs`:
```rust
//! `cargo xtask bench`: run criterion benches across the workspace.
//! No benches exist yet (they land with `text` in Phase 1); this is a no-op until then.

use std::process::{Command, ExitCode};

/// Run `cargo bench --workspace`.
pub fn run() -> ExitCode {
    match Command::new("cargo").args(["bench", "--workspace"]).status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
```

- [ ] **Step 2: Wire them into `main.rs`**

Add `mod bench;` and `mod coverage;` to the module list. Add arms (after `book`):
```rust
        Some("coverage") => {
            let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
            #[allow(clippy::expect_used, reason = "xtask always lives under the workspace root")]
            let root = root.parent().expect("xtask is under the workspace root");
            coverage::run(root)
        }
        Some("bench") => bench::run(),
```
Update both usage strings to: `usage: cargo xtask <preflight|check|new-crate|book|commit-lint|coverage|bench>`.

- [ ] **Step 3: Verify locally**

Run:
```bash
cargo build -p xtask
cargo xtask coverage   # -> "coverage: no pure crates yet — skipping ..."
cargo xtask bench      # -> builds, runs no benches, exit 0
cargo xtask check      # still green
```

- [ ] **Step 4: Add the CI coverage step**

In `.github/workflows/ci.yml`, add a step after `Governance preflight` (the SHA-pinning and other CI hardening land in Task 8; here only add the coverage step + its install):
```yaml
      - name: Coverage
        run: |
          cargo install cargo-llvm-cov --locked
          cargo xtask coverage
```

- [ ] **Step 5: Commit**

```bash
git add xtask/src/coverage.rs xtask/src/bench.rs xtask/src/main.rs .github/workflows/ci.yml
git commit -m "feat(xtask): add coverage (>=90% pure crates) and bench subcommands + CI coverage step"
```

---

## Task 8: CI security & repo hygiene

**Files:** Modify `.github/workflows/ci.yml`, `.github/pull_request_template.md`; Create `.github/dependabot.yml`, `.github/CODEOWNERS`, `SECURITY.md`, `assets/.gitkeep`.

- [ ] **Step 1: Harden `ci.yml`**

Apply these edits to `.github/workflows/ci.yml`: add a top-level `permissions`, SHA-pin the two actions, env-indirect `base_ref`, and pin mdbook. The resulting file:
```yaml
name: CI

on:
  push:
    branches: [main]
  pull_request:

permissions:
  contents: read

concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: true

jobs:
  check:
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683 # v4.2.2
        with:
          fetch-depth: 0
      - name: Install Rust toolchain (pinned by rust-toolchain.toml)
        run: rustup show
      - name: Cache cargo
        uses: Swatinem/rust-cache@82a92a6e8fbeee089604da2575dc567ae9ddeaab # v2.7.5
      - name: Format
        run: cargo fmt --all --check
      - name: Clippy
        run: cargo clippy --workspace --all-targets -- -D warnings
      - name: Build
        run: cargo build --workspace
      - name: Test
        run: cargo test --workspace
      - name: Governance preflight
        run: cargo xtask preflight
      - name: Coverage
        run: |
          cargo install cargo-llvm-cov --locked
          cargo xtask coverage
      - name: Commit lint
        if: github.event_name == 'pull_request'
        env:
          BASE_REF: ${{ github.base_ref }}
        run: cargo xtask commit-lint "origin/${BASE_REF}..HEAD"
      - name: Book
        run: |
          cargo install mdbook --version 0.4.40 --locked
          cargo xtask book
```
(At implementation, confirm the two action SHAs resolve to the commented tags via `gh api repos/actions/checkout/git/refs/tags/v4.2.2` etc., and pick the current `mdbook` release for `--version`.)

- [ ] **Step 2: Dependabot for actions**

Create `.github/dependabot.yml`:
```yaml
version: 2
updates:
  - package-ecosystem: github-actions
    directory: /
    schedule:
      interval: weekly
```

- [ ] **Step 3: CODEOWNERS + SECURITY.md**

Create `.github/CODEOWNERS`:
```
# Governance-critical paths require maintainer review.
/AGENTS.md            @mas7
/.claude/hooks/       @mas7
/.github/workflows/   @mas7
/docs/superpowers/specs/  @mas7
/xtask/               @mas7
```
Create `SECURITY.md`:
```markdown
# Security Policy

Lini is pre-release software. To report a vulnerability, open a private security advisory on the
GitHub repository (Security → Advisories → Report a vulnerability) rather than a public issue.
We aim to acknowledge reports within 7 days.
```

- [ ] **Step 4: Fix the PR template + add assets placeholder**

In `.github/pull_request_template.md`, replace the stale JS coverage/test line (`npm run test -- --coverage` / `npm ...`) with: `cargo xtask check` and `cargo xtask coverage`. (Read the file; replace only the JS command lines, keep the structure.)

Create `assets/.gitkeep` with one line:
```
# Bundled grammars, themes, keymaps, fonts, icons land here as crates need them (Phases 1-6).
```

- [ ] **Step 5: Validate + commit**

Run: `python3 -c "import yaml; yaml.safe_load(open('.github/workflows/ci.yml')); yaml.safe_load(open('.github/dependabot.yml')); print('yaml ok')"`
Expected: `yaml ok`.
```bash
git add .github SECURITY.md assets/.gitkeep
git commit -m "ci: harden workflow (permissions, SHA-pin, env-indirect, pinned mdbook) + repo hygiene"
```

---

## Task 9: Documentation reconciliation + commit-type cross-check + final gate

**Files:** Modify `AGENTS.md`, `README.md`, `CLAUDE.md`, `docs/workflows/add-a-language.md`, `xtask/src/commit_lint.rs` (test), the umbrella spec `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`.

- [ ] **Step 1: Add a failing commit-type cross-check test**

In `xtask/src/commit_lint.rs` `mod tests`, add:
```rust
    #[test]
    fn types_match_constitution() {
        // AGENTS.md's documented Conventional-Commit types must equal commit_lint::TYPES.
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf();
        let agents = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
        // The Constitution lists them on a line: "Types: `feat`, `fix`, ... ."
        let line = agents.lines().find(|l| l.trim_start().starts_with("Types:")).expect("AGENTS.md has a Types: line");
        let mut documented: Vec<String> = line.split('`').enumerate()
            .filter(|(i, _)| i % 2 == 1).map(|(_, t)| t.to_string()).collect();
        documented.sort();
        let mut declared: Vec<String> = TYPES.iter().map(|s| s.to_string()).collect();
        declared.sort();
        assert_eq!(documented, declared, "AGENTS.md Types: list must equal commit_lint::TYPES");
    }
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p xtask types_match_constitution`
Expected: FAIL — AGENTS.md currently lists 9 types (`feat, fix, docs, style, refactor, test, chore, perf, ci`) but `TYPES` has 11 (adds `build`, `revert`).

- [ ] **Step 3: Reconcile `AGENTS.md`**

Edit `AGENTS.md`:
- In the Commits section, make the `Types:` line exactly: ``Types: `feat`, `fix`, `docs`, `style`, `refactor`, `test`, `chore`, `perf`, `ci`, `build`, `revert`.`` (matching `TYPES`).
- In the layering law, the L3 line: change `L3 extension                     -> core, config, commands` to `L3 extension                     -> core, config, commands (+ narrow service traits)`.
- In the "Documentation update policy" section, scope the enforcement sentence to what runs now. Replace the "Enforced by `cargo xtask preflight` and CI" line with:
  `Enforced now by \`cargo xtask preflight\` (charter existence + required sections + the layering dependency-graph guard + index reconciliation), the workspace lints (no-\`unwrap\`/\`expect\`, \`missing_docs\`), \`commit-lint\`, and the \`>=90%\` coverage gate. Dep public-API drift and the \`docs-reviewed:\` trailer remain deferred to Phase 1+.`

- [ ] **Step 4: Run to verify the cross-check passes**

Run: `cargo test -p xtask types_match_constitution`
Expected: PASS.

- [ ] **Step 5: Reconcile README/CLAUDE/playbook/spec**

- `README.md` and `CLAUDE.md`: change the `cargo xtask check` description from "the CI mirror" to "the fast local pre-push check (fmt + clippy + test + preflight)", and add a sentence: "CI additionally runs build, commit-lint, coverage, and the book."
- `docs/workflows/add-a-language.md`: reword the final checklist bullet to a plain item: `· adding the language needed no new code paths (data + assets only).`
- Umbrella spec `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` §8.3/§8.4/§9.4: add a parenthetical that the dep-graph guard, lints, coverage, and commit-lint land in Phase 0.5; dep public-API drift and docs-reviewed remain Phase 1+. (Edit the three section sentences that currently imply Phase-0 enforcement.)

- [ ] **Step 6: Run the FULL Phase-0.5 gate**

Run:
```bash
cargo xtask check          # fmt + clippy(-D, incl. unwrap/expect/missing_docs) + test + preflight — all green
cargo test -p xtask        # all unit + hook + cross-check tests pass
cargo xtask coverage       # "no pure crates yet — skipping"
cargo xtask preflight      # preflight: ok (now with charter-authored, fence-aware, index-integrity, layering)
python3 -c "import yaml; yaml.safe_load(open('.github/workflows/ci.yml')); print('ci yaml ok')"
cargo xtask commit-lint main..HEAD   # commit-lint: ok
```
Expected: every command green. This is the Phase-0.5 gate: the scaffold now mechanically enforces the Constitution's rules, on the still-empty crate set.

- [ ] **Step 7: Commit**

```bash
git add AGENTS.md README.md CLAUDE.md docs/workflows/add-a-language.md xtask/src/commit_lint.rs docs/superpowers/specs/2026-06-20-lini-core-ide-design.md
git commit -m "docs(governance): reconcile binding docs with enforced rules + commit-type cross-check test"
```

---

## Self-Review (completed by plan author)

**Spec coverage (W1–W7):** W1 → Tasks 1–2 (lints, deps, anyhow, xtask fixes). W2 → Tasks 3 (charter-authored, fence-aware, index integrity) + 4 (layering guard). W3 → Task 5 (name validation). W4 → Task 6 (hook hardening + tests). W5 → Task 7 (coverage/bench). W6 → Task 8 (CI security + hygiene). W7 → Task 9 (doc reconciliation + cross-check + final gate). Every audit HIGH/MEDIUM maps to a task; LOW/NIT items are folded into Tasks 6–9.

**Placeholder scan:** none — all code and edits are concrete. Action SHAs/`mdbook` version carry an explicit "resolve at implementation" instruction (a real external lookup, not a code placeholder).

**Type consistency:** `scaffold`/`insert_into_index` move to `anyhow::Result<()>` in Task 2 and are used that way in Task 5. `check_layering`/`check_layering_only`/`LAYERS`/`layer_of` (Task 4), `strip_fences`/`charter_titles` (Task 3), `is_valid_crate_name` (Task 5), `coverage::run(root)`/`bench::run()` (Task 7) are defined before use and referenced consistently. The hook's `$root/crates/<crate>` extraction (Task 6) matches the test fixtures.

**Note:** Tasks 1 and 2 commit together (Task 1 intentionally leaves clippy RED; Task 2 makes it green) — flagged in Task 1.

---

## Execution Handoff

Plan complete and saved. Two execution options:

1. **Subagent-Driven (recommended)** — fresh subagent per task, two-stage review between tasks.
2. **Inline Execution** — execute in this session with checkpoints.

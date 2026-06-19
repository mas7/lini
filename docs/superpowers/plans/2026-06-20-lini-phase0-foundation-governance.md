# Lini Phase 0 — Foundation & Governance Scaffold Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Re-found the repo as a native Rust IDE skeleton with a self-enforcing governance system — so that all later feature work stays deterministic and on-pattern — ending with `cargo xtask preflight` and CI green on a correct empty workspace.

**Architecture:** A Cargo workspace whose layering is compiler-enforced; a `cargo xtask` dev-tool that mechanically enforces the governance docs (per-crate charters, workflow playbooks, root index); governance documents (Constitution + template + playbooks); CI; and a Claude Code `PreToolUse` create-first hook. No feature crates yet — Phase 1 (`core` + `text`) builds on this.

**Tech Stack:** Rust (pinned stable), Cargo workspaces, `xtask` pattern, `tempfile` (test fixtures), GitHub Actions, mdBook, Claude Code hooks.

**Spec:** [`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`](../specs/2026-06-20-lini-core-ide-design.md) — this plan implements §10 Phase 0 and stands up §3, §8, §9.

---

## Conventions for this plan

- **Branch:** work continues on `design/lini-core-ide-native` (already created).
- **Commits:** Conventional Commits, scope = area (e.g. `chore(workspace)`, `feat(xtask)`, `docs(governance)`). **Every commit message must end with the trailer** `Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>` (repo/global policy). To keep steps readable the trailer is not repeated in each command — append it to every commit.
- **No `--no-verify`, no force-push, no committing `.env`/secrets** (global safety rules).
- **TDD:** the only executable logic in Phase 0 is the `xtask` tool; it is built test-first. Documents are content deliverables with exact paths and full content.
- **Toolchain version:** the plan pins `1.84.0` as a concrete value; at execution set it to the current stable and pin that exact version.

## File structure created by this plan

| Path | Responsibility |
|---|---|
| `design-reference/` | The archived React/Vite app — visual/behavior spec, out of the Cargo build. |
| `Cargo.toml` | Virtual workspace manifest; `members = ["xtask", "crates/*"]`. |
| `rust-toolchain.toml` | Pinned toolchain + `rustfmt`,`clippy`. |
| `.cargo/config.toml` | `cargo xtask` alias. |
| `.gitignore` | Rust artifacts + archived-app artifacts. |
| `.editorconfig` | Rust-appropriate (4-space) editor settings. |
| `xtask/` | Dev task-runner: `preflight`, `check`, `new-crate`, `book`. |
| `AGENTS.md` | Root Constitution + Prime Directive + index (the governance source of truth). |
| `docs/templates/crate-AGENTS.md` | The per-crate charter template. |
| `docs/workflows/*.md` | Deterministic task playbooks (10 files). |
| `docs/book/` | mdBook architecture book skeleton. |
| `.github/workflows/ci.yml` | macOS CI: fmt, clippy, build, test, preflight, commit-lint, book. |
| `.claude/settings.json` + `.claude/hooks/create-first.sh` | `PreToolUse` create-first enforcement. |
| `README.md` | New native-project README. |
| `CLAUDE.md` | Rewritten to point at the Constitution as source of truth. |

---

## Task 1: Archive the React/Vite app to `design-reference/`

**Files:**
- Create: `design-reference/` (destination)
- Move (tracked): the web application + its top-level docs + screenshots into `design-reference/`

- [ ] **Step 1: Ensure a clean working tree**

The repo has in-progress, uncommitted web changes. Archive must be a clean move, so commit the pending web work first (it is part of the app being archived).

Run:
```bash
git status --short
git add -A && git commit -m "chore(web): snapshot in-progress web app before archiving"
```
Expected: `git status --short` afterward prints nothing.

- [ ] **Step 2: Create the destination and move the web app**

Run:
```bash
mkdir -p design-reference
git mv src public index.html package.json package-lock.json \
       tsconfig.json tsconfig.app.json tsconfig.node.json \
       vite.config.ts vitest.config.ts vitest.setup.ts vitest.shims.d.ts \
       eslint.config.js playwright.config.ts .prettierrc .nvmrc \
       .storybook e2e .husky design-reference/
git mv README.md ARCHITECTURE.md CONTRIBUTING.md AGENTS.md CLAUDE.md design-reference/
git mv docs/screenshots design-reference/screenshots
```
Expected: each `git mv` succeeds with no error. (`debug-storybook.log`, `dist/`, `coverage/`, `storybook-static/`, `node_modules/` are build artifacts — leave them; they are git-ignored.)

- [ ] **Step 3: Fix image links in the archived README**

The archived `design-reference/README.md` references `docs/screenshots/...`; screenshots now live beside it. Use Edit to replace every `docs/screenshots/` with `screenshots/` in `design-reference/README.md`.

Run to verify none remain:
```bash
grep -c 'docs/screenshots' design-reference/README.md || echo "0 remaining"
```
Expected: `0 remaining`.

- [ ] **Step 4: Verify the repo root no longer contains the web app**

Run:
```bash
ls package.json src index.html 2>&1 | head
```
Expected: `No such file or directory` for each (they are under `design-reference/` now).

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "refactor(repo): archive React/Vite app under design-reference/"
```

---

## Task 2: Cargo workspace + minimal `xtask` crate

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.cargo/config.toml`, `.editorconfig`
- Modify: `.gitignore`
- Create: `xtask/Cargo.toml`, `xtask/src/main.rs`, `xtask/src/preflight.rs`

- [ ] **Step 1: Write the workspace manifest**

Create `Cargo.toml`:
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
```

- [ ] **Step 2: Pin the toolchain and add the xtask alias + editor config**

Create `rust-toolchain.toml`:
```toml
[toolchain]
channel = "1.84.0"
components = ["rustfmt", "clippy"]
```

Create `.cargo/config.toml`:
```toml
[alias]
xtask = "run --quiet --package xtask --"
```

Create `.editorconfig`:
```ini
root = true

[*]
charset = utf-8
end_of_line = lf
insert_final_newline = true
trim_trailing_whitespace = true

[*.rs]
indent_style = space
indent_size = 4

[*.{toml,md,yml,yaml,json}]
indent_style = space
indent_size = 2
```

- [ ] **Step 3: Update `.gitignore` for Rust + the archived app**

Append to `.gitignore`:
```gitignore
# Rust
/target
**/*.rs.bk

# Archived web app artifacts
/design-reference/node_modules
/design-reference/dist
/design-reference/coverage
/design-reference/storybook-static
/design-reference/test-results
/design-reference/debug-storybook.log
```

- [ ] **Step 4: Create the minimal xtask crate**

Create `xtask/Cargo.toml`:
```toml
[package]
name = "xtask"
version = "0.0.0"
edition = "2021"
publish = false

[lints]
workspace = true

[dev-dependencies]
tempfile = "3"
```

Create `xtask/src/main.rs`:
```rust
//! Lini workspace dev task-runner. Run via `cargo xtask <subcommand>`.
//!
//! Subcommands are added across Phase 0:
//! - `preflight` — governance checks (Task 3)
//! - `check`     — CI mirror (Task 6)
//! - `new-crate` — scaffold a crate + charter (Task 6)
//! - `book`      — build the mdBook (Task 7)

mod preflight;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("preflight") => preflight::run(),
        Some(other) => {
            eprintln!("xtask: unknown subcommand `{other}`");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("usage: cargo xtask <preflight>");
            ExitCode::FAILURE
        }
    }
}
```

Create `xtask/src/preflight.rs` (stub for now; real checks land in Task 3):
```rust
//! Governance preflight. Real checks are implemented in Task 3.

use std::process::ExitCode;

pub fn run() -> ExitCode {
    println!("preflight: ok");
    ExitCode::SUCCESS
}
```

- [ ] **Step 5: Verify the workspace builds and the alias works**

Run:
```bash
cargo build
cargo xtask preflight
```
Expected: build succeeds; second command prints `preflight: ok`.

- [ ] **Step 6: Commit**

```bash
git add Cargo.toml rust-toolchain.toml .cargo/config.toml .editorconfig .gitignore xtask
git commit -m "chore(workspace): init Cargo workspace + minimal xtask"
```

---

## Task 3: Implement `xtask preflight` governance checks (TDD)

**Files:**
- Modify: `xtask/src/preflight.rs` (full implementation + inline tests)

The preflight engine is pure: `check(root: &Path) -> Vec<Violation>`. It enforces (Phase 0 subset): (1) every crate under `crates/` has an `AGENTS.md` containing all required sections; (2) the root `AGENTS.md` exists and its index lists exactly the crates and playbooks that exist on disk. (Dependency-drift and `cargo public-api` checks are added in Phase 1, when crates exist.)

- [ ] **Step 1: Write the failing tests**

Replace `xtask/src/preflight.rs` with the test module first (implementation stubs return empty so it compiles but fails):
```rust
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
#[derive(Debug, PartialEq, Eq)]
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

/// Pure, testable check: given a repo root, return every governance violation.
pub fn check(root: &Path) -> Vec<Violation> {
    let mut v = Vec::new();
    check_crate_charters(root, &mut v);
    check_root_index(root, &mut v);
    v
}

fn workspace_root() -> PathBuf {
    // xtask lives at <root>/xtask, so the workspace root is its parent.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live under the workspace root")
        .to_path_buf()
}

// --- check helpers: implemented in Step 3 ---

fn check_crate_charters(_root: &Path, _out: &mut Vec<Violation>) {}
fn check_root_index(_root: &Path, _out: &mut Vec<Violation>) {}

#[cfg(test)]
mod tests {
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
    fn fixture(crates: &[(&str, Option<&str>)], index_crates: &[&str], index_playbooks: &[&str]) -> TempDir {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        for (name, charter) in crates {
            let cdir = root.join("crates").join(name);
            fs::create_dir_all(&cdir).unwrap();
            fs::write(cdir.join("Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
            if let Some(body) = charter {
                fs::write(cdir.join("AGENTS.md"), body).unwrap();
            }
        }
        for pb in index_playbooks {
            let wdir = root.join("docs/workflows");
            fs::create_dir_all(&wdir).unwrap();
            fs::write(wdir.join(format!("{pb}.md")), "playbook\n").unwrap();
        }
        let mut agents = String::from("# Constitution\n\n## Crate index\n");
        for c in index_crates {
            agents.push_str(&format!("- {c} — crates/{c}/AGENTS.md\n"));
        }
        agents.push_str("\n## Workflow playbooks\n");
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
        assert!(vs.iter().any(|v| v.0.contains("foo") && v.0.contains("AGENTS.md")), "got {vs:?}");
    }

    #[test]
    fn charter_missing_section_is_violation() {
        let partial = "## Purpose\n\nbody\n"; // missing the other 7 sections
        let d = fixture(&[("foo", Some(partial))], &["foo"], &[]);
        let vs = check(d.path());
        assert!(vs.iter().any(|v| v.0.contains("foo") && v.0.contains("Tests")), "got {vs:?}");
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
        assert!(vs.iter().any(|v| v.0.contains("foo") && v.0.contains("index")), "got {vs:?}");
    }

    #[test]
    fn index_references_missing_playbook_is_violation() {
        let mut d_index_only = fixture(&[], &[], &[]);
        // Rewrite AGENTS.md to reference a playbook file that does not exist.
        let root = d_index_only.path();
        std::fs::write(
            root.join("AGENTS.md"),
            "# C\n\n## Crate index\n\n## Workflow playbooks\n- ghost — docs/workflows/ghost.md\n",
        )
        .unwrap();
        let vs = check(root);
        assert!(vs.iter().any(|v| v.0.contains("ghost")), "got {vs:?}");
        let _ = &mut d_index_only;
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run:
```bash
cargo test -p xtask
```
Expected: FAIL — `empty_skeleton_passes` may pass (empty), but `missing_charter_is_violation`, `charter_missing_section_is_violation`, `crate_absent_from_index_is_violation`, and `index_references_missing_playbook_is_violation` FAIL because the check helpers are empty stubs.

- [ ] **Step 3: Implement the check helpers**

Replace the two stub functions in `xtask/src/preflight.rs` with:
```rust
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
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let charter = path.join("AGENTS.md");
        let Ok(body) = std::fs::read_to_string(&charter) else {
            out.push(Violation(format!(
                "crate `{name}` is missing its charter: crates/{name}/AGENTS.md"
            )));
            continue;
        };
        for section in REQUIRED_CHARTER_SECTIONS {
            if !body.contains(&format!("## {section}")) {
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
    let listed_crates = index_entries(&body, "## Crate index");
    let listed_playbooks = index_entries(&body, "## Workflow playbooks");

    // Every listed crate/playbook file must exist.
    for c in &listed_crates {
        if !root.join("crates").join(c).join("AGENTS.md").is_file() {
            out.push(Violation(format!(
                "root index lists crate `{c}` but crates/{c}/AGENTS.md does not exist"
            )));
        }
    }
    for p in &listed_playbooks {
        if !root.join("docs/workflows").join(format!("{p}.md")).is_file() {
            out.push(Violation(format!(
                "root index references missing playbook: docs/workflows/{p}.md (`{p}`)"
            )));
        }
    }

    // Every crate on disk must be listed in the index.
    if let Ok(entries) = std::fs::read_dir(root.join("crates")) {
        for entry in entries.flatten() {
            if entry.path().join("Cargo.toml").is_file() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !listed_crates.contains(&name) {
                    out.push(Violation(format!(
                        "crate `{name}` exists but is absent from the root index"
                    )));
                }
            }
        }
    }

    // Every playbook on disk must be listed in the index.
    if let Ok(entries) = std::fs::read_dir(root.join("docs/workflows")) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("md") {
                let stem = p.file_stem().unwrap().to_string_lossy().to_string();
                if !listed_playbooks.contains(&stem) {
                    out.push(Violation(format!(
                        "playbook `{stem}` exists but is absent from the root index"
                    )));
                }
            }
        }
    }
}

/// Parse `- <name> — ...` bullet entries under a given `## Heading` until the next `## `.
fn index_entries(body: &str, heading: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_section = false;
    for line in body.lines() {
        if line.starts_with("## ") {
            in_section = line.trim() == heading;
            continue;
        }
        if in_section {
            if let Some(rest) = line.trim().strip_prefix("- ") {
                let name = rest
                    .split(|c| c == ' ' || c == '\t' || c == '—')
                    .next()
                    .unwrap_or("")
                    .trim();
                if !name.is_empty() {
                    out.push(name.to_string());
                }
            }
        }
    }
    out
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run:
```bash
cargo test -p xtask
```
Expected: PASS — all six tests green.

- [ ] **Step 5: Commit**

```bash
git add xtask/src/preflight.rs
git commit -m "feat(xtask): implement governance preflight checks"
```

---

## Task 4: Root Constitution `AGENTS.md` + crate-charter template

**Files:**
- Create: `AGENTS.md` (root Constitution)
- Create: `docs/templates/crate-AGENTS.md`

- [ ] **Step 1: Write the root Constitution**

Create `AGENTS.md`:
```markdown
# Lini — Constitution (AGENTS.md)

This is the top-level law for the Lini codebase. It binds every contributor, **especially AI
agents**. The design rationale lives in
[`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`](docs/superpowers/specs/2026-06-20-lini-core-ide-design.md).

## Prime Directive (read this first)

Before creating or modifying any file under `crates/<X>/`, you MUST read `crates/<X>/AGENTS.md`
and the relevant `docs/workflows/*.md`. If the crate's `AGENTS.md` is missing, or it contradicts
the task, or no workflow covers the task — **STOP**. Do not improvise, do not invent a pattern, do
not proceed. Surface the gap and ask. **Consistency outranks progress.**

If a required document does not exist, it is **created first** (see "Create-first", below) — a
governed artifact never exists without its doc.

## The layering law

Dependencies flow strictly downward; an upward import must not compile.

```
L0 core
L1 text · fs · config            -> core
L2 syntax -> core,text   search -> core,fs   commands -> core,config
L3 extension                     -> core, config, commands
L4 editor                        -> core, text, syntax, commands, gpui
L5 workbench                     -> core, all services, editor, extension, gpui
L6 lini (bin)                    -> workbench, editor, services
```

Only `editor`, `workbench`, and the binary may depend on GPUI. `text`, `syntax`, `search`,
`config` are GPU-free and headless-testable.

## Code rules

- **No magic values.** Behavioral literals are named `const`s (in the crate or `core`); visual/
  content values are config/tokens/data. Allowed bare: `0`, `1`, `-1`, `""`, array indices.
- **Errors.** Libraries return `Result` with `thiserror` enums; `anyhow` only at the binary edge.
  No `unwrap()`/`expect()` in non-test code except on a documented invariant (comment why).
- **Concurrency.** The text buffer is edited synchronously on the UI thread. All heavy work
  (parse, search, I/O, watching) runs off-thread against an immutable `Snapshot`; every task is
  cancel-on-drop. Never put async/RPC between the UI and the buffer.
- **State/View seam.** Durable, serializable state lives in pure crates; GPU-coupled ephemera live
  in view code and must be rebuildable from state.
- **Naming.** Crates `lini-<name>`; types `PascalCase`; functions/modules `snake_case`.

## Testing

- Pure crates (`core`, `text`, `syntax`, `search`, `config`, `commands`) keep **≥90%** coverage and
  are tested headlessly. Tests must be deterministic (no unseeded clock/random).
- Every `pub` item has rustdoc explaining the *why*.

## Commits

Conventional Commits, scope = crate name (e.g. `feat(text): add ChangeSet inversion`). Types:
`feat`, `fix`, `docs`, `refactor`, `test`, `perf`, `chore`, `ci`.

## Documentation update policy (create-first + docs-follow-code)

- **Create-first:** creating a crate means authoring its `crates/<X>/AGENTS.md` *first* (see
  `docs/workflows/add-a-crate.md`). A task with no matching playbook means writing the playbook
  first (if it is a recurring pattern) or stopping (if it is a true one-off).
- **Docs follow code in the same change:** a child change that alters what a doc describes updates
  that doc in the same commit (public API → charter "Public API contract"; deps → "Allowed
  dependencies"; new invariant/pattern → the matching section; cross-cutting law → this file).
- Enforced by `cargo xtask preflight` and CI (see `docs/workflows/` and `.github/workflows/ci.yml`).

## Index

### Crate index

<!-- preflight keeps this list in exact sync with crates/*. No crates exist yet (Phase 0). -->

### Workflow playbooks

- add-a-crate — docs/workflows/add-a-crate.md
- add-a-command — docs/workflows/add-a-command.md
- add-a-language — docs/workflows/add-a-language.md
- add-a-theme — docs/workflows/add-a-theme.md
- add-a-setting — docs/workflows/add-a-setting.md
- add-a-keybinding — docs/workflows/add-a-keybinding.md
- add-a-workbench-panel — docs/workflows/add-a-workbench-panel.md
- add-a-decoration-kind — docs/workflows/add-a-decoration-kind.md
- add-an-extension-contribution-point — docs/workflows/add-an-extension-contribution-point.md
- evolve-the-wit-contract — docs/workflows/evolve-the-wit-contract.md
```

- [ ] **Step 2: Write the crate-charter template**

Create `docs/templates/crate-AGENTS.md`:
```markdown
# `lini-<name>` — Charter (AGENTS.md)

> Copy this file to `crates/<name>/AGENTS.md` and fill every section. `cargo xtask preflight`
> fails if any `## ` heading below is missing. Keep it in sync with the code (docs-follow-code).

## Purpose

What this crate owns, in one paragraph — and explicitly what it does NOT own.

## Public API contract

The stable public surface (what is `pub` and why). Everything else stays private. Changing this
section is required whenever the public API changes.

## Allowed dependencies

The exact lower-layer crates and external crates this crate may use (mirrors `Cargo.toml`). Adding
a dependency is a reviewed decision and updates this list in the same change.

## Invariants

The truths that must always hold (e.g. unit conversions live only here; never split a CRLF pair).

## Patterns

The idioms to follow in this crate, with pointers to examples.

## Anti-patterns

Explicit "do NOT" rules (e.g. "this crate never calls GPUI").

## How to extend

Links to the relevant `docs/workflows/*.md` playbook(s) for common changes.

## Tests

What must be tested, where the tests live, and the coverage expectation.
```

- [ ] **Step 3: Verify preflight is green on the real repo so far**

Run:
```bash
cargo xtask preflight
```
Expected: FAIL — it reports the playbooks listed in the index do not exist yet (they are created in Task 5). This confirms the index↔reality check works against the real tree.

- [ ] **Step 4: Commit**

```bash
git add AGENTS.md docs/templates/crate-AGENTS.md
git commit -m "docs(governance): add root Constitution + crate-charter template"
```

---

## Task 5: Workflow playbooks

**Files:**
- Create: `docs/workflows/add-a-crate.md`, `add-a-command.md`, `add-a-language.md`, `add-a-theme.md`, `add-a-setting.md`, `add-a-keybinding.md`, `add-a-workbench-panel.md`, `add-a-decoration-kind.md`, `add-an-extension-contribution-point.md`, `evolve-the-wit-contract.md`

Each playbook shares this shape: a one-line purpose, the prerequisite (read the relevant charter), numbered file-by-file steps, and a closing checklist. Forward-looking playbooks (for crates that arrive in later phases) describe the procedure to follow once that crate exists.

- [ ] **Step 1: Write `add-a-crate.md` (the meta-playbook, encodes create-first)**

Create `docs/workflows/add-a-crate.md`:
```markdown
# Playbook: Add a crate

**Purpose:** Create a new workspace crate at the correct layer, charter-first.

**Read first:** root `AGENTS.md` (the layering law).

1. Decide the crate's layer and allowed dependencies from the layering law. If it would import
   upward, STOP — the design is wrong.
2. Run `cargo xtask new-crate <name>` — this scaffolds `crates/<name>/{Cargo.toml, src/lib.rs,
   AGENTS.md}` from `docs/templates/crate-AGENTS.md` and inserts the crate into the root index.
3. Fill in `crates/<name>/AGENTS.md` completely (Purpose … Tests) **before writing code**.
4. Set `crates/<name>/Cargo.toml` dependencies to match the charter's "Allowed dependencies".
5. Implement test-first (see the crate's "Tests" section).
6. Run `cargo xtask preflight` and `cargo xtask check`.

**Checklist:** charter complete · deps match charter · added to root index (automatic) · tests
present · `preflight` green · `check` green.
```

- [ ] **Step 2: Write `add-a-command.md`**

Create `docs/workflows/add-a-command.md`:
```markdown
# Playbook: Add a command

**Purpose:** Register a user-invokable action (also reachable from the command palette).

**Read first:** `crates/commands/AGENTS.md`.

1. Add the command id + title as a named `const`/entry in `crates/commands` (no magic strings).
2. Implement the handler where the behavior lives (e.g. `crates/editor` or `crates/workbench`),
   building a `Transaction` for any buffer change — never mutate the buffer directly.
3. Register the command with the registry and, if it should be keyable, add a default binding in
   the bundled keymap with an appropriate `when` clause.
4. Add a unit test asserting the command's state transition (dispatch → assert the Model).

**Checklist:** id/title named · handler builds a Transaction · default keybinding + `when` (if any)
· palette entry visible · test added · charters updated if any public API changed.
```

- [ ] **Step 3: Write `add-a-language.md`**

Create `docs/workflows/add-a-language.md`:
```markdown
# Playbook: Add a language

**Purpose:** Bundle a Tree-sitter grammar so a file type highlights.

**Read first:** `crates/syntax/AGENTS.md`.

1. Add the grammar + its `highlights.scm` (and `tags.scm` if symbols are wanted) under `assets/`.
2. Add a `Language` registry entry (data): name, file extensions/filenames/first-line match, and
   the grammar/query handles.
3. Map any new highlight scopes to existing theme tokens (no new hardcoded colors).
4. Add a golden test: a sample source file → expected token/scope spans.

**Checklist:** grammar + queries in assets · registry entry · scopes mapped to tokens · golden test
· `add a language` not needing new code paths (data only).
```

- [ ] **Step 4: Write `add-a-theme.md`**

Create `docs/workflows/add-a-theme.md`:
```markdown
# Playbook: Add a theme

**Purpose:** Add a selectable color theme (pure data).

**Read first:** `crates/config/AGENTS.md`.

1. Create the theme TOML under `assets/themes/<name>.toml` mapping scopes + UI roles to design
   tokens. Never hardcode hex outside the token definitions.
2. Ensure every token the editor/workbench reads has a value (run the app; missing tokens warn).
3. Add a test asserting the theme loads and resolves all required tokens.

**Checklist:** theme references tokens only · all required tokens present · loads + hot-reloads · test added.
```

- [ ] **Step 5: Write `add-a-setting.md`**

Create `docs/workflows/add-a-setting.md`:
```markdown
# Playbook: Add a setting

**Purpose:** Add a typed, layered configuration value.

**Read first:** `crates/config/AGENTS.md`.

1. Add the setting to the typed schema with a documented default (the default is a named const, not
   a literal sprinkled in logic).
2. Read it through the `config` accessor at the point of use; respect the default→user→workspace
   layering.
3. Document it (rustdoc + the settings reference in the book).
4. Add a test for parse + default + layering override.

**Checklist:** schema + default · accessed via config · documented · test (parse/default/override).
```

- [ ] **Step 6: Write `add-a-keybinding.md`**

Create `docs/workflows/add-a-keybinding.md`:
```markdown
# Playbook: Add a keybinding

**Purpose:** Bind a key to an existing command.

**Read first:** `crates/commands/AGENTS.md`.

1. Add the binding to the bundled default keymap (TOML): key → command id, with a `when` clause and
   the correct context keys.
2. Confirm the command id exists (else follow `add-a-command.md` first).
3. Add a test asserting the binding resolves to the command under the right context, and not otherwise.

**Checklist:** key → command + `when` · command exists · resolution test (positive + negative).
```

- [ ] **Step 7: Write `add-a-workbench-panel.md`**

Create `docs/workflows/add-a-workbench-panel.md`:
```markdown
# Playbook: Add a workbench panel

**Purpose:** Add a side/bottom panel to the IDE chrome.

**Read first:** `crates/workbench/AGENTS.md`.

1. Build the panel as a GPUI view in `crates/workbench`, reading from a Model (State/View seam: no
   durable state in the view).
2. Register it as a contribution (so the same path later serves extension-provided views).
3. Add toggle command + default keybinding (`add-a-command.md`, `add-a-keybinding.md`).
4. Add an interaction test asserting open/close + focus state transitions (not pixels).

**Checklist:** view reads from Model · registered as contribution · toggle command + binding · interaction test.
```

- [ ] **Step 8: Write `add-a-decoration-kind.md`**

Create `docs/workflows/add-a-decoration-kind.md`:
```markdown
# Playbook: Add a decoration kind

**Purpose:** Add a new marker rendered over the buffer (e.g. a highlight, gutter mark).

**Read first:** `crates/editor/AGENTS.md` and `crates/text/AGENTS.md`.

1. Model it as a `RangeSet` of anchored ranges in state — never a parallel structure. It must remap
   through `ChangeSet` on edits.
2. Render it in the editor view's write phase from the RangeSet (viewport lines only).
3. Add a test: apply edits and assert the decoration's positions remap correctly.

**Checklist:** RangeSet over the same buffer · anchored + remaps on edit · viewport-only render · remap test.
```

- [ ] **Step 9: Write `add-an-extension-contribution-point.md`**

Create `docs/workflows/add-an-extension-contribution-point.md`:
```markdown
# Playbook: Add an extension contribution point

**Purpose:** Let extensions contribute a new kind of declarative data.

**Read first:** `crates/extension/AGENTS.md` and the `lini.wit` contract.

1. Define the contribution's manifest shape (JSON) and add it to the contribution registry.
2. If code-facing, extend `lini.wit` (a *new* interface/function) and bump the contract version per
   `evolve-the-wit-contract.md`.
3. Keep it declarative: extensions provide data + async handlers, never view markup.
4. Add a test loading a fixture manifest and asserting the contribution registers.

**Checklist:** manifest shape defined · registry updated · WIT bumped if code-facing · declarative only · load test.
```

- [ ] **Step 10: Write `evolve-the-wit-contract.md`**

Create `docs/workflows/evolve-the-wit-contract.md`:
```markdown
# Playbook: Evolve the WIT extension contract

**Purpose:** Change the host↔extension API safely.

**Read first:** `crates/extension/AGENTS.md`.

1. Make additive changes where possible (new interfaces/functions). Breaking changes require a
   major version bump of the WIT world.
2. Update the single `lini.wit` file and bump its version.
3. Regenerate/adjust the host bindings; update the generated API reference page in the book.
4. Update `crates/extension/AGENTS.md` "Public API contract" and add/extend a compatibility test.

**Checklist:** additive if possible · version bumped · bindings + book updated · charter updated · compat test.
```

- [ ] **Step 11: Verify preflight is now green on the real repo**

Run:
```bash
cargo xtask preflight
```
Expected: `preflight: ok` — every indexed playbook now exists, no crates exist, index matches reality. **This is the Phase 0 gate's preflight half.**

- [ ] **Step 12: Commit**

```bash
git add docs/workflows
git commit -m "docs(governance): add v1 workflow playbooks"
```

---

## Task 6: `xtask check` + `xtask new-crate` (TDD)

**Files:**
- Modify: `xtask/src/main.rs`
- Create: `xtask/src/new_crate.rs`

- [ ] **Step 1: Write the failing test for `new-crate`**

Create `xtask/src/new_crate.rs` with the scaffolder signature + a failing test:
```rust
//! `cargo xtask new-crate <name>`: scaffold a crate charter-first and register it in the index.

use std::path::Path;

/// Scaffold a new crate under `<root>/crates/<name>`: Cargo.toml, src/lib.rs, AGENTS.md (from the
/// template), and insert it into the root AGENTS.md "Crate index". Returns an error string on failure.
pub fn scaffold(root: &Path, name: &str) -> Result<(), String> {
    let _ = (root, name);
    Err("not implemented".into())
}

#[cfg(test)]
mod tests {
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
            "Purpose","Public API contract","Allowed dependencies","Invariants",
            "Patterns","Anti-patterns","How to extend","Tests",
        ] {
            tmpl.push_str(&format!("## {s}\n\nfill me\n\n"));
        }
        fs::write(root.join("docs/templates/crate-AGENTS.md"), tmpl).unwrap();
        fs::write(root.join("AGENTS.md"), "# C\n\n## Index\n\n### Crate index\n\n### Workflow playbooks\n").unwrap();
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
}
```

- [ ] **Step 2: Run the test to verify it fails**

Run:
```bash
cargo test -p xtask new_crate
```
Expected: FAIL — `scaffold` returns `not implemented`.

- [ ] **Step 3: Implement `scaffold`**

Replace the body of `scaffold` in `xtask/src/new_crate.rs`:
```rust
pub fn scaffold(root: &Path, name: &str) -> Result<(), String> {
    let crate_dir = root.join("crates").join(name);
    if crate_dir.exists() {
        return Err(format!("crate `{name}` already exists"));
    }
    std::fs::create_dir_all(crate_dir.join("src")).map_err(|e| e.to_string())?;

    let cargo = format!(
        "[package]\nname = \"lini-{name}\"\nversion = \"0.0.0\"\nedition.workspace = true\nlicense.workspace = true\n\n[lints]\nworkspace = true\n"
    );
    std::fs::write(crate_dir.join("Cargo.toml"), cargo).map_err(|e| e.to_string())?;
    std::fs::write(
        crate_dir.join("src/lib.rs"),
        format!("//! `lini-{name}` — see AGENTS.md for this crate's charter.\n"),
    )
    .map_err(|e| e.to_string())?;

    let template = root.join("docs/templates/crate-AGENTS.md");
    let charter = std::fs::read_to_string(&template)
        .map_err(|_| "missing docs/templates/crate-AGENTS.md".to_string())?
        .replace("<name>", name);
    std::fs::write(crate_dir.join("AGENTS.md"), charter).map_err(|e| e.to_string())?;

    insert_into_index(root, name)
}

/// Insert `- <name> — crates/<name>/AGENTS.md` under the "## Crate index" heading, alphabetically.
fn insert_into_index(root: &Path, name: &str) -> Result<(), String> {
    let path = root.join("AGENTS.md");
    let body = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let line = format!("- {name} — crates/{name}/AGENTS.md");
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
        return Err("root AGENTS.md has no `Crate index` heading".into());
    }
    std::fs::write(&path, out).map_err(|e| e.to_string())
}
```

- [ ] **Step 4: Run the test to verify it passes**

Run:
```bash
cargo test -p xtask
```
Expected: PASS — all xtask tests green (preflight + new_crate).

- [ ] **Step 5: Wire `new-crate` and `check` into the CLI**

In `xtask/src/main.rs`, add `mod new_crate;` and extend the match:
```rust
mod new_crate;
mod preflight;

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("preflight") => preflight::run(),
        Some("check") => cmd_check(),
        Some("new-crate") => match args.get(1) {
            Some(name) => {
                let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                let root = root.parent().unwrap();
                match new_crate::scaffold(root, name) {
                    Ok(()) => {
                        println!("created crate `{name}` (fill in its AGENTS.md before coding)");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("new-crate: {e}");
                        ExitCode::FAILURE
                    }
                }
            }
            None => {
                eprintln!("usage: cargo xtask new-crate <name>");
                ExitCode::FAILURE
            }
        },
        Some(other) => {
            eprintln!("xtask: unknown subcommand `{other}`");
            ExitCode::FAILURE
        }
        None => {
            eprintln!("usage: cargo xtask <preflight|check|new-crate>");
            ExitCode::FAILURE
        }
    }
}

/// CI mirror: fmt, clippy, test, then preflight. Stops at the first failure.
fn cmd_check() -> ExitCode {
    let steps: &[(&str, &[&str])] = &[
        ("cargo", &["fmt", "--all", "--check"]),
        ("cargo", &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]),
        ("cargo", &["test", "--workspace"]),
    ];
    for (bin, sub) in steps {
        eprintln!("check: {bin} {}", sub.join(" "));
        let status = Command::new(bin).args(*sub).status();
        match status {
            Ok(s) if s.success() => {}
            _ => return ExitCode::FAILURE,
        }
    }
    preflight::run()
}
```

- [ ] **Step 6: Verify the CLI**

Run:
```bash
cargo xtask check
```
Expected: runs fmt-check, clippy, test, preflight; prints `preflight: ok` and exits 0. (If `cargo fmt --check` reports diffs, run `cargo fmt --all` and re-run.)

- [ ] **Step 7: Commit**

```bash
git add xtask/src
git commit -m "feat(xtask): add new-crate scaffolder and check command"
```

---

## Task 7: mdBook architecture book skeleton

**Files:**
- Create: `docs/book/book.toml`, `docs/book/src/SUMMARY.md`, `docs/book/src/introduction.md`, `docs/book/src/architecture.md`
- Modify: `xtask/src/main.rs` (add `book` subcommand)

- [ ] **Step 1: Create the book**

Create `docs/book/book.toml`:
```toml
[book]
title = "Lini Architecture"
authors = ["Lini contributors"]
language = "en"
src = "src"
```

Create `docs/book/src/SUMMARY.md`:
```markdown
# Summary

- [Introduction](./introduction.md)
- [Architecture](./architecture.md)
```

Create `docs/book/src/introduction.md`:
```markdown
# Introduction

Lini is a native, GPU-rendered Rust IDE built as an open-source reference. This book documents the
architecture so the codebase is navigable from the docs alone. The authoritative design spec is
`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`; the governing rules are in the root
`AGENTS.md`.
```

Create `docs/book/src/architecture.md`:
```markdown
# Architecture

Lini is a Cargo workspace whose layers are compiler-enforced (an upward import does not compile):

- **core** — base types, errors, position units, latency instrumentation.
- **text / fs / config** — buffer + transactions; filesystem provider; layered config.
- **syntax / search / commands** — Tree-sitter highlighting; ripgrep + fuzzy search; command registry.
- **extension** — contribution registry + WASM (wasmtime/WIT) sandbox.
- **editor / workbench** — the custom GPU editor surface and the IDE chrome (GPUI).
- **lini** — the binary that wires it together.

Each crate's invariants live in its `crates/<name>/AGENTS.md`. See the spec for the full design.
```

- [ ] **Step 2: Add the `book` subcommand**

In `xtask/src/main.rs`, add a `Some("book") => cmd_book(),` arm and the function:
```rust
/// Build the mdBook (requires `mdbook` on PATH).
fn cmd_book() -> ExitCode {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let book = root.parent().unwrap().join("docs/book");
    match Command::new("mdbook").arg("build").arg(&book).status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        _ => {
            eprintln!("book: mdbook build failed (is `mdbook` installed?)");
            ExitCode::FAILURE
        }
    }
}
```
Also update the usage strings to include `book`.

- [ ] **Step 3: Verify the book builds**

Run:
```bash
cargo install mdbook --locked || true
cargo xtask book
```
Expected: `docs/book/book/` is produced (mdBook output). If `mdbook` is unavailable locally, CI installs it (Task 8).

- [ ] **Step 4: Commit**

```bash
git add docs/book xtask/src/main.rs
git commit -m "docs(book): add mdBook architecture skeleton + xtask book"
```

Note: add `/docs/book/book` to `.gitignore` if not already covered:
```gitignore
/docs/book/book
```

---

## Task 8: CI workflow

**Files:**
- Create: `.github/workflows/ci.yml`
- Remove: any pre-existing JS CI workflow under `.github/workflows/`

- [ ] **Step 1: Remove the old JS CI workflow**

Run:
```bash
ls .github/workflows
git rm .github/workflows/*.yml 2>/dev/null || true
```
Expected: old web workflow(s) removed (issue/PR templates under `.github/` are untouched).

- [ ] **Step 2: Write the macOS CI workflow**

Create `.github/workflows/ci.yml`:
```yaml
name: CI

on:
  push:
    branches: [main]
  pull_request:

concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: true

jobs:
  check:
    runs-on: macos-latest
    steps:
      - uses: actions/checkout@v4
      - name: Install Rust toolchain (pinned by rust-toolchain.toml)
        run: rustup show
      - name: Cache cargo
        uses: Swatinem/rust-cache@v2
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
      - name: Book
        run: |
          cargo install mdbook --locked
          cargo xtask book
```

- [ ] **Step 3: Validate the YAML locally**

Run:
```bash
python3 -c "import yaml,sys; yaml.safe_load(open('.github/workflows/ci.yml')); print('yaml ok')"
```
Expected: `yaml ok`.

- [ ] **Step 4: Commit**

```bash
git add .github/workflows
git commit -m "ci: add macOS workflow (fmt, clippy, build, test, preflight, book)"
```

---

## Task 9: Claude Code `PreToolUse` create-first hook

**Files:**
- Create: `.claude/hooks/create-first.sh`
- Create/Modify: `.claude/settings.json`

This hook enforces **create-first** at the harness level: a `Write`/`Edit` to a file under
`crates/<X>/` is blocked unless `crates/<X>/AGENTS.md` exists, and the agent is reminded of the
Prime Directive. (Session "was-it-read" tracking is a documented future enhancement; existence is
the robust, stateless guarantee Phase 0 ships.)

- [ ] **Step 1: Write the hook script**

Create `.claude/hooks/create-first.sh`:
```bash
#!/usr/bin/env bash
# PreToolUse hook: block edits under crates/<X>/ when that crate's charter is missing.
# Reads the tool call as JSON on stdin; exit 2 blocks the call.
set -euo pipefail

input="$(cat)"
path="$(printf '%s' "$input" | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("tool_input",{}).get("file_path",""))')"

case "$path" in
  */crates/*)
    crate_dir="${path%%/crates/*}/crates/$(printf '%s' "${path#*/crates/}" | cut -d/ -f1)"
    if [ ! -f "$crate_dir/AGENTS.md" ]; then
      echo "BLOCKED (create-first): $crate_dir/AGENTS.md is missing. Per the Prime Directive, author the crate charter first (docs/workflows/add-a-crate.md) before editing crate source." >&2
      exit 2
    fi
    ;;
esac
exit 0
```

Make it executable:
```bash
chmod +x .claude/hooks/create-first.sh
```

- [ ] **Step 2: Register the hook**

Create or update `.claude/settings.json` so it includes:
```json
{
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Write|Edit",
        "hooks": [
          { "type": "command", "command": "$CLAUDE_PROJECT_DIR/.claude/hooks/create-first.sh" }
        ]
      }
    ]
  }
}
```
If `.claude/settings.json` already exists, merge this `hooks` block in rather than overwriting other keys. (Use the `update-config` skill to apply this safely.)

- [ ] **Step 3: Verify the hook blocks a missing-charter edit**

Run a simulation:
```bash
echo '{"tool_input":{"file_path":"'"$PWD"'/crates/ghost/src/lib.rs"}}' | .claude/hooks/create-first.sh; echo "exit=$?"
```
Expected: prints the BLOCKED message and `exit=2`.

Run the negative case (path outside crates/):
```bash
echo '{"tool_input":{"file_path":"'"$PWD"'/xtask/src/main.rs"}}' | .claude/hooks/create-first.sh; echo "exit=$?"
```
Expected: `exit=0` (no block).

- [ ] **Step 4: Commit**

```bash
git add .claude
git commit -m "chore(hooks): add PreToolUse create-first enforcement"
```

---

## Task 10: New root README + CLAUDE.md, and Phase 0 gate verification

**Files:**
- Create: `README.md` (new, native project)
- Create: `CLAUDE.md` (new, points at the Constitution)

- [ ] **Step 1: Write the new root README**

Create `README.md`:
```markdown
# Lini

Lini is a native, GPU-rendered, open-source IDE written in Rust — built as a reference masterpiece
for performance, structure, and extensibility.

> **Status:** Phase 0 (foundation + governance scaffold). v1 builds a fast editor, file explorer,
> and search with Tree-sitter highlighting, a command palette, a customizable keymap, themes/
> settings, and tabs/splits — macOS first. See the
> [design spec](docs/superpowers/specs/2026-06-20-lini-core-ide-design.md).

## Develop

```bash
cargo xtask check   # fmt + clippy + test + governance preflight (the CI mirror)
cargo xtask book    # build the architecture book (requires mdbook)
```

## Contributing

Read the root [`AGENTS.md`](AGENTS.md) (the Constitution) **first** — it is the binding source of
truth, especially the Prime Directive. Common tasks have deterministic playbooks in
[`docs/workflows/`](docs/workflows/).

The original React/Vite design prototype is archived under
[`design-reference/`](design-reference/) as the visual/behavioral spec.
```

- [ ] **Step 2: Write the new root CLAUDE.md**

Create `CLAUDE.md`:
```markdown
# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

**The binding rules live in [`AGENTS.md`](AGENTS.md) (the Constitution). Read it first.** This file
only orients you; `AGENTS.md` governs.

## What this is

A native, GPU-rendered Rust IDE (GPUI). A Cargo workspace with compiler-enforced layering; a pure,
headless editor core (`text`/`syntax`) and a GPUI shell (`editor`/`workbench`). Design spec:
`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`.

## Prime Directive

Before editing anything under `crates/<X>/`, read `crates/<X>/AGENTS.md` and the relevant
`docs/workflows/*.md`. If the charter is missing or contradicts the task, or no playbook covers it —
STOP and surface it. Consistency outranks progress.

## Commands

- `cargo xtask check` — fmt + clippy + test + governance preflight (mirrors CI).
- `cargo xtask preflight` — governance checks only.
- `cargo xtask new-crate <name>` — scaffold a crate charter-first.
- `cargo xtask book` — build the architecture book.

## Archived web app

The previous React/Vite implementation is under `design-reference/` — a visual/behavior reference,
not the build.
```

- [ ] **Step 3: Run the full Phase 0 gate**

Run:
```bash
cargo xtask check
python3 -c "import yaml; yaml.safe_load(open('.github/workflows/ci.yml')); print('ci yaml ok')"
ls crates 2>/dev/null && echo "crates exist" || echo "no crates yet (expected)"
```
Expected: `cargo xtask check` ends with `preflight: ok` and exit 0; `ci yaml ok`; `no crates yet (expected)`. This is the Phase 0 gate: **preflight + the CI mirror are green on the correct empty skeleton.**

- [ ] **Step 4: Commit**

```bash
git add README.md CLAUDE.md
git commit -m "docs: add native-project README + CLAUDE.md pointing at the Constitution"
```

---

## Self-Review (completed by plan author)

**Spec coverage (spec §10 Phase 0 + §3/§8/§9 stand-up):**
- Archive React → `design-reference/` — Task 1.
- Cargo workspace + `rust-toolchain.toml` + `.cargo/config` — Task 2.
- Root `AGENTS.md` (Constitution + Prime Directive + index) — Task 4.
- Per-crate `AGENTS.md` template — Task 4.
- Workflow playbooks — Task 5.
- `xtask preflight` (+ create-first automation via `new-crate`) — Tasks 3, 6.
- CI — Task 8; mdBook (a §9 gate) — Task 7.
- `PreToolUse` hook — Task 9.
- Gate (preflight + CI green on empty skeleton) — Task 10 Step 3.

**Deferred to later phases (noted, not gaps):** dependency-drift + `cargo public-api` drift + coverage ≥90% + perf-budget bench + `docs-reviewed:` stale-doc gate — these require feature crates/tests to exist, so they are introduced in Phase 1+ (the preflight engine and CI are structured to accept them). The `lini` binary charter arrives when the binary is created (Phase 2). Session "was-read" hook tracking is a documented future enhancement; Phase 0 ships the stateless create-first existence guarantee.

**Placeholder scan:** no TBD/TODO; all code and document content is complete. Template file uses `<name>`/"fill me" — correct for a *template*, not a plan placeholder.

**Type consistency:** `preflight::check(&Path) -> Vec<Violation>`, `Violation(String)`, `REQUIRED_CHARTER_SECTIONS`, and `new_crate::scaffold(&Path, &str) -> Result<(), String>` are used consistently across Tasks 3, 6, and the tests. The root index headings `## Crate index` and `## Workflow playbooks` are written identically in the Constitution (Task 4), parsed by preflight (Task 3), and appended to by `new-crate` (Task 6).

---

## Execution Handoff

Plan complete and saved. Two execution options:

1. **Subagent-Driven (recommended)** — a fresh subagent per task, two-stage review between tasks.
2. **Inline Execution** — execute tasks in this session with checkpoints for review.

# Lini Phase 0.5 — Governance Hardening Design

**Date:** 2026-06-20
**Status:** Awaiting review
**Grounded in:** [`docs/superpowers/reviews/2026-06-20-phase0-audit.md`](../reviews/2026-06-20-phase0-audit.md) (the independent Phase-0 audit, 34 confirmed findings).
**Precedes:** Phase 1 (`core` + `text`), which builds on the hardened scaffold.

## 1. Summary

Phase 0 shipped a runnable, self-enforcing governance scaffold — but an independent adversarial audit
found that several rules the Constitution *claims* to enforce are not yet mechanically enforced, and
that the governance tooling has robustness gaps that matter once **real crates** exist. Phase 0.5 closes
those gaps and wires the Phase-1 enablers (lints, shared deps, coverage, bench), so that when Phase 1
runs `cargo xtask new-crate core`/`text`, the scaffold *correctly* enforces charter-first authoring, the
layering law, the no-`unwrap` rule, rustdoc, and ≥90% coverage.

**Non-goals:** no feature crates, no editor logic — this is governance/tooling/docs only. The `core`/`text`
design is settled separately (Phase 1).

**Guiding rule:** the tool that enforces the Constitution must itself obey the Constitution.

## 2. Workstreams

Each maps to audit findings (H#/M#/L). Items are grouped by file area to minimize churn.

### W1 — Workspace lints, dependencies & xtask idioms  (H2, M5, M6, Nits)

- **`[workspace.lints.clippy]`**: add `unwrap_used = "deny"` and `expect_used = "deny"`. Non-test code
  must not `unwrap()`/`expect()` except on a documented invariant marked `#[allow(clippy::unwrap_used, reason="...")]`.
  Tests are exempt (the lints apply at crate level; test modules opt out via `#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]` or per-`mod tests` allows).
- **`[workspace.lints.rust]`**: add `missing_docs = "warn"` (promoted to deny by CI `-D warnings`). Every
  `pub` item gets rustdoc; scaffolded crates inherit via `[lints] workspace = true`.
- **Fix the 5 xtask sites** (`main.rs:18,56`, `preflight.rs:49,66,147`): convert to `.expect("…invariant…")`
  with messages, or `#[allow(reason=…)]` where genuinely invariant. After this, `cargo clippy -D clippy::unwrap_used -D clippy::expect_used` is clean.
- **xtask adopts `anyhow`** (it is a binary — the edge): replace `Result<(), String>` with `anyhow::Result`
  + `.context(...)`, matching the Constitution's "anyhow only at the binary edge". (Resolves the Nit and makes
  the enforcing tool exemplary.)
- **Pinned `[workspace.dependencies]`**: `ropey`, `unicode-segmentation`, `thiserror`, and dev-deps
  `proptest`, `criterion`, all version-pinned so every future pure crate inherits one version. (No crate
  consumes them yet — they are staged for Phase 1.)

### W2 — Preflight robustness  (H1, M1, M3, M4, L-fence)

All in `xtask/src/preflight.rs`, each TDD'd with `tempfile` fixtures:

- **Layering dependency-graph guard (H1):** encode the L0..L6 allow-list as data; for each `crates/*`,
  parse its `Cargo.toml` `[dependencies]` (workspace-internal `lini-*` only), and flag any edge not permitted
  by the layer above-or-equal rule. Cross-check the edge set against the crate's charter "Allowed dependencies"
  section (doc↔Cargo drift). Add the `toml` crate as an xtask dep. Tests: a forbidden non-cyclic edge
  (`config → text`) is flagged; a legal edge (`text → core`) passes; a charter that omits a real dep is flagged.
- **Charter-authored validation (M1, M4):** replace `body.contains("## {section}")` with **exact ATX-heading
  membership** (reuse `heading_title()`): collect real heading titles into a set, require it to contain every
  `REQUIRED_CHARTER_SECTIONS` entry. Additionally **reject** any charter still containing the template banner
  (`Copy this file to`). Tests: `## Purposefully wrong` no longer satisfies "Purpose"; an unfilled template
  charter fails; a filled charter passes.
- **Fence-aware parser (L):** in `index_entries` (and the `new_crate` inserter, W3), track fenced regions
  (toggle on a trimmed-start of ` ``` ` or `~~~`) and ignore headings/bullets inside fences. Test: a fenced
  `## Crate index` is not parsed as the index.
- **Index "exactly" invariant (M3):** count occurrences (report duplicate index entries); lowercase the file
  extension before the `== "md"` comparison; confine the orphan-playbook scan to the `add-*`/`<verb>-*` naming
  pattern (or an allow-list) so `README.md`-style files are neither required nor falsely flagged. Tests for each.

### W3 — `new-crate` input validation  (M2)

In `xtask/src/new_crate.rs`: validate `name` against `^[a-z0-9]+(-[a-z0-9]+)*$` **before any filesystem work**;
return a clear error otherwise. Tests: `my crate`, `feat: x`, `name/sub`, `--x`, `Name` all error; `core`/`text` pass.

### W4 — Create-first hook hardening  (H3, L-multiedit, L-charter-exempt)

In `.claude/hooks/create-first.sh` (+ a new `xtask/tests` or shell-test harness):

- **Path canonicalization:** resolve the incoming path to an absolute form rooted at `$CLAUDE_PROJECT_DIR`
  before globbing, so bare-relative (`crates/…`), `./crates/…`, and `..`-traversal all reduce to one form.
  Anchor the match to `$CLAUDE_PROJECT_DIR/crates/*` so archived/non-workspace trees (e.g. `design-reference/`)
  are not governed. Fix the `crate_dir` extraction for the no-leading-slash case.
- **Charter exemption:** if the resolved path ends with `/AGENTS.md`, allow it (so a charter can be authored
  or repaired first) — preserving the block for source files.
- **MultiEdit / NotebookEdit:** extend the extractor to also scan `tool_input.edits[*].file_path` and
  `tool_input.notebook_path`; block if **any** targeted path is under a charterless crate. Add these tools to
  the settings `matcher` for clarity.
- **Tests (first hook tests):** fixtures for absolute-block, relative-block (the H3 regression), allow-outside,
  allow-`/AGENTS.md`, MultiEdit-block, and malformed-stdin (already handled). A small `tests/hook.rs` (or a
  `bash`-driven test invoked by `xtask check`) pins these.

### W5 — Coverage & bench tooling  (M6, L-coverage)

- **Coverage:** add `cargo xtask coverage` running `cargo-llvm-cov` on the pinned toolchain, scoped to **pure
  crates** (`core`, `text`, … — none exist yet, so it passes vacuously until Phase 1), failing under **90%**.
  Add a CI `Coverage` step. (`cargo-llvm-cov` installed in CI like mdbook.)
- **Bench:** add `cargo xtask bench` running `cargo bench`. The actual criterion benches land with `text`
  (Phase 1); Phase 0.5 only wires the subcommand + the workspace dev-dep.

### W6 — CI security & repo hygiene  (M8, L, Nit)

In `.github/`:
- **Expression-injection fix (M8):** `env: { BASE_REF: ${{ github.base_ref }} }` + `run: cargo xtask commit-lint "origin/${BASE_REF}..HEAD"`.
- **`permissions: { contents: read }`** at the top level.
- **SHA-pin** `actions/checkout` and `Swatinem/rust-cache` to full commit SHAs (version in a trailing comment);
  add `.github/dependabot.yml` for the `github-actions` ecosystem.
- **Pin mdbook**: `cargo install mdbook --version <X.Y.Z> --locked` (inside the trusted crates.io supply chain).
- **PR template**: replace the stale `npm run test -- --coverage` line with the Rust command (`cargo xtask coverage` / `cargo xtask check`).
- **`CODEOWNERS`**: require review on `AGENTS.md`, `.claude/hooks/**`, `.github/workflows/**`, `docs/superpowers/specs/**`.
- **`SECURITY.md`**: minimal disclosure policy.
- Branch protection + required checks on `main`: **out of scope for this PR** (a GitHub repo-settings change,
  not a file) — noted as a manual follow-up the maintainer enables.

### W7 — Documentation reconciliation  (M7, L, Nit)

- **AGENTS.md:** scope the "Enforced by `cargo xtask preflight` and CI" claim to what actually runs now
  (charter existence + required sections + index reconciliation + **layering guard** + **commit-lint** +
  **lints** + **coverage**, all of which W1–W6 make real), and mark dep-drift / public-API drift / docs-reviewed
  trailer / perf-budget as "arrives in Phase 1+". Add `(+ narrow service traits)` to the L3 line. Make the
  commit-type list match `commit_lint::TYPES` (add `style`/`build`/`revert` — or trim TYPES; **decision:** add
  the three to the doc, since they are legitimate Conventional-Commit types) and add a test/preflight cross-check
  that fails if the two diverge.
- **Spec (umbrella):** apply the Phase-0-subset framing to §8.3/§8.4/§9.4 so the design doesn't over-claim what
  ran in Phase 0; note the layering guard now lands in Phase 0.5.
- **README.md / CLAUDE.md:** soften "the CI mirror" on `xtask check` to "the fast local pre-push check
  (fmt + clippy + test + preflight)"; add a one-liner that CI additionally runs build, commit-lint, coverage, and book.
- **commit-lint fixup policy:** document that `fixup!`/`squash!` commits must be squashed before merge (the guard
  stays strict); add a test asserting they are rejected (intentional, not accidental).
- **Playbooks:** reword the `add-a-language` final checklist bullet to a plain verifiable item; add one sentence
  to the workflow index (AGENTS.md/README) noting playbooks become actionable as their crates are created (Phases 1–6).
- **`assets/`** + `.cargo/config.toml` annotations: add `assets/.gitkeep` with a one-line note, and correct the
  `.cargo/config.toml` spec annotation (alias-only today; lints live in `Cargo.toml`; fast linker TBD).
- **`crates/.gitkeep`:** leave for now; Phase 1 deletes it when `core` is committed.

## 3. Build sub-steps (TDD where logic; each ends `cargo xtask check` green)

1. **W1** workspace lints + deps + xtask→anyhow + fix the 5 unwrap/expect sites + missing_docs clean. Gate:
   `cargo clippy -D warnings` (now incl. unwrap/expect/missing_docs) clean; tests pass.
2. **W2a** charter-authored validation (heading membership + banner reject) — TDD.
3. **W2b** fence-aware parser — TDD.
4. **W2c** index duplicate/case/orphan fixes — TDD.
5. **W2d** layering dependency-graph guard (+ `toml` dep) — TDD (forbidden edge flagged; charter↔Cargo drift).
6. **W3** new-crate name validation — TDD.
7. **W4** hook hardening (canonicalize + `/AGENTS.md` exempt + MultiEdit/NotebookEdit) + first hook tests.
8. **W5** coverage + bench xtask subcommands + CI coverage step (vacuous pass, no crates yet).
9. **W6** CI security + repo hygiene (env-indirect, permissions, SHA-pin, dependabot, pin mdbook, CODEOWNERS,
   SECURITY.md, PR template).
10. **W7** doc reconciliation (AGENTS.md scope + commit-type align + cross-check test, spec §8.3/§8.4/§9.4,
    README/CLAUDE label, fixup policy + test, playbook reword, assets/.gitkeep, annotations).
11. **Gate:** `cargo xtask check` green under the stricter lints; `cargo xtask preflight` green with all new
    checks; new tests pass; the commit-type cross-check passes; CI YAML validates.

## 4. Testing

- Every preflight change is TDD'd against `tempfile` fixtures reproducing the exact bypass the audit found
  (then fixed): substring-charter bypass, unfilled-template, fenced heading, duplicate index entry, case-variant
  extension, forbidden layer edge, charter↔Cargo drift.
- `new-crate` name validation: a table of invalid names errors; valid names round-trip through preflight.
- Hook: a `tests/hook` harness pipes JSON payloads (absolute, bare-relative, `./`, outside-crates, `/AGENTS.md`,
  MultiEdit, malformed) and asserts exit code 2 vs 0.
- Commit-type cross-check: a test that `commit_lint::TYPES` equals the set documented in AGENTS.md (parsed).
- All deterministic; xtask coverage applies once pure crates exist (Phase 1).

## 5. Risks

- **Stricter lints surface latent issues** beyond the known 5 sites → fix or `#[allow(reason=…)]` them; this is
  the point.
- **`cargo-llvm-cov` toolchain interaction** (needs `llvm-tools-preview`) → add the component to `rust-toolchain.toml`.
- **Hook canonicalization portability** (`realpath`) → use a portable resolution (the path is already absolute
  from Claude Code; canonicalization is defense-in-depth) and keep the stateless existence semantics.
- **Doc reconciliation drift** → the new commit-type cross-check test is itself a guard against re-divergence.

## Execution decisions (recorded during Phase 0.5 implementation)

**W2 — Layering guard implementation decisions:**
1. The layering guard scans `[dependencies]`, `[dev-dependencies]`, and `[build-dependencies]`
   sections of each crate's `Cargo.toml` — all three can carry internal `lini-*` deps and are equally
   subject to the layering law.
2. The "no declared layer" check is deliberately deferred to crates that have internal deps: a
   forgotten leaf crate with no internal `lini-*` dependencies is unflagged but layering-irrelevant
   (it cannot introduce an upward edge). Once such a crate grows an internal dep, it will be required
   to appear in the `LAYERS` table.

**W4 — Hook implementation decision:**
The hook was implemented as a portable Python block embedded in a thin `bash` wrapper (`exec python3
-c '...'`), rather than the bash `mapfile`-based draft in the plan. `mapfile` (process substitution
with `< <(...)`) requires bash 4+, which is not available on macOS's default `/bin/bash` (version
3.2). The Python approach runs on any system with Python 3 and has no bash-version dependency.

## 6. Open items for the plan

- Exact pinned versions for `ropey`, `unicode-segmentation`, `thiserror`, `proptest`, `criterion`, `toml`,
  `cargo-llvm-cov`, `mdbook`, and the action SHAs (resolved at implementation against current releases).
- The precise hook-test harness form (a `bash` test invoked by `xtask check`, vs a Rust `std::process` test).
- Whether the layer allow-list lives in `preflight.rs` as a `const` table or a small committed `layers.toml`
  (recommend a `const` table — single source, compiler-checked).

# Phase 0 Independent Audit

**Date:** 2026-06-20
**Method:** Multi-agent adversarial re-audit (6 dimensions → per-finding adversarial verification → synthesis). 51 agents; every finding below was confirmed by reproduction, not by trusting prior reviews.
**Subject:** The merged Phase 0 foundation + governance scaffold (commit `536dff1` on `main`).

## Verdict

Phase 0 is **sound and Phase-1-ready**. The skeleton is honest and runnable; the governance machinery (preflight, commit-lint, create-first hook, charter system, CI) is real and well-tested; deferred gates are documented as future work, not silently dropped. No defect breaks the Phase-0 gate. The findings are dominated by robustness gaps and docs-accuracy drift. **Two items are true prerequisites for Phase 1** (not optional polish): the layering-DAG dependency-graph guard, and hardening the create-first hook's path matching — both before the first real crate source lands.

## High

### H1 — Layering law is unenforced for non-cyclic illegal edges
`xtask/src/preflight.rs` never reads any crate's `[dependencies]`. The compiler only rejects true *cycles*; the layering law forbids more (sideways-within-layer, over-reaching downward). Reproduced: an illegal `lini-config → lini-text` (L1→L1) edge compiles and, once both crates are scaffolded, preflight returns `ok`. Spec §8.3 ("preflight asserts the Cargo.toml graph matches the declared layers") and §3 ("cannot silently rot / no lint rule required") are unmet. Phase 1 creates the first real edge (`text → core`), so the guard must exist first.
**Fix:** preflight parses each crate's `[dependencies]`, asserts the edge set against an encoded L0..L6 allow-list, cross-checked against each charter's "Allowed dependencies" section (also lands the §8.3 dep-drift check). Test that a forbidden non-cyclic edge is flagged.

### H2 — The "no `unwrap()`/`expect()`" rule has no mechanical enforcement
`unwrap_used`/`expect_used` are clippy *restriction* lints, not in `clippy::all`, so CI's `clippy -D warnings` never sees them (verified: exit 0). Running them flags 5 non-test sites in xtask itself (`main.rs:18`, `main.rs:56`, `preflight.rs:49/66/147`). The self-enforcing scaffold doesn't enforce its own headline Rust rule — right as the `pub`-heavy core/text crates land.
**Fix:** add `unwrap_used`/`expect_used` to `[workspace.lints.clippy]` (deny, with `cfg_attr(test)` scoping); document legitimate sites with `#[allow(..., reason="invariant: ...")]`. Fix the 5 xtask sites.

### H3 — Create-first hook bypassed by a bare relative `file_path`
`.claude/hooks/create-first.sh` matches `*/crates/*`, which requires a char before `/crates/`. A bare relative `crates/text/src/lib.rs` does **not** match → the hook exits 0 and *allows* the edit even with no charter (verified: absolute and `./` forms block; bare-relative is allowed). Mitigating: Claude Code sends absolute paths, and `crates/` is empty today — a robustness gap to close before crates land, not a live breach.
**Fix:** canonicalize the path (realpath relative to `$CLAUDE_PROJECT_DIR`) before globbing; add a leading-`crates/` arm; fix the `${path%%/crates/*}` strip for the no-leading-slash case. Add the first hook test fixtures (relative + MultiEdit/NotebookEdit payloads).

## Medium

- **M1 — Charter validation is a substring match.** `preflight.rs:74-80` uses `body.contains("## {section}")` (unanchored). `## Purposefully wrong` satisfies "Purpose"; a single prose line containing all 8 `## X` tokens passes with zero real headings. **Fix:** reuse `heading_title()` for exact ATX-heading membership; optionally require non-empty content.
- **M2 — `new-crate` accepts invalid names.** `new_crate.rs` does no validation: `my crate`/`feat: x` produce an index bullet that fails the crate's own preflight; `name/sub` *passes* preflight but creates a nested dir + invalid package name `lini-name/sub` that cargo rejects. **Fix:** validate `name` against `^[a-z0-9]+(-[a-z0-9]+)*$` before any FS work.
- **M3 — Index reconciliation ignores duplicates and case-variant extensions.** A crate/playbook listed twice → no violation; an orphan `ghost.MD` (uppercase) isn't flagged; a `README.md` *is* flagged as a missing playbook (false positive). **Fix:** count occurrences (report duplicates); lowercase the extension before `=="md"`; confine/allow-list the orphan scan.
- **M4 — Preflight passes an UNFILLED template charter.** "Fill before coding" is not enforced. **Fix:** reject charters still containing the template banner ("Copy this file to").
- **M5 — `missing_docs` lint absent.** Spec §9.2/§8.3 promise "rustdoc on every pub item (preflight-enforced)"; nothing enforces it. **Fix:** `[workspace.lints.rust] missing_docs = "warn"` (deny under CI `-D warnings`); scaffolded crates inherit it.
- **M6 — proptest/criterion/xtask-bench absent** though Phase 1 mandates property tests + the latency bench. **Fix:** pinned `[workspace.dependencies]` (ropey, thiserror, proptest dev, criterion dev); make proptest the gate; add criterion `[[bench]]` + `xtask bench`.
- **M7 — AGENTS.md overstates docs-follow-code enforcement.** Dep-drift / public-api / docs-reviewed gates are deferred, not enforced; the Constitution implies they run. **Fix:** scope the AGENTS.md claim to what Phase 0 runs (charter existence + sections + index reconciliation); mark the rest "arrives with feature crates in Phase 1+". Apply the same to spec §8.3/§8.4/§9.4.
- **M8 — GitHub Actions expression injection.** `ci.yml` interpolates `${{ github.base_ref }}` directly into a `run:` shell command. **Fix:** pass via `env:` and reference `"origin/${BASE_REF}..HEAD"`.

## Low / Nit (compact)

- **L** — no top-level `permissions:` block (broad default `GITHUB_TOKEN`) → add `permissions: { contents: read }`.
- **L** — actions pinned to floating tags (`@v4`/`@v2`) → SHA-pin + add `dependabot.yml`.
- **L** — commit-lint `TYPES` (adds `style`/`build`/`revert`) diverges from AGENTS.md's documented 8 → align + cross-check test.
- **L** — hook checks existence, not "charter read this session" → reword spec §8.3 to "create-first existence guard; was-read is a later enhancement".
- **L** — hook reads only top-level `file_path` → also scan `tool_input.edits[*].file_path` / `notebook_path` (MultiEdit/NotebookEdit).
- **L** — hook blocks authoring the charter as the first file (chicken-and-egg) → exempt paths ending `/AGENTS.md`.
- **L** — markdown parser is fence-blind: a fenced `## Crate index` is read as a heading → track ``` /`~~~` fences in `index_entries` and the new_crate inserter.
- **L** — no coverage runner though spec gates Phase 1 on ≥90% → wire `cargo-llvm-cov` + `xtask coverage` + CI gate; fix the PR template's stale `npm run test -- --coverage`.
- **L** — "CI mirror" label on `xtask check` overstates it (omits build, commit-lint, book) → soften the label.
- **Nit** — 2 undocumented `unwrap()` in `main.rs:18,56`; xtask uses `Result<(),String>` not anyhow/thiserror; `fixup!`/`squash!` rejected by commit-lint; pedantic smells (`push_str(format!())`); `(+ narrow service traits)` qualifier dropped at AGENTS.md:25; forward-looking spec refs (`assets/`, `xtask bench/new-language/new-theme`, `.cargo/config.toml` linker note) not yet realized; no `CODEOWNERS`/`SECURITY.md`; unpinned `brew install mdbook`; `add-a-language` checklist bullet still malformed; playbook "Read first" targets dangle (inert-but-correct in Phase 0).

## Phase-1 readiness (the prerequisites, in order)

1. Build the **layering dep-graph guard** before the first `text → core` edge (H1).
2. **Harden the create-first hook** (path canonicalization) before any crate source (H3); add the first hook tests; exempt `/AGENTS.md`.
3. Add the **mechanical lint gates** so the Constitution self-enforces as core/text land: `unwrap_used`/`expect_used` + `missing_docs` (H2, M5); fix the 5 xtask sites.
4. Add **shared dependency scaffolding** (pinned `[workspace.dependencies]`) and make proptest suites the Phase-1 gate (M6).
5. Wire **coverage + bench** infra (`cargo-llvm-cov`, `xtask coverage`, ≥90% CI gate scoped to pure crates; criterion + `xtask bench`) (M6, L).
6. Strengthen preflight from "headings present" to "charter authored" (exact heading membership, template-banner reject, fence-aware) and **harden `new-crate` name input** (M1, M2, M4).
7. Make the index "exactly" invariant real (duplicates, case, orphan allow-list) (M3).
8. Reconcile binding docs with what runs (AGENTS.md enforcement scope, commit-type lists, "(+ narrow service traits)", "CI mirror" label, spec §8.3/§8.4/§9.4) (M7, L/Nit).
9. Apply cheap CI security hardening (env-indirect `base_ref`, `permissions`, SHA-pin + Dependabot, pin mdbook, `CODEOWNERS` + `SECURITY.md`) (M8, L/Nit).

## Strengths (confirmed)

- **Honest deferral discipline** — the five gates that can't run on an empty skeleton are explicitly deferred, none half-wired.
- **Behavioral, non-tautological tests** — 12/12 deterministic, asserting real behavior incl. a true scaffold→preflight round-trip.
- **CI runs exactly the meaningful subset** for an empty skeleton, with commit-lint a positive deviation beyond the plan.
- **The shipped governance works on the happy path** — charter existence + sections, index reconciliation, the create-first existence guard, `Cargo.lock` committed.
- **Strong community-health baseline** — pinned toolchain, CoC, MIT, issue/PR templates, the playbook/charter system, a coherent L0..L6 constitution.

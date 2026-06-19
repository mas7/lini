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

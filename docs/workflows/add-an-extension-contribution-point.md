# Playbook: Add an extension contribution point

**Purpose:** Let extensions contribute a new kind of declarative data.

**Read first:** `crates/extension/AGENTS.md` and the `lini.wit` contract.

1. Define the contribution's manifest shape (JSON) and add it to the contribution registry.
2. If code-facing, extend `lini.wit` (a *new* interface/function) and bump the contract version per
   `evolve-the-wit-contract.md`.
3. Keep it declarative: extensions provide data + async handlers, never view markup.
4. Add a test loading a fixture manifest and asserting the contribution registers.

**Checklist:** manifest shape defined · registry updated · WIT bumped if code-facing · declarative only · load test.

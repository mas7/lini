# Playbook: Evolve the WIT extension contract

**Purpose:** Change the host↔extension API safely.

**Read first:** `crates/extension/AGENTS.md`.

1. Make additive changes where possible (new interfaces/functions). Breaking changes require a
   major version bump of the WIT world.
2. Update the single `lini.wit` file and bump its version.
3. Regenerate/adjust the host bindings; update the generated API reference page in the book.
4. Update `crates/extension/AGENTS.md` "Public API contract" and add/extend a compatibility test.

**Checklist:** additive if possible · version bumped · bindings + book updated · charter updated · compat test.

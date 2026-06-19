# Playbook: Add a keybinding

**Purpose:** Bind a key to an existing command.

**Read first:** `crates/commands/AGENTS.md`.

1. Add the binding to the bundled default keymap (TOML): key → command id, with a `when` clause and
   the correct context keys.
2. Confirm the command id exists (else follow `add-a-command.md` first).
3. Add a test asserting the binding resolves to the command under the right context, and not otherwise.

**Checklist:** key → command + `when` · command exists · resolution test (positive + negative).

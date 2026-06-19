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

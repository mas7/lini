# Playbook: Add a workbench panel

**Purpose:** Add a side/bottom panel to the IDE chrome.

**Read first:** `crates/workbench/AGENTS.md`.

1. Build the panel as a GPUI view in `crates/workbench`, reading from a Model (State/View seam: no
   durable state in the view).
2. Register it as a contribution (so the same path later serves extension-provided views).
3. Add toggle command + default keybinding (`add-a-command.md`, `add-a-keybinding.md`).
4. Add an interaction test asserting open/close + focus state transitions (not pixels).

**Checklist:** view reads from Model · registered as contribution · toggle command + binding · interaction test.

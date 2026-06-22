# Playbook: Add a workbench panel

**Purpose:** Add a side/bottom panel to the IDE chrome.

**Read first:** `crates/workbench/AGENTS.md`.

1. Build the panel as a GPUI view in `crates/workbench`, reading from a Model (State/View seam: no
   durable state in the view). Implement `crate::panel::Panel` for the view — currently that means
   providing `fn title(&self) -> &str`.
2. Mount the panel in `Workbench`: add a typed `Entity<YourView>` field, construct it in
   `Workbench::new`, and render it in the sidebar (or bottom-bar when that area exists).
   **Phase 4 note:** there is no `BuiltinPanelRegistry` or `register_panel` function — panels are
   wired directly at construction time. When Phase 6 introduces the `lini-extension` contribution
   registry, this step changes to a contribution registration; update this playbook then.
3. Add toggle command + default keybinding (`add-a-command.md`, `add-a-keybinding.md`).
4. Add an interaction test asserting open/close + focus state transitions (not pixels).

**Checklist:** view implements `Panel` · mounted in `Workbench::new` · toggle command + binding · interaction test.

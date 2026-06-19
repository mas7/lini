# Playbook: Add a theme

**Purpose:** Add a selectable color theme (pure data).

**Read first:** `crates/config/AGENTS.md`.

1. Create the theme TOML under `assets/themes/<name>.toml` mapping scopes + UI roles to design
   tokens. Never hardcode hex outside the token definitions.
2. Ensure every token the editor/workbench reads has a value (run the app; missing tokens warn).
3. Add a test asserting the theme loads and resolves all required tokens.

**Checklist:** theme references tokens only · all required tokens present · loads + hot-reloads · test added.

# Playbook: Add a setting

**Purpose:** Add a typed, layered configuration value.

**Read first:** `crates/config/AGENTS.md`.

1. Add the setting to the typed schema with a documented default (the default is a named const, not
   a literal sprinkled in logic).
2. Read it through the `config` accessor at the point of use; respect the default→user→workspace
   layering.
3. Document it (rustdoc + the settings reference in the book).
4. Add a test for parse + default + layering override.

**Checklist:** schema + default · accessed via config · documented · test (parse/default/override).

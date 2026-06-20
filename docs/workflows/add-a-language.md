# Playbook: Add a language

**Purpose:** Bundle a Tree-sitter grammar so a file type highlights.

**Read first:** `crates/syntax/AGENTS.md`.

1. Add the grammar + its `highlights.scm` (and `tags.scm` if symbols are wanted) under `assets/`.
2. Add a `Language` registry entry (data): name, file extensions/filenames/first-line match, and
   the grammar/query handles.
3. Map any new highlight scopes to existing theme tokens (no new hardcoded colors).
4. Add a golden test: a sample source file → expected token/scope spans.

**Checklist:** grammar + queries in assets · registry entry · scopes mapped to theme tokens · golden test
· adding the language needed no new code paths (data + assets only).

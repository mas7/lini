# Playbook: Add a decoration kind

**Purpose:** Add a new marker rendered over the buffer (e.g. a highlight, gutter mark).

**Read first:** `crates/editor/AGENTS.md` and `crates/text/AGENTS.md`.

1. Model it as a `RangeSet` of anchored ranges in state — never a parallel structure. It must remap
   through `ChangeSet` on edits.
2. Render it in the editor view's write phase from the RangeSet (viewport lines only).
3. Add a test: apply edits and assert the decoration's positions remap correctly.

**Checklist:** RangeSet over the same buffer · anchored + remaps on edit · viewport-only render · remap test.

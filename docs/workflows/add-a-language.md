# Playbook: Add a language

**Purpose:** Bundle a Tree-sitter grammar so a file type highlights.

**Read first:** `crates/syntax/AGENTS.md`. Grammars are crates (not vendored `.scm` files): each
`tree-sitter-<lang>` crate ships the generated parser + an embedded highlights-query const. The
`grammar()` adapter in `crates/syntax/src/language.rs` papers over the per-crate const-naming quirks.

1. **Pin the grammar crate as part of the locked unit.** Add `tree-sitter-<lang> = "<ver>"` to the
   root `Cargo.toml` `[workspace.dependencies]` beside the other grammars, then reference it from
   `crates/syntax/Cargo.toml` with `.workspace = true`. The core + every grammar are ONE locked unit
   (ABI 13–15 against `tree-sitter 0.26`); never float a single grammar via `cargo update` — an ABI
   mismatch panics at `set_language`. The golden test (step 5) is the ABI check: if `set_language`
   fails, downgrade the version until it passes.
2. **Add a `LanguageId` variant** (with a doc comment — `missing_docs` is warn-level) in
   `language.rs`.
3. **Map the file extension(s)** to the new variant in `language_for_path`.
4. **Add a `grammar()` adapter row.** Confirm the crate's EXACT const names by reading its `lib.rs`
   under `~/.cargo/registry/src/.../tree-sitter-<lang>-<ver>/` — they vary: `LANGUAGE` vs
   `LANGUAGE_<DIALECT>` (e.g. `LANGUAGE_TYPESCRIPT`/`LANGUAGE_TSX`, `LANGUAGE_PHP`), and
   `HIGHLIGHTS_QUERY` vs `HIGHLIGHT_QUERY` (singular, e.g. js/c) vs a dialect-specific name (e.g.
   `tree-sitter-md`'s `HIGHLIGHT_QUERY_BLOCK`). Use
   `tree_sitter::Language::from(tree_sitter_<lang>::LANGUAGE…)` and the query const as `&'static str`.
   Record the confirmed names in the `# Grammar const patterns` doc block above `grammar()`.
5. **Add a golden test** row in `every_grammar_loads_compiles_and_styles`: a known snippet whose
   `set_language` succeeds (the per-language ABI assertion), highlights query compiles, parses, and
   yields ≥1 non-default run (exempt a grammar from the styled-run assertion only if it is wired
   parse-only). Injections (e.g. JS/CSS-in-HTML) are deferred — outer-language grammars only (spec D7).

**Checklist:** grammar crate pinned into the locked unit (workspace dep + `.workspace=true`) ·
`LanguageId` variant (+doc) · extension mapping · `grammar()` adapter row with confirmed const names ·
golden test (ABI load + query compile + styled run) · adding the language needed no new code paths
(registry data + a golden test only).

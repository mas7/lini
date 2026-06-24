# Playbook: Evolve the WIT extension contract

**Purpose:** Additively extend the `lini:ext` WASM API (`crates/extension/wit/lini.wit`) without
breaking existing guest extensions or the frozen-surface compatibility test.

**Read first:** `crates/extension/AGENTS.md` (Public API contract) · `crates/extension/tests/wit_compat.rs`
(FROZEN_SURFACE const) · `crates/extension/wit/lini.wit` (the frozen v0 world).

---

## Rule: ADDITIVE ONLY

The v0 surface is frozen. You MUST NOT change or remove any import or export that already appears
in `FROZEN_SURFACE`. `wit_compat.rs` detects any such drift and fails CI.

---

## Steps

1. **Add new items to `lini.wit` — NEVER remove or rename existing ones.**
   - New functions go inside the `world extension` block (imports for host APIs, exports for guest
     entry points) or inside the `interface types` block (new `record`, `enum`, or `variant`).
   - Bump the world version: `@0.1.0 → @0.2.0` (or the next minor number if `@0.2.0` already exists).
     The `package` line and the world name must stay `lini:ext`.

2. **Append new signatures to `FROZEN_SURFACE` in `crates/extension/tests/wit_compat.rs`.**
   - The existing v0 block stays verbatim — the test asserts that every line in the const still
     appears in the file unchanged. Only APPEND new-version lines after the existing block.
   - Follow the same format already used: one canonical string per import/export/type, matching
     the exact spelling in `lini.wit`.

3. **Update the host bindings (if the host runtime exists).**
   - `crates/extension/src/host.rs` calls `component::bindgen!` — re-run / extend as needed so
     the generated trait reflects the new items.
   - Add the corresponding `guarded_*` dispatch method(s) to `impl ExtensionImports` so
     capability-gating is enforced for each new import before it reaches the guest.

4. **Update `crates/extension/AGENTS.md` "Public API contract"** if the host Rust surface (the
   trait method names) changed.

5. **Update the book API page** (`docs/book/src/lini-wit.md`):
   - The page embeds the real `lini.wit` via `{{#include …}}` — the build will pick up the new
     content automatically. But if you added capability-mapping rows, extend the table in that page.

6. **Re-run the host/guest round-trip integration test** (`crates/extension/tests/host_integration.rs`
   — lands in a later workstream). That test loads the `word-count` wasm fixture and exercises the
   full activation → read → status-item path; it is the definitive gate that the new items work
   end-to-end before merging.

7. **Keep `wit-parser` in lockstep with wasmtime.**
   - `crates/extension/Cargo.toml` pins `wit-parser` with an `=` version that must match the
     transitive version pulled in by `wasmtime`. If you bump wasmtime, find the new transitive
     `wit-parser` version and update the pin.

8. **Run `cargo xtask preflight` then `cargo xtask check`.**

---

**Checklist:** frozen v0 lines in `FROZEN_SURFACE` unchanged · new lines APPENDED (not inserted) ·
world version bumped · host bindings updated · `guarded_*` methods added · charter updated (if
host surface changed) · book page table updated · round-trip integration test green ·
`wit-parser` pin in lockstep with wasmtime · `preflight` green · `check` green.

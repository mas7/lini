# Lini Phase 6 — Extension Host, Status Bar, A11y & Polish Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Stand up the v1 extension machinery end-to-end — a headless contribution registry, a frozen `lini.wit` v0 host contract, a wasmtime sandbox with a real capability/limits model, and one example extension through the *real* pipeline — plus the status bar, AccessKit a11y, buffer-local find (⌘F), and a bounded fidelity polish. The last v1 phase.

**Architecture:** A new **GPU-free `extension` crate (L3)** holds the contribution registry + JSON manifest schema + the `lini.wit` host + wasmtime runtime + capability/limits model; `workbench` (L5) renders the contributed surfaces over narrow read-only **service traits** (`HostEditor`/`HostWorkspace`/`HostStatusBar`/`HostNotify`), keeping the editor seam mediated (the view tree is never exposed). Six workstreams: **H** host-core, **S** sandbox/WIT/wasmtime, **X** example extension + CI wasm fixture, **B** built-ins-as-contributions, **C** chrome, **G** DoD gate + reconciliation.

**Tech Stack:** Rust 1.96, wasmtime (component model) + wit-bindgen (pinned as one locked unit), serde/serde_json, GPUI + AccessKit, the `search`/`commands`/`config` crates. Gate after every task: `cargo xtask check`; CI additionally builds the `wasm32-wasip2` example fixture; `extension` joins `PURE_CRATES` (≥90% coverage on the headless core).

**Spec:** `docs/superpowers/specs/2026-06-23-lini-phase6-extension-host-design.md`

**Execution order & split point:** land the **host first — H → S → X** (independently mergeable, the bulk of the phase); **B** (built-ins-as-contributions) depends on H's registry; **C** (chrome: status bar / ⌘F / a11y) is workbench-only and independent; **G** closes it out. The host (H/S/X/B) and the chrome (C) can ship as two PRs. Verify the exact current wasmtime + wit-bindgen component-model API/versions when executing the S/X tasks (the drafts pin against what was current at authoring).

**Task IDs** are workstream-prefixed (H1, S2, …, G2). Every `[REVIEW]` task gets the two-stage adversarial review.

---

## Workstream H: Host core — crate, manifest, registry, activation

This workstream stands up the headless `lini-extension` crate (L3, GPU-free): created charter-first, it owns the `manifest.json` schema with friendly non-fatal validation, the precedence-tiered contribution registry, activation-event matching with lazy-instantiation hooks, the default-deny capability/limits model (logic only — the wasmtime glue is workstreams S/X), and the narrow read-only host service traits that `workbench` implements over the live `Document`/`Workspace`. Everything here is a PURE_CRATE: ≥90% line coverage, independent-oracle tests, no clock, no GPUI.

> **Convention for every task below:** after the final commit of a task, run `cargo xtask check` (fmt + clippy + test + preflight) and confirm green before starting the next. The crate denies `unwrap`/`expect` (workspace clippy lints) and `missing_docs` is `#![deny]`-ed in `lib.rs`; every `pub` item carries a doc comment and tests use `#![allow(clippy::unwrap_used, clippy::expect_used)]` at module scope (mirroring `crates/config`).

---

### Task H1: Scaffold `lini-extension` charter-first (L3, GPU-free) [REVIEW]

Create the crate via the charter-first playbook *before any source*. The preflight `LAYERS`/`CRATE_DEPS` tables already reserve `extension = 3` with `INTERNAL_DEPS extension -> core,config,commands`; this task makes the on-disk crate match that reservation. The wasmtime/wit-bindgen stack is **declared but unused** at this step (S/X verify and pin exact versions); only `serde`/`thiserror` are exercised by H2+.

**Files:**
- Create: `crates/extension/Cargo.toml`
- Create: `crates/extension/AGENTS.md` (the charter — filled completely before `lib.rs` gains logic)
- Create: `crates/extension/src/lib.rs` (module skeleton + crate docs)
- Modify: `AGENTS.md` (root) — the `new-crate` step inserts `extension` into the Crate index automatically; verify it landed
- Modify: `xtask/src/coverage.rs` — add `"extension"` to `PURE_CRATES`
- Modify: `Cargo.toml` (workspace) — pin the wasmtime/wit-bindgen unit in `[workspace.dependencies]` (versions supplied by S/X; placeholder pin replaced in their task — here we add only `serde`/`thiserror`/`serde_json` edges the host-core needs)
- Test: `crates/extension/tests/charter_layering.rs` (a smoke test asserting the crate builds and the preflight layering check is green for it)

- [ ] **Step 1: Scaffold via the playbook.** Run `cargo xtask new-crate extension`. This writes `crates/extension/{Cargo.toml, src/lib.rs, AGENTS.md}` from `docs/templates/crate-AGENTS.md` and inserts `extension` into the root `AGENTS.md` Crate index. Do **not** edit `src/lib.rs` logic yet.

- [ ] **Step 2: Write the failing layering/coverage guard test.** Add `crates/extension/tests/charter_layering.rs`:
  ```rust
  //! Smoke guard: the `extension` crate exists, builds, and its governance slot is wired.
  #![allow(clippy::unwrap_used, clippy::expect_used)]

  /// The crate links and its public root module is reachable from an external test target.
  #[test]
  fn crate_links_and_is_pure() {
      // A trivial use of the crate proves it compiles as an external dependency.
      // (Replaced by real API coverage in H2+.)
      let _ = lini_extension::CRATE_NAME;
      assert_eq!(lini_extension::CRATE_NAME, "lini-extension");
  }
  ```
  Run: `cargo test -p lini-extension crate_links_and_is_pure` — **Expected: FAIL** (`CRATE_NAME` does not exist).

- [ ] **Step 3: Fill the charter completely.** Write `crates/extension/AGENTS.md` with all eight required `## ` sections (preflight enforces them). Real content:
  - **Purpose:** The headless extension host core (L3, GPU-free). Owns the `manifest.json` schema + friendly non-fatal validation; the precedence-tiered contribution registry; activation-event matching + lazy-instantiation hooks; the default-deny capability/limits model; the frozen `lini:ext@0.1.0` WIT world; and the narrow read-only host **service traits** (`HostEditor`/`HostWorkspace`/`HostStatusBar`/`HostNotify`) that `workbench` implements over the live editor. It does **not** render anything, does **not** touch GPUI, and does **not** own the live `Document`/`Workspace` — it reaches them only through the service traits.
  - **Public API contract:** enumerate the re-exports added across H2–H7 (`Manifest`, `Contributions`, `ManifestError`, `ManifestWarning`, `Registry`, `PrecedenceTier`, `ActivationEvent`, `ActivationSet`, `Capability`, `GrantSet`, `CapabilityDenied`, `HostEditor`, `HostWorkspace`, `HostStatusBar`, `HostNotify`, `HostError`, `RegistryError`, `MAX_ACTIVATION_DEADLINE`, `MAX_GUEST_MEMORY_BYTES`, `CRATE_NAME`).
  - **Allowed dependencies:** `lini-core`, `lini-config`, `lini-commands` (lower-layer); `serde` (derive), `serde_json` (manifest parsing), `thiserror` (errors); `wasmtime` + `wit-bindgen` (the host runtime — pinned as one locked unit, wired by workstreams S/X); dev: `proptest`. Explicitly: **never `gpui`, never `lini-editor`/`lini-workbench`/`lini-fs`/`lini-text`/`lini-syntax`/`lini-search`** (no upward or sideways edge).
  - **Invariants:** never panics on a malformed manifest (degrades to defaults + a `ManifestWarning`, mirroring `config::ConfigWarning`); capabilities are **default-deny** (an empty `GrantSet` permits nothing); the WIT world is **frozen** (a compat test pins it); all logic is headless and clock-free (the epoch deadline is a value, advanced manually in tests).
  - **Patterns:** per-key serde degrade (one bad field warns, the rest parse) exactly like `Config::from_merged`; thiserror enums per concern.
  - **Anti-patterns:** never call GPUI; never `unwrap`/`expect` on guest/manifest input; never expose the view tree; never block (host calls are async, defined as `async` trait methods).
  - **How to extend:** `docs/workflows/add-a-crate.md` (this crate); `docs/workflows/evolve-the-wit-contract.md` (additive WIT evolution — added by workstream W).
  - **Tests:** headless ≥90% coverage on manifest parse/validate, registry dedup/precedence, capability grant logic, activation matching, all with independent oracles; the wasmtime integration test (`tests/host_integration.rs`, workstream X) covers the thin runtime glue.

- [ ] **Step 4: Set `Cargo.toml` to match the charter.** Write `crates/extension/Cargo.toml`:
  ```toml
  [package]
  name = "lini-extension"
  version = "0.0.0"
  edition.workspace = true
  license.workspace = true

  [lints]
  workspace = true

  [dependencies]
  lini-core = { path = "../core" }
  lini-config = { path = "../config" }
  lini-commands = { path = "../commands" }
  serde = { workspace = true }
  serde_json = { workspace = true }
  thiserror = { workspace = true }
  # The wasmtime component-model + wit-bindgen runtime, pinned as ONE locked unit by
  # workstreams S/X (exact versions verified against the current component-model API).
  wasmtime = { workspace = true }
  wit-bindgen = { workspace = true }

  [dev-dependencies]
  proptest = { workspace = true }
  ```
  Add to the workspace `[workspace.dependencies]` in the root `Cargo.toml` (the `serde_json` edge the host core needs now; the `wasmtime`/`wit-bindgen` pins land in workstream S's first task, which verifies the exact current versions):
  ```toml
  # Phase 6 (lini-extension manifest parsing). serde_json backs the JSON `manifest.json` schema.
  serde_json = "1.0"
  ```

- [ ] **Step 5: Replace the scaffolded `lib.rs` with the module skeleton + the guard const.** Write `crates/extension/src/lib.rs`:
  ```rust
  //! `lini-extension` — the headless extension host core (L3, GPU-free).
  //!
  //! Owns the `manifest.json` schema + friendly non-fatal validation, the precedence-tiered
  //! contribution registry, activation-event matching, the default-deny capability/limits model,
  //! the frozen `lini:ext@0.1.0` WIT world, and the narrow read-only host **service traits** that
  //! `workbench` implements over the live editor. See `AGENTS.md` for this crate's charter.
  //!
  //! **No GPUI, no rendering, no upward edge.** The crate reaches the editor only through the
  //! [`host`] service traits.

  // Enforce rustdoc coverage on every public item (charter invariant).
  #![deny(missing_docs)]

  /// The crate's package name, used by the governance smoke test and diagnostics.
  pub const CRATE_NAME: &str = "lini-extension";

  pub mod error;
  pub use error::{CapabilityDenied, HostError, ManifestError, ManifestWarning, RegistryError};
  ```
  (Each `pub mod` line below is uncommented as its task lands: `manifest`, `registry`, `activation`, `capability`, `limits`, `host`.) For this task, create a minimal `crates/extension/src/error.rs` carrying empty-but-documented `thiserror` enums (`ManifestError`, `ManifestWarning`, `RegistryError`, `HostError`, `CapabilityDenied`) so `lib.rs` compiles — H2/H4/H6 add their variants:
  ```rust
  //! `lini-extension` error and non-fatal-warning surfaces (thiserror).

  /// A fatal error parsing a `manifest.json` (malformed JSON that is not recoverable as a layer).
  #[derive(Debug, thiserror::Error)]
  pub enum ManifestError {
      /// The manifest bytes were not valid JSON at all.
      #[error("manifest is not valid JSON: {0}")]
      Json(String),
  }

  /// A non-fatal manifest-validation finding (the parse still yields a usable manifest).
  /// Mirrors [`lini_config::ConfigWarning`]: a malformed field degrades + warns, never panics.
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  pub enum ManifestWarning {
      /// An unknown top-level key was ignored.
      #[error("unknown manifest key {key:?} was ignored")]
      UnknownKey {
          /// The dotted path of the unrecognized key.
          key: String,
      },
  }

  /// A registry ingest/query error.
  #[derive(Debug, thiserror::Error)]
  pub enum RegistryError {
      /// Two contributions of the same id collided at the same precedence tier.
      #[error("duplicate contribution {id:?} at tier {tier} (extensions {a:?} and {b:?})")]
      DuplicateAtTier {
          /// The colliding contribution id.
          id: String,
          /// The tier name at which they collided.
          tier: &'static str,
          /// One contributing extension id.
          a: String,
          /// The other contributing extension id.
          b: String,
      },
  }

  /// A host-call failure surfaced to the guest (mediated editor/workspace seam).
  #[derive(Debug, thiserror::Error)]
  pub enum HostError {
      /// The requested buffer range was out of bounds for the active document.
      #[error("range {start}..{end} is out of bounds (len {len})")]
      RangeOutOfBounds {
          /// Range start byte offset.
          start: u32,
          /// Range end byte offset.
          end: u32,
          /// The active buffer length.
          len: u32,
      },
  }

  /// A capability check denied a host call (default-deny). Returned for `result`-typed WIT imports;
  /// infallible imports trap the guest instead (see `host.rs`).
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  #[error("capability {requested} was not granted to extension {extension:?}")]
  pub struct CapabilityDenied {
      /// The extension whose call was denied.
      pub extension: String,
      /// A human-readable description of the missing capability.
      pub requested: String,
  }
  ```
  Add `"extension"` to `PURE_CRATES` in `xtask/src/coverage.rs`:
  ```rust
  const PURE_CRATES: &[&str] = &[
      "core", "text", "fs", "config", "syntax", "search", "commands", "extension",
  ];
  ```

- [ ] **Step 6: Run the guard test.** Run `cargo test -p lini-extension crate_links_and_is_pure` — **Expected: PASS**. Then run `cargo xtask preflight` — **Expected: PASS** (charter complete, deps named, layering green, crate in index).

- [ ] **Step 7: Commit.** `git commit` with:
  ```
  feat(extension): scaffold lini-extension crate charter-first (L3, GPU-free)
  ```
  Gate: `cargo xtask check`.

---

### Task H2: `manifest.rs` — the `manifest.json` serde schema + friendly non-fatal validation [REVIEW]

The JSON schema: `contributes { commands, keybindings, themes, languages, settings, statusBarItems }`, `activationEvents`, `capabilities`. Parse + validate with per-field degrade (mirroring `Config::from_merged`): malformed fields warn and drop, the rest still parse; never panics.

**Files:**
- Create: `crates/extension/src/manifest.rs`
- Modify: `crates/extension/src/lib.rs` (add `pub mod manifest;` + re-exports)
- Modify: `crates/extension/src/error.rs` (extend `ManifestWarning`)
- Test: in-module `#[cfg(test)]` in `manifest.rs`

- [ ] **Step 1: Write the failing tests.** Append to `manifest.rs`:
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;

      const WORD_COUNT: &str = r#"{
        "id": "word-count",
        "version": "0.1.0",
        "activationEvents": ["onLanguage:markdown"],
        "capabilities": ["editor:read"],
        "contributes": {
          "statusBarItems": [{ "id": "word-count.count", "alignment": "right" }],
          "commands": [{ "id": "word-count.refresh", "title": "Word Count: Refresh" }]
        }
      }"#;

      #[test]
      fn parses_word_count_manifest() {
          let (m, warns) = Manifest::parse(WORD_COUNT).unwrap();
          assert_eq!(m.id, "word-count");
          assert_eq!(m.version, "0.1.0");
          assert_eq!(m.activation_events, vec![ActivationEvent::OnLanguage("markdown".into())]);
          assert_eq!(m.capabilities, vec![Capability::EditorRead]);
          assert_eq!(m.contributes.status_bar_items.len(), 1);
          assert_eq!(m.contributes.commands.len(), 1);
          assert!(warns.is_empty(), "clean manifest warns nothing: {warns:?}");
      }

      #[test]
      fn malformed_json_is_fatal_not_a_panic() {
          let err = Manifest::parse("{ not json").unwrap_err();
          assert!(matches!(err, ManifestError::Json(_)));
      }

      #[test]
      fn unknown_top_level_key_warns_but_rest_parses() {
          let src = r#"{ "id": "x", "version": "1.0.0", "bogusTopKey": 7,
                         "contributes": { "commands": [{ "id": "x.a", "title": "A" }] } }"#;
          let (m, warns) = Manifest::parse(src).unwrap();
          assert_eq!(m.contributes.commands.len(), 1, "known keys still parse");
          assert!(warns.iter().any(|w| matches!(w, ManifestWarning::UnknownKey { key } if key == "bogusTopKey")));
      }

      #[test]
      fn malformed_contribution_entry_degrades_and_warns() {
          // A status-bar item missing its `id` is dropped + warned; the valid one survives.
          let src = r#"{ "id": "x", "version": "1.0.0",
            "contributes": { "statusBarItems": [
              { "alignment": "left" },
              { "id": "x.ok", "alignment": "right" } ] } }"#;
          let (m, warns) = Manifest::parse(src).unwrap();
          assert_eq!(m.contributes.status_bar_items.len(), 1, "valid item kept");
          assert_eq!(m.contributes.status_bar_items[0].id, "x.ok");
          assert!(warns.iter().any(|w| matches!(w, ManifestWarning::MalformedContribution { kind, .. } if *kind == "statusBarItems")));
      }

      #[test]
      fn unknown_activation_event_and_capability_warn_and_drop() {
          let src = r#"{ "id": "x", "version": "1.0.0",
            "activationEvents": ["onLanguage:rust", "onMystery:foo"],
            "capabilities": ["editor:read", "telepathy"] }"#;
          let (m, warns) = Manifest::parse(src).unwrap();
          assert_eq!(m.activation_events, vec![ActivationEvent::OnLanguage("rust".into())]);
          assert_eq!(m.capabilities, vec![Capability::EditorRead]);
          assert_eq!(warns.iter().filter(|w| matches!(w,
              ManifestWarning::UnknownActivationEvent { .. } | ManifestWarning::UnknownCapability { .. })).count(), 2);
      }
  }
  ```
  (`ActivationEvent` and `Capability` are imported here from their own modules; if H4/H5 have not landed yet, add minimal stubs in those modules first — but the strict task order is H2→H4→H5, so introduce the `ActivationEvent::OnLanguage` and `Capability::EditorRead` variants needed by this test inline as part of H2's `use` surface and flesh them out in H4/H5. To keep H2 self-contained, define `ActivationEvent` and `Capability` minimally in this task and **expand** them in H4/H5.)

  Run: `cargo test -p lini-extension manifest::tests` — **Expected: FAIL** (no `Manifest`).

- [ ] **Step 2: Implement `manifest.rs`.** Real code:
  ```rust
  //! The `manifest.json` schema (serde) with friendly, non-fatal validation.
  //!
  //! Parsing degrades per-field (mirroring [`lini_config::Config`]): a malformed entry is dropped
  //! and a [`ManifestWarning`] is emitted; the rest of the manifest still parses. Only JSON that is
  //! not parseable at all is a fatal [`ManifestError`].

  use serde::Deserialize;

  use crate::activation::ActivationEvent;
  use crate::capability::Capability;
  use crate::error::{ManifestError, ManifestWarning};

  /// A parsed, validated extension manifest.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Manifest {
      /// The extension id (directory-stable, e.g. `"word-count"`).
      pub id: String,
      /// The semver version string (validated lexically, not parsed into a semver type in v1).
      pub version: String,
      /// The activation events that lazily instantiate this extension's code.
      pub activation_events: Vec<ActivationEvent>,
      /// The capabilities the extension requests (default-deny: ungranted = denied).
      pub capabilities: Vec<Capability>,
      /// What the extension contributes to the registry.
      pub contributes: Contributions,
  }

  /// The typed `contributes` block.
  #[derive(Debug, Clone, Default, PartialEq, Eq)]
  pub struct Contributions {
      /// Command descriptors (id + title + optional `when`).
      pub commands: Vec<CommandContribution>,
      /// Keybinding descriptors (key + command + optional `when`).
      pub keybindings: Vec<KeybindingContribution>,
      /// Theme descriptors (name + path, loaded as data).
      pub themes: Vec<ThemeContribution>,
      /// Language/grammar descriptors (id + extensions).
      pub languages: Vec<LanguageContribution>,
      /// Settings-schema descriptors (key + default JSON value).
      pub settings: Vec<SettingsContribution>,
      /// Status-bar item descriptors (id + alignment).
      pub status_bar_items: Vec<StatusBarItemContribution>,
  }

  /// A contributed command.
  #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
  pub struct CommandContribution {
      /// The command id.
      pub id: String,
      /// The human-readable title.
      pub title: String,
      /// An optional `when`-clause source string (parsed downstream by `lini-commands`).
      #[serde(default)]
      pub when: Option<String>,
  }

  /// A contributed keybinding.
  #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
  pub struct KeybindingContribution {
      /// The keystroke source (e.g. `"cmd-f"`).
      pub key: String,
      /// The command id it dispatches.
      pub command: String,
      /// An optional `when`-clause source string.
      #[serde(default)]
      pub when: Option<String>,
  }

  /// A contributed theme (loaded as data; no code).
  #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
  pub struct ThemeContribution {
      /// The theme name (registry key).
      pub name: String,
      /// The theme file path, relative to the extension root.
      pub path: String,
  }

  /// A contributed language/grammar.
  #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
  pub struct LanguageContribution {
      /// The language id (e.g. `"markdown"`).
      pub id: String,
      /// The file extensions this language claims (without the dot).
      #[serde(default)]
      pub extensions: Vec<String>,
  }

  /// A contributed settings-schema entry.
  #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
  pub struct SettingsContribution {
      /// The dotted settings key.
      pub key: String,
      /// The default value (opaque JSON, validated by the consumer).
      #[serde(default)]
      pub default: serde_json::Value,
  }

  /// A contributed status-bar item.
  #[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
  pub struct StatusBarItemContribution {
      /// The status-bar item id (host addresses it via `set-status-item`).
      pub id: String,
      /// Left/right alignment; defaults to right.
      #[serde(default)]
      pub alignment: Alignment,
  }

  /// Status-bar item alignment.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
  #[serde(rename_all = "lowercase")]
  pub enum Alignment {
      /// Anchored to the left cluster.
      Left,
      /// Anchored to the right cluster (default).
      #[default]
      Right,
  }

  /// The recognized top-level manifest keys; anything else warns + is ignored.
  const KNOWN_TOP_KEYS: &[&str] =
      &["id", "version", "activationEvents", "capabilities", "contributes"];

  /// The recognized `contributes.*` keys.
  const KNOWN_CONTRIB_KEYS: &[&str] =
      &["commands", "keybindings", "themes", "languages", "settings", "statusBarItems"];

  impl Manifest {
      /// Parse + validate a `manifest.json`. Returns the manifest plus any non-fatal warnings.
      /// Only JSON that does not parse at all is a fatal [`ManifestError`].
      pub fn parse(src: &str) -> Result<(Manifest, Vec<ManifestWarning>), ManifestError> {
          let root: serde_json::Value =
              serde_json::from_str(src).map_err(|e| ManifestError::Json(e.to_string()))?;
          let obj = root.as_object().ok_or_else(|| {
              ManifestError::Json("top-level manifest value is not an object".into())
          })?;

          let mut warns = Vec::new();
          for key in obj.keys() {
              if !KNOWN_TOP_KEYS.contains(&key.as_str()) {
                  warns.push(ManifestWarning::UnknownKey { key: key.clone() });
              }
          }

          let id = string_field(obj, "id").unwrap_or_default();
          let version = string_field(obj, "version").unwrap_or_default();

          let activation_events = parse_activation_events(obj, &mut warns);
          let capabilities = parse_capabilities(obj, &mut warns);
          let contributes = parse_contributes(obj, &mut warns);

          Ok((Manifest { id, version, activation_events, capabilities, contributes }, warns))
      }
  }

  fn string_field(obj: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
      obj.get(key).and_then(|v| v.as_str()).map(str::to_string)
  }

  fn parse_activation_events(
      obj: &serde_json::Map<String, serde_json::Value>,
      warns: &mut Vec<ManifestWarning>,
  ) -> Vec<ActivationEvent> {
      let Some(arr) = obj.get("activationEvents").and_then(|v| v.as_array()) else {
          return Vec::new();
      };
      let mut out = Vec::new();
      for v in arr {
          let Some(s) = v.as_str() else {
              warns.push(ManifestWarning::MalformedContribution {
                  kind: "activationEvents",
                  message: "entry is not a string".into(),
              });
              continue;
          };
          match ActivationEvent::parse(s) {
              Some(ev) => out.push(ev),
              None => warns.push(ManifestWarning::UnknownActivationEvent { event: s.to_string() }),
          }
      }
      out
  }

  fn parse_capabilities(
      obj: &serde_json::Map<String, serde_json::Value>,
      warns: &mut Vec<ManifestWarning>,
  ) -> Vec<Capability> {
      let Some(arr) = obj.get("capabilities").and_then(|v| v.as_array()) else {
          return Vec::new();
      };
      let mut out = Vec::new();
      for v in arr {
          let Some(s) = v.as_str() else {
              warns.push(ManifestWarning::MalformedContribution {
                  kind: "capabilities",
                  message: "entry is not a string".into(),
              });
              continue;
          };
          match Capability::parse(s) {
              Some(cap) => out.push(cap),
              None => warns.push(ManifestWarning::UnknownCapability { capability: s.to_string() }),
          }
      }
      out
  }

  fn parse_contributes(
      obj: &serde_json::Map<String, serde_json::Value>,
      warns: &mut Vec<ManifestWarning>,
  ) -> Contributions {
      let Some(c) = obj.get("contributes").and_then(|v| v.as_object()) else {
          return Contributions::default();
      };
      for key in c.keys() {
          if !KNOWN_CONTRIB_KEYS.contains(&key.as_str()) {
              warns.push(ManifestWarning::UnknownKey { key: format!("contributes.{key}") });
          }
      }
      Contributions {
          commands: parse_list(c, "commands", warns),
          keybindings: parse_list(c, "keybindings", warns),
          themes: parse_list(c, "themes", warns),
          languages: parse_list(c, "languages", warns),
          settings: parse_list(c, "settings", warns),
          status_bar_items: parse_list(c, "statusBarItems", warns),
      }
  }

  /// Deserialize each entry of `contributes.<kind>` independently so one bad entry degrades only
  /// itself (per-field degrade, like `Config::from_merged`).
  fn parse_list<T: for<'de> Deserialize<'de>>(
      c: &serde_json::Map<String, serde_json::Value>,
      kind: &'static str,
      warns: &mut Vec<ManifestWarning>,
  ) -> Vec<T> {
      let Some(arr) = c.get(kind).and_then(|v| v.as_array()) else {
          return Vec::new();
      };
      let mut out = Vec::new();
      for entry in arr {
          match serde_json::from_value::<T>(entry.clone()) {
              Ok(v) => out.push(v),
              Err(e) => warns.push(ManifestWarning::MalformedContribution {
                  kind,
                  message: e.to_string(),
              }),
          }
      }
      out
  }
  ```
  Extend `ManifestWarning` in `error.rs` with `MalformedContribution { kind: &'static str, message: String }`, `UnknownActivationEvent { event: String }`, `UnknownCapability { capability: String }` (each `#[error(...)]`-documented). Add to `lib.rs`: `pub mod manifest; pub use manifest::{Manifest, Contributions, CommandContribution, KeybindingContribution, ThemeContribution, LanguageContribution, SettingsContribution, StatusBarItemContribution, Alignment};` and uncomment `pub mod activation;`/`pub mod capability;` (H4/H5 fill them; introduce their minimal `parse` + the two test-required variants now).

- [ ] **Step 3: Run the tests.** `cargo test -p lini-extension manifest::tests` — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  feat(extension): manifest.json schema + friendly non-fatal validation
  ```
  Gate: `cargo xtask check`.

---

### Task H3: `manifest.rs` proptest — degrade-never-panic invariant

A proptest establishes the crate-wide invariant: **`Manifest::parse` never panics on arbitrary input** and a clean manifest round-trips its declared contributions count. Independent oracle: a hand-counted expectation built from generated parts.

**Files:**
- Modify: `crates/extension/src/manifest.rs` (add a `#[cfg(test)]` proptest module)

- [ ] **Step 1: Write the failing proptest.**
  ```rust
  #[cfg(test)]
  mod prop {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use proptest::prelude::*;

      proptest! {
          // Arbitrary bytes never panic the parser: either a fatal ManifestError or (Manifest, warns).
          #[test]
          fn parse_never_panics(s in ".{0,400}") {
              let _ = Manifest::parse(&s);
          }

          // A synthesized manifest with N valid commands yields exactly N parsed commands, no warnings
          // for the commands block (independent oracle: we generated exactly N well-formed entries).
          #[test]
          fn valid_commands_round_trip(n in 0usize..12) {
              let cmds: Vec<String> = (0..n)
                  .map(|i| format!(r#"{{"id":"c.{i}","title":"T{i}"}}"#))
                  .collect();
              let src = format!(
                  r#"{{"id":"x","version":"1.0.0","contributes":{{"commands":[{}]}}}}"#,
                  cmds.join(",")
              );
              let (m, warns) = Manifest::parse(&src).unwrap();
              prop_assert_eq!(m.contributes.commands.len(), n);
              prop_assert!(!warns.iter().any(|w|
                  matches!(w, ManifestWarning::MalformedContribution { kind, .. } if *kind == "commands")));
          }
      }
  }
  ```
  Run: `cargo test -p lini-extension manifest::prop` — **Expected: PASS** (H2 already satisfies this; if a generated edge case fails, fix the degrade logic — the test is the spec).

  > This task is grouped/trivial: if H2's proptest already passes on first run, record the run output and proceed straight to commit (no separate red phase needed for a property that the prior implementation already satisfies — the value is pinning the invariant).

- [ ] **Step 2: Commit.**
  ```
  test(extension): proptest — manifest parse never panics; clean round-trip
  ```
  Gate: `cargo xtask check`.

---

### Task H4: `activation.rs` — `ActivationEvent` matching + lazy-instantiation hooks [REVIEW]

`ActivationEvent` parsing/matching for `onCommand`/`onLanguage`/`onView`/`workspaceContains`, an `ActivationSet` that resolves which extensions a runtime *trigger* activates, and a `LazyActivation` hook type the host calls to instantiate-on-first-match. Data-only contributions (themes/keymaps/grammars) need no activation — `ActivationSet` simply never lists them.

**Files:**
- Create/expand: `crates/extension/src/activation.rs`
- Modify: `crates/extension/src/lib.rs` (re-exports)
- Test: in-module `#[cfg(test)]`

- [ ] **Step 1: Write the failing tests.**
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;

      #[test]
      fn parses_each_event_kind() {
          assert_eq!(ActivationEvent::parse("onCommand:x.go"), Some(ActivationEvent::OnCommand("x.go".into())));
          assert_eq!(ActivationEvent::parse("onLanguage:markdown"), Some(ActivationEvent::OnLanguage("markdown".into())));
          assert_eq!(ActivationEvent::parse("onView:explorer"), Some(ActivationEvent::OnView("explorer".into())));
          assert_eq!(ActivationEvent::parse("workspaceContains:Cargo.toml"), Some(ActivationEvent::WorkspaceContains("Cargo.toml".into())));
          assert_eq!(ActivationEvent::parse("onStartup"), Some(ActivationEvent::OnStartup));
          assert_eq!(ActivationEvent::parse("onMystery:z"), None);
      }

      #[test]
      fn trigger_matches_only_the_same_kind_and_value() {
          let ev = ActivationEvent::OnLanguage("markdown".into());
          assert!(ev.matches(&ActivationTrigger::Language("markdown".into())));
          assert!(!ev.matches(&ActivationTrigger::Language("rust".into())));
          assert!(!ev.matches(&ActivationTrigger::Command("x".into())));
      }

      #[test]
      fn activation_set_resolves_extensions_for_a_trigger() {
          let mut set = ActivationSet::new();
          set.register("word-count", &[ActivationEvent::OnLanguage("markdown".into())]);
          set.register("rust-tools", &[ActivationEvent::OnLanguage("rust".into())]);
          // Independent oracle: only word-count declares onLanguage:markdown.
          assert_eq!(set.pending_for(&ActivationTrigger::Language("markdown".into())), vec!["word-count".to_string()]);
          assert_eq!(set.pending_for(&ActivationTrigger::Language("rust".into())), vec!["rust-tools".to_string()]);
          assert!(set.pending_for(&ActivationTrigger::Language("go".into())).is_empty());
      }

      #[test]
      fn activation_is_lazy_and_fires_once() {
          let mut set = ActivationSet::new();
          set.register("word-count", &[ActivationEvent::OnLanguage("markdown".into())]);
          // First markdown trigger activates word-count; it is then no longer pending.
          assert_eq!(set.activate(&ActivationTrigger::Language("markdown".into())), vec!["word-count".to_string()]);
          assert!(set.is_active("word-count"));
          // A second identical trigger activates nothing new (already active).
          assert!(set.activate(&ActivationTrigger::Language("markdown".into())).is_empty());
      }
  }
  ```
  Run: `cargo test -p lini-extension activation::tests` — **Expected: FAIL**.

- [ ] **Step 2: Implement `activation.rs`.**
  ```rust
  //! Activation-event matching + lazy instantiation.
  //!
  //! An extension's *code* is instantiated on the first runtime trigger that matches one of its
  //! declared [`ActivationEvent`]s. Data-only contributions (themes/keymaps/grammars) never appear
  //! here. Activation is **lazy** (nothing runs until a match) and **once** (a second matching
  //! trigger activates nothing new).

  use std::collections::BTreeSet;

  /// A declared activation event (`activationEvents[]` in the manifest).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ActivationEvent {
      /// Activate when a specific command is invoked.
      OnCommand(String),
      /// Activate when a document of this language becomes active.
      OnLanguage(String),
      /// Activate when a named view is shown.
      OnView(String),
      /// Activate when the workspace contains a file/glob.
      WorkspaceContains(String),
      /// Activate unconditionally at startup (use sparingly).
      OnStartup,
  }

  /// A runtime occurrence that may activate extensions.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum ActivationTrigger {
      /// A command was invoked.
      Command(String),
      /// A document of this language became active.
      Language(String),
      /// A view was shown.
      View(String),
      /// A workspace path/glob was found present.
      WorkspacePath(String),
      /// The host started.
      Startup,
  }

  impl ActivationEvent {
      /// Parse the manifest string form, or `None` for an unknown event kind.
      pub fn parse(s: &str) -> Option<ActivationEvent> {
          if s == "onStartup" {
              return Some(ActivationEvent::OnStartup);
          }
          let (kind, value) = s.split_once(':')?;
          let value = value.to_string();
          match kind {
              "onCommand" => Some(ActivationEvent::OnCommand(value)),
              "onLanguage" => Some(ActivationEvent::OnLanguage(value)),
              "onView" => Some(ActivationEvent::OnView(value)),
              "workspaceContains" => Some(ActivationEvent::WorkspaceContains(value)),
              _ => None,
          }
      }

      /// Whether this declared event is satisfied by a runtime trigger.
      pub fn matches(&self, trigger: &ActivationTrigger) -> bool {
          matches!((self, trigger),
              (ActivationEvent::OnCommand(a), ActivationTrigger::Command(b))
              | (ActivationEvent::OnLanguage(a), ActivationTrigger::Language(b))
              | (ActivationEvent::OnView(a), ActivationTrigger::View(b))
              | (ActivationEvent::WorkspaceContains(a), ActivationTrigger::WorkspacePath(b))
                  if a == b)
              || matches!((self, trigger), (ActivationEvent::OnStartup, ActivationTrigger::Startup))
      }
  }

  /// Resolves which extensions a runtime trigger activates, tracking lazy once-only activation.
  #[derive(Debug, Default)]
  pub struct ActivationSet {
      /// `(extension id, declared events)` for every code-bearing extension.
      registered: Vec<(String, Vec<ActivationEvent>)>,
      /// Extensions already instantiated.
      active: BTreeSet<String>,
  }

  impl ActivationSet {
      /// An empty set.
      pub fn new() -> Self {
          Self::default()
      }

      /// Register an extension's declared activation events (call once at ingest).
      pub fn register(&mut self, ext_id: &str, events: &[ActivationEvent]) {
          self.registered.push((ext_id.to_string(), events.to_vec()));
      }

      /// The extensions whose declared events match `trigger` and are **not yet active**.
      pub fn pending_for(&self, trigger: &ActivationTrigger) -> Vec<String> {
          self.registered
              .iter()
              .filter(|(id, events)| {
                  !self.active.contains(id) && events.iter().any(|e| e.matches(trigger))
              })
              .map(|(id, _)| id.clone())
              .collect()
      }

      /// Mark all pending matches for `trigger` active and return the newly-activated ids (the host
      /// instantiates each exactly once). Idempotent: a repeated trigger activates nothing new.
      pub fn activate(&mut self, trigger: &ActivationTrigger) -> Vec<String> {
          let newly = self.pending_for(trigger);
          for id in &newly {
              self.active.insert(id.clone());
          }
          newly
      }

      /// Whether an extension has been activated.
      pub fn is_active(&self, ext_id: &str) -> bool {
          self.active.contains(ext_id)
      }
  }
  ```
  Re-export in `lib.rs`: `pub use activation::{ActivationEvent, ActivationTrigger, ActivationSet};`.

- [ ] **Step 3: Run the tests.** `cargo test -p lini-extension activation::tests` — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  feat(extension): activation-event matching + lazy once-only activation set
  ```
  Gate: `cargo xtask check`.

---

### Task H5: `capability.rs` + `limits.rs` — default-deny `Capability`/`GrantSet` and the named limit consts [REVIEW]

The `Capability` enum, a default-deny `GrantSet` derived from the manifest, the parse from the manifest string form, and a denial check returning `CapabilityDenied`. `limits.rs` carries the two named safety consts (`MAX_ACTIVATION_DEADLINE`, `MAX_GUEST_MEMORY_BYTES`) and a pure `StoreLimitsSpec` the wasmtime glue (workstream S) maps to a `StoreLimits`.

**Files:**
- Create/expand: `crates/extension/src/capability.rs`
- Create: `crates/extension/src/limits.rs`
- Modify: `crates/extension/src/lib.rs` (re-exports)
- Test: in-module `#[cfg(test)]` in both files

- [ ] **Step 1: Write the failing capability tests.**
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;

      #[test]
      fn parses_capability_string_forms() {
          assert_eq!(Capability::parse("commands"), Some(Capability::CommandsExec));
          assert_eq!(Capability::parse("editor:read"), Some(Capability::EditorRead));
          assert_eq!(Capability::parse("editor:write"), Some(Capability::EditorWrite));
          assert_eq!(Capability::parse("fs:read:**/*.md"), Some(Capability::FsRead("**/*.md".into())));
          assert_eq!(Capability::parse("fs:write"), Some(Capability::FsWrite));
          assert_eq!(Capability::parse("net:https://example.com"), Some(Capability::Net(vec!["https://example.com".into()])));
          assert_eq!(Capability::parse("process"), Some(Capability::ProcessExec));
          assert_eq!(Capability::parse("telepathy"), None);
      }

      #[test]
      fn grant_set_is_default_deny() {
          let empty = GrantSet::default();
          assert!(empty.check(&Capability::EditorRead).is_err(), "default-deny: nothing granted");
      }

      #[test]
      fn grant_set_from_manifest_permits_only_declared() {
          let grants = GrantSet::from_manifest("word-count", &[Capability::EditorRead]);
          assert!(grants.check(&Capability::EditorRead).is_ok());
          let denied = grants.check(&Capability::FsWrite).unwrap_err();
          assert_eq!(denied.extension, "word-count");
          assert!(denied.requested.contains("fs:write"));
      }

      #[test]
      fn fs_read_glob_must_cover_the_requested_path() {
          let grants = GrantSet::from_manifest("x", &[Capability::FsRead("**/*.md".into())]);
          assert!(grants.check_fs_read("notes/a.md").is_ok());
          assert!(grants.check_fs_read("src/a.rs").is_err());
      }

      #[test]
      fn wildcard_grant_is_flagged() {
          let grants = GrantSet::from_manifest("x", &[Capability::FsRead("**".into())]);
          assert!(grants.has_wildcard(), "a `**` fs grant is flagged for install-time review");
      }
  }
  ```
  Run: `cargo test -p lini-extension capability::tests` — **Expected: FAIL**.

- [ ] **Step 2: Implement `capability.rs`.**
  ```rust
  //! The default-deny capability model. A [`GrantSet`] is derived from the manifest; an ungranted
  //! host call is denied with [`CapabilityDenied`]. `net` + process grants are *typed and surfaced*
  //! but not fully enforced in v1 (no example needs them — documented, not silent).

  use crate::error::CapabilityDenied;

  /// A capability an extension may request and the host may grant.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Capability {
      /// Execute a registered command (`exec-command`).
      CommandsExec,
      /// Read buffer text/selection (`read-text`, `read-selection`).
      EditorRead,
      /// Apply edits / decorations (`apply-edit`, `add-decoration`).
      EditorWrite,
      /// Read files matching a glob (`read-file`).
      FsRead(String),
      /// Write files (typed + surfaced; not wired in v1 — the example is *denied* this).
      FsWrite,
      /// Network egress to an origin allowlist (typed + surfaced; not wired in v1).
      Net(Vec<String>),
      /// Spawn a subprocess (typed + surfaced; not wired in v1).
      ProcessExec,
  }

  impl Capability {
      /// Parse the manifest string form, or `None` for an unknown capability.
      pub fn parse(s: &str) -> Option<Capability> {
          match s {
              "commands" => Some(Capability::CommandsExec),
              "editor:read" => Some(Capability::EditorRead),
              "editor:write" => Some(Capability::EditorWrite),
              "fs:write" => Some(Capability::FsWrite),
              "process" => Some(Capability::ProcessExec),
              other => {
                  if let Some(glob) = other.strip_prefix("fs:read:") {
                      Some(Capability::FsRead(glob.to_string()))
                  } else if let Some(origin) = other.strip_prefix("net:") {
                      Some(Capability::Net(vec![origin.to_string()]))
                  } else {
                      None
                  }
              }
          }
      }

      /// The human-readable label used in [`CapabilityDenied`] messages.
      pub fn label(&self) -> String {
          match self {
              Capability::CommandsExec => "commands".into(),
              Capability::EditorRead => "editor:read".into(),
              Capability::EditorWrite => "editor:write".into(),
              Capability::FsRead(g) => format!("fs:read:{g}"),
              Capability::FsWrite => "fs:write".into(),
              Capability::Net(o) => format!("net:{}", o.join(",")),
              Capability::ProcessExec => "process".into(),
          }
      }
  }

  /// The default-deny set of granted capabilities for one extension instance.
  #[derive(Debug, Clone, Default)]
  pub struct GrantSet {
      ext_id: String,
      granted: Vec<Capability>,
  }

  impl GrantSet {
      /// Derive a grant set from a manifest's requested capabilities.
      pub fn from_manifest(ext_id: &str, requested: &[Capability]) -> Self {
          Self { ext_id: ext_id.to_string(), granted: requested.to_vec() }
      }

      /// Check a (non-`fs:read`) capability. `Ok` if granted, else a [`CapabilityDenied`].
      pub fn check(&self, cap: &Capability) -> Result<(), CapabilityDenied> {
          let granted = self.granted.iter().any(|g| g == cap)
              // editor:write subsumes the add-decoration use; fs:read is path-checked separately.
              || matches!(cap, Capability::EditorRead) && self.granted.contains(&Capability::EditorWrite);
          if granted {
              Ok(())
          } else {
              Err(self.deny(&cap.label()))
          }
      }

      /// Check that *some* granted `fs:read` glob covers `path`.
      pub fn check_fs_read(&self, path: &str) -> Result<(), CapabilityDenied> {
          let ok = self.granted.iter().any(|g| matches!(g, Capability::FsRead(glob) if glob_matches(glob, path)));
          if ok {
              Ok(())
          } else {
              Err(self.deny(&format!("fs:read:{path}")))
          }
      }

      /// Whether any granted glob is a broad wildcard (`**` / `*`), flagged for install-time review.
      pub fn has_wildcard(&self) -> bool {
          self.granted.iter().any(|g| matches!(g, Capability::FsRead(glob) if glob == "**" || glob == "*"))
      }

      fn deny(&self, requested: &str) -> CapabilityDenied {
          CapabilityDenied { extension: self.ext_id.clone(), requested: requested.to_string() }
      }
  }

  /// A minimal glob matcher for `fs:read` grants: supports a trailing `**` and a `*.ext` suffix —
  /// enough for v1's path checks. (A full glob engine is deferred; this is intentionally narrow.)
  fn glob_matches(glob: &str, path: &str) -> bool {
      if glob == "**" || glob == "*" {
          return true;
      }
      if let Some(rest) = glob.strip_prefix("**/") {
          return glob_matches(rest, path) || path.rsplit_once('/').is_some_and(|(_, base)| glob_matches(rest, base));
      }
      if let Some(ext) = glob.strip_prefix("*.") {
          return path.rsplit_once('.').is_some_and(|(_, e)| e == ext);
      }
      glob == path
  }
  ```
  Re-export: `pub use capability::{Capability, GrantSet};`.

- [ ] **Step 3: Run, then add `limits.rs`.** `cargo test -p lini-extension capability::tests` — **Expected: PASS**. Then write the failing `limits.rs` test:
  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use std::time::Duration;

      #[test]
      fn deadline_and_memory_consts_are_bounded() {
          assert!(MAX_ACTIVATION_DEADLINE >= Duration::from_millis(50));
          assert!(MAX_ACTIVATION_DEADLINE <= Duration::from_secs(2), "activation must not hang a keystroke");
          assert!(MAX_GUEST_MEMORY_BYTES >= 1 << 20);   // at least 1 MiB to be useful
          assert!(MAX_GUEST_MEMORY_BYTES <= 256 << 20);  // capped so a guest can't OOM the host
      }

      #[test]
      fn store_limits_spec_carries_the_memory_cap() {
          let spec = StoreLimitsSpec::default();
          assert_eq!(spec.max_memory_bytes, MAX_GUEST_MEMORY_BYTES);
      }
  }
  ```
  Run: `cargo test -p lini-extension limits::tests` — **Expected: FAIL**. Implement `limits.rs`:
  ```rust
  //! Sandbox limit configuration: the named safety consts and a pure spec the wasmtime glue maps
  //! to a `StoreLimits` + epoch deadline. The deadline is advanced manually in tests (no wall clock).

  use std::time::Duration;

  /// The maximum wall-time a guest may run inside `activate`/a handler before the epoch interrupt
  /// traps it. Bounded so a runaway guest can never hang a keystroke (spec §3.4).
  pub const MAX_ACTIVATION_DEADLINE: Duration = Duration::from_millis(250);

  /// The maximum guest linear memory; an over-cap allocation fails inside the guest, never OOMing
  /// the host (spec §3.4). 64 MiB.
  pub const MAX_GUEST_MEMORY_BYTES: usize = 64 << 20;

  /// A pure description of a guest store's limits. Workstream S maps this onto wasmtime's
  /// `StoreLimitsBuilder` + epoch deadline; keeping it a plain value keeps this module headless.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct StoreLimitsSpec {
      /// The linear-memory cap in bytes.
      pub max_memory_bytes: usize,
      /// The activation/handler deadline.
      pub deadline: Duration,
  }

  impl Default for StoreLimitsSpec {
      fn default() -> Self {
          Self { max_memory_bytes: MAX_GUEST_MEMORY_BYTES, deadline: MAX_ACTIVATION_DEADLINE }
      }
  }
  ```
  Re-export: `pub use limits::{StoreLimitsSpec, MAX_ACTIVATION_DEADLINE, MAX_GUEST_MEMORY_BYTES};`. Run `cargo test -p lini-extension limits::tests` — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  feat(extension): default-deny capability/GrantSet + named sandbox-limit consts
  ```
  Gate: `cargo xtask check`.

---

### Task H6: `host.rs` — the narrow read-only host **service traits**

Define (signatures only) the four mediated, GPU-free service traits `workbench` implements over the live `Document`/`Workspace`: `HostEditor`, `HostWorkspace`, `HostStatusBar`, `HostNotify`. These keep `extension` at L3: the crate depends on the editor *only* through these traits. Host calls are async (run on the background executor) — model that with `async fn` in the trait (the host glue in workstream S adapts them to wasmtime's async host functions). Include the shared value types (`HostRange`, `HostEdit`, `LogLevel`, `IoError`) mirroring the WIT `types` interface, and a `HostContext` aggregating the trait objects + a `GrantSet`, with capability-gated wrapper methods that are the unit-testable seam (a fake host proves a denied call returns `CapabilityDenied` without any wasmtime).

**Files:**
- Create: `crates/extension/src/host.rs`
- Modify: `crates/extension/src/lib.rs` (re-exports)
- Modify: `crates/extension/src/error.rs` (already has `HostError`)
- Test: in-module `#[cfg(test)]` with a fake host

- [ ] **Step 1: Write the failing tests** (a fake host implementing the traits proves gating + mediation, no wasmtime):
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use crate::capability::{Capability, GrantSet};

      #[derive(Default)]
      struct FakeHost {
          text: String,
          status: std::cell::RefCell<Vec<(String, String)>>,
      }
      impl HostEditor for FakeHost {
          fn read_text(&self) -> String { self.text.clone() }
          fn read_selection(&self) -> HostRange { HostRange { start: 0, end: 0 } }
          fn apply_edit(&self, _edits: &[HostEdit]) -> Result<(), HostError> { Ok(()) }
          fn add_decoration(&self, _range: HostRange, _kind: &str) {}
      }
      impl HostStatusBar for FakeHost {
          fn set_item(&self, id: &str, text: &str) {
              self.status.borrow_mut().push((id.into(), text.into()));
          }
      }

      #[test]
      fn granted_read_text_passes_through_the_mediated_seam() {
          let host = FakeHost { text: "hello world".into(), ..Default::default() };
          let grants = GrantSet::from_manifest("x", &[Capability::EditorRead]);
          let ctx = HostContext::new("x", grants);
          assert_eq!(ctx.read_text(&host).unwrap(), "hello world");
      }

      #[test]
      fn ungranted_read_text_is_denied_before_touching_the_host() {
          let host = FakeHost { text: "secret".into(), ..Default::default() };
          let ctx = HostContext::new("x", GrantSet::default()); // default-deny
          let err = ctx.read_text(&host).unwrap_err();
          assert_eq!(err.extension, "x");
          assert!(err.requested.contains("editor:read"));
      }

      #[test]
      fn set_status_item_is_a_contributed_surface_not_capability_gated() {
          let host = FakeHost::default();
          let ctx = HostContext::new("x", GrantSet::default());
          ctx.set_status_item(&host, "x.count", "42 words");
          assert_eq!(host.status.borrow().as_slice(), &[("x.count".to_string(), "42 words".to_string())]);
      }
  }
  ```
  Run: `cargo test -p lini-extension host::tests` — **Expected: FAIL**.

- [ ] **Step 2: Implement `host.rs`.**
  ```rust
  //! The narrow read-only host service traits the editor seam is mediated through, plus the
  //! capability-gated [`HostContext`] wrapper. Defined HERE (so `extension` stays GPU-free) and
  //! IMPLEMENTED in `workbench` over the live `Document`/`Workspace`. Host calls are async on the
  //! background executor; the trait methods are sync value-returning seams that the wasmtime glue
  //! (workstream S) drives from an async host function.

  use crate::capability::{Capability, GrantSet};
  use crate::error::{CapabilityDenied, HostError};

  /// A byte-offset range in the active buffer (mirrors WIT `types.range`).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct HostRange {
      /// Start byte offset.
      pub start: u32,
      /// End byte offset.
      pub end: u32,
  }

  /// A single edit applied as part of one transaction (mirrors WIT `types.edit`).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct HostEdit {
      /// The replaced range.
      pub range: HostRange,
      /// The replacement text.
      pub text: String,
  }

  /// Log/notify severity (mirrors WIT `types.level`).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum LogLevel {
      /// Debug-level.
      Debug,
      /// Informational.
      Info,
      /// Warning.
      Warn,
      /// Error.
      Error,
  }

  /// A mediated filesystem error (mirrors WIT `types.io-error`).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum IoError {
      /// The path was not found.
      NotFound,
      /// The path was denied (capability or permissions).
      Denied,
      /// Any other I/O failure.
      Other(String),
  }

  /// Read-only + mediated-write access to the active editor buffer.
  pub trait HostEditor {
      /// The full active-buffer text. Capability: `editor:read`.
      fn read_text(&self) -> String;
      /// The active selection as a byte range. Capability: `editor:read`.
      fn read_selection(&self) -> HostRange;
      /// Apply edits as ONE undo-transaction through the existing text machinery.
      /// Capability: `editor:write`. The only write path into the buffer.
      fn apply_edit(&self, edits: &[HostEdit]) -> Result<(), HostError>;
      /// Add a decoration over a range. Capability: `editor:write`.
      fn add_decoration(&self, range: HostRange, kind: &str);
  }

  /// Read-only workspace access.
  pub trait HostWorkspace {
      /// Read a file's bytes. Capability: `fs:read` (path-checked against the granted glob).
      fn read_file(&self, path: &str) -> Result<Vec<u8>, IoError>;
      /// Register interest in a path so the guest's `on-change` fires. (Wiring in workstream S.)
      fn watch(&self, path: &str);
  }

  /// Setting a contributed status-bar item (a contributed surface, not capability-gated).
  pub trait HostStatusBar {
      /// Set the text of a contributed status-bar item by id.
      fn set_item(&self, id: &str, text: &str);
  }

  /// Surfacing a notification to the user (not capability-gated).
  pub trait HostNotify {
      /// Show a transient notification.
      fn notify(&self, level: LogLevel, message: &str);
  }

  /// Aggregates one extension instance's grant set; every gated host call goes through here so the
  /// default-deny check runs BEFORE the host resource is touched. This is the unit-testable seam.
  #[derive(Debug)]
  pub struct HostContext {
      ext_id: String,
      grants: GrantSet,
  }

  impl HostContext {
      /// Construct a context for one extension instance.
      pub fn new(ext_id: &str, grants: GrantSet) -> Self {
          Self { ext_id: ext_id.to_string(), grants }
      }

      /// The extension id this context guards.
      pub fn extension_id(&self) -> &str {
          &self.ext_id
      }

      /// Gated `read-text`: denies before touching the host when `editor:read` is not granted.
      pub fn read_text(&self, host: &dyn HostEditor) -> Result<String, CapabilityDenied> {
          self.grants.check(&Capability::EditorRead)?;
          Ok(host.read_text())
      }

      /// Gated `read-selection`.
      pub fn read_selection(&self, host: &dyn HostEditor) -> Result<HostRange, CapabilityDenied> {
          self.grants.check(&Capability::EditorRead)?;
          Ok(host.read_selection())
      }

      /// Gated `apply-edit`: requires `editor:write`. Host failures surface as [`HostError`].
      pub fn apply_edit(
          &self,
          host: &dyn HostEditor,
          edits: &[HostEdit],
      ) -> Result<Result<(), HostError>, CapabilityDenied> {
          self.grants.check(&Capability::EditorWrite)?;
          Ok(host.apply_edit(edits))
      }

      /// Gated `read-file`: path-checked against the granted `fs:read` glob.
      pub fn read_file(
          &self,
          host: &dyn HostWorkspace,
          path: &str,
      ) -> Result<Result<Vec<u8>, IoError>, CapabilityDenied> {
          self.grants.check_fs_read(path)?;
          Ok(host.read_file(path))
      }

      /// Set a contributed status-bar item (a contributed surface — not capability-gated).
      pub fn set_status_item(&self, host: &dyn HostStatusBar, id: &str, text: &str) {
          host.set_item(id, text);
      }
  }
  ```
  Re-export: `pub use host::{HostContext, HostEditor, HostWorkspace, HostStatusBar, HostNotify, HostRange, HostEdit, LogLevel, IoError};`.

- [ ] **Step 3: Run.** `cargo test -p lini-extension host::tests` — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  feat(extension): mediated host service traits + capability-gated HostContext
  ```
  Gate: `cargo xtask check`.

---

### Task H7: `registry.rs` — the contribution registry with precedence-tier dedup + typed queries [REVIEW]

Ingest manifests (built-in and future third-party) into a `Registry`; dedup colliding contribution ids by **precedence tier** (`fallback < default < extend < override`, *names* not weights, §7.4); expose typed queries (`commands()`, `themes()`, `keybindings()`, `languages()`, `settings()`, `status_bar_items()`). `override`/`extend` win over `default`/`fallback`; same-tier collisions surface `RegistryError::DuplicateAtTier`. The Phase-5 `CommandRegistry`/`ThemeSet`/`Keymap` are *populated from* this (the actual population is workstream W/B; here the registry must expose exactly the typed views they consume).

**Files:**
- Create: `crates/extension/src/registry.rs`
- Modify: `crates/extension/src/lib.rs` (re-exports)
- Test: in-module `#[cfg(test)]` with an independent dedup oracle

- [ ] **Step 1: Write the failing tests.**
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use crate::manifest::Manifest;

      fn manifest_with_command(id: &str, cmd_id: &str, title: &str) -> Manifest {
          let src = format!(
              r#"{{"id":"{id}","version":"1.0.0","contributes":{{"commands":[{{"id":"{cmd_id}","title":"{title}"}}]}}}}"#
          );
          Manifest::parse(&src).unwrap().0
      }

      #[test]
      fn ingests_and_queries_typed_contributions() {
          let mut reg = Registry::new();
          reg.ingest(&manifest_with_command("a", "cmd.x", "X"), PrecedenceTier::Default).unwrap();
          let cmds = reg.commands();
          assert_eq!(cmds.len(), 1);
          assert_eq!(cmds[0].id, "cmd.x");
          assert_eq!(cmds[0].title, "X");
      }

      #[test]
      fn higher_tier_overrides_same_id() {
          let mut reg = Registry::new();
          reg.ingest(&manifest_with_command("builtin", "cmd.x", "Builtin X"), PrecedenceTier::Default).unwrap();
          reg.ingest(&manifest_with_command("plugin", "cmd.x", "Plugin X"), PrecedenceTier::Override).unwrap();
          let cmds = reg.commands();
          // Independent oracle: override beats default for the same id; exactly one entry remains.
          assert_eq!(cmds.len(), 1);
          assert_eq!(cmds[0].title, "Plugin X");
      }

      #[test]
      fn lower_tier_does_not_override_higher() {
          let mut reg = Registry::new();
          reg.ingest(&manifest_with_command("plugin", "cmd.x", "Plugin X"), PrecedenceTier::Override).unwrap();
          reg.ingest(&manifest_with_command("builtin", "cmd.x", "Builtin X"), PrecedenceTier::Fallback).unwrap();
          assert_eq!(reg.commands()[0].title, "Plugin X", "fallback must not clobber override");
      }

      #[test]
      fn same_tier_collision_is_an_error() {
          let mut reg = Registry::new();
          reg.ingest(&manifest_with_command("a", "cmd.x", "A"), PrecedenceTier::Default).unwrap();
          let err = reg.ingest(&manifest_with_command("b", "cmd.x", "B"), PrecedenceTier::Default).unwrap_err();
          assert!(matches!(err, RegistryError::DuplicateAtTier { ref id, .. } if id == "cmd.x"));
      }

      #[test]
      fn tiers_order_fallback_default_extend_override() {
          assert!(PrecedenceTier::Fallback < PrecedenceTier::Default);
          assert!(PrecedenceTier::Default < PrecedenceTier::Extend);
          assert!(PrecedenceTier::Extend < PrecedenceTier::Override);
      }
  }
  ```
  Run: `cargo test -p lini-extension registry::tests` — **Expected: FAIL**.

- [ ] **Step 2: Implement `registry.rs`.**
  ```rust
  //! The contribution registry: ingests manifests, dedups colliding ids by precedence tier, and
  //! exposes typed queries the Phase-5 `CommandRegistry`/`ThemeSet`/`Keymap` are populated from.

  use std::collections::BTreeMap;

  use crate::error::RegistryError;
  use crate::manifest::{
      CommandContribution, KeybindingContribution, LanguageContribution, Manifest,
      SettingsContribution, StatusBarItemContribution, ThemeContribution,
  };

  /// The precedence tier of a contribution (§7.4 — names, not numeric weights). Higher tiers win
  /// over lower; a same-tier id collision is an error.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
  pub enum PrecedenceTier {
      /// The weakest tier — used only if nothing else provides the id.
      Fallback,
      /// The normal built-in/extension tier.
      Default,
      /// Augments a `default` contribution.
      Extend,
      /// The strongest tier — always wins.
      Override,
  }

  impl PrecedenceTier {
      /// A stable name for diagnostics.
      pub fn name(self) -> &'static str {
          match self {
              PrecedenceTier::Fallback => "fallback",
              PrecedenceTier::Default => "default",
              PrecedenceTier::Extend => "extend",
              PrecedenceTier::Override => "override",
          }
      }
  }

  /// One tier-tagged contribution slot keyed by id, recording the source extension for diagnostics.
  #[derive(Debug, Clone)]
  struct Slot<T> {
      tier: PrecedenceTier,
      source_ext: String,
      value: T,
  }

  /// Insert/replace by precedence: higher tier wins, lower is ignored, same-tier collides.
  fn merge<T>(
      map: &mut BTreeMap<String, Slot<T>>,
      id: String,
      tier: PrecedenceTier,
      source_ext: &str,
      value: T,
      kind: &'static str,
  ) -> Result<(), RegistryError> {
      match map.get(&id) {
          Some(existing) if existing.tier == tier => Err(RegistryError::DuplicateAtTier {
              id,
              tier: tier.name(),
              a: existing.source_ext.clone(),
              b: source_ext.to_string(),
          }),
          Some(existing) if existing.tier > tier => Ok(()), // keep the higher tier
          _ => {
              map.insert(id, Slot { tier, source_ext: source_ext.to_string(), value });
              Ok(())
          }
      }
      .map_err(|e| { let _ = kind; e })
  }

  /// The aggregate contribution registry.
  #[derive(Debug, Default)]
  pub struct Registry {
      commands: BTreeMap<String, Slot<CommandContribution>>,
      keybindings: BTreeMap<String, Slot<KeybindingContribution>>,
      themes: BTreeMap<String, Slot<ThemeContribution>>,
      languages: BTreeMap<String, Slot<LanguageContribution>>,
      settings: BTreeMap<String, Slot<SettingsContribution>>,
      status_bar_items: BTreeMap<String, Slot<StatusBarItemContribution>>,
  }

  impl Registry {
      /// An empty registry.
      pub fn new() -> Self {
          Self::default()
      }

      /// Ingest one manifest's contributions at `tier`. A same-tier id collision is an error; the
      /// already-ingested contributions remain (the caller decides whether to surface and continue).
      pub fn ingest(&mut self, m: &Manifest, tier: PrecedenceTier) -> Result<(), RegistryError> {
          for c in &m.contributes.commands {
              merge(&mut self.commands, c.id.clone(), tier, &m.id, c.clone(), "commands")?;
          }
          for k in &m.contributes.keybindings {
              let id = format!("{}@{}", k.key, k.command);
              merge(&mut self.keybindings, id, tier, &m.id, k.clone(), "keybindings")?;
          }
          for t in &m.contributes.themes {
              merge(&mut self.themes, t.name.clone(), tier, &m.id, t.clone(), "themes")?;
          }
          for l in &m.contributes.languages {
              merge(&mut self.languages, l.id.clone(), tier, &m.id, l.clone(), "languages")?;
          }
          for s in &m.contributes.settings {
              merge(&mut self.settings, s.key.clone(), tier, &m.id, s.clone(), "settings")?;
          }
          for s in &m.contributes.status_bar_items {
              merge(&mut self.status_bar_items, s.id.clone(), tier, &m.id, s.clone(), "statusBarItems")?;
          }
          Ok(())
      }

      /// All winning command contributions (id-sorted, deterministic).
      pub fn commands(&self) -> Vec<&CommandContribution> {
          self.commands.values().map(|s| &s.value).collect()
      }
      /// All winning keybinding contributions.
      pub fn keybindings(&self) -> Vec<&KeybindingContribution> {
          self.keybindings.values().map(|s| &s.value).collect()
      }
      /// All winning theme contributions.
      pub fn themes(&self) -> Vec<&ThemeContribution> {
          self.themes.values().map(|s| &s.value).collect()
      }
      /// All winning language contributions.
      pub fn languages(&self) -> Vec<&LanguageContribution> {
          self.languages.values().map(|s| &s.value).collect()
      }
      /// All winning settings-schema contributions.
      pub fn settings(&self) -> Vec<&SettingsContribution> {
          self.settings.values().map(|s| &s.value).collect()
      }
      /// All winning status-bar item contributions.
      pub fn status_bar_items(&self) -> Vec<&StatusBarItemContribution> {
          self.status_bar_items.values().map(|s| &s.value).collect()
      }
  }
  ```
  Re-export: `pub use registry::{Registry, PrecedenceTier};`.

- [ ] **Step 3: Run.** `cargo test -p lini-extension registry::tests` — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  feat(extension): contribution registry — precedence-tier dedup + typed queries
  ```
  Gate: `cargo xtask check`.

---

### Task H8: registry dedup proptest against an independent oracle + coverage backfill

Pin the precedence law with a proptest whose oracle is a from-scratch fold (highest-tier-per-id, sorted), shared with no engine code; backfill any uncovered branch (e.g. `Extend` tier, `keybinding` dedup) so the crate clears the 90% PURE_CRATE bar.

**Files:**
- Modify: `crates/extension/src/registry.rs` (proptest + edge-case units)

- [ ] **Step 1: Write the failing proptest.**
  ```rust
  #[cfg(test)]
  mod prop {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use crate::manifest::Manifest;
      use proptest::prelude::*;
      use std::collections::BTreeMap;

      fn tier(i: u8) -> PrecedenceTier {
          match i % 4 {
              0 => PrecedenceTier::Fallback,
              1 => PrecedenceTier::Default,
              2 => PrecedenceTier::Extend,
              _ => PrecedenceTier::Override,
          }
      }

      proptest! {
          // For a stream of (cmd_id, tier) ingests with DISTINCT (id,tier) pairs, the winning title
          // for each id equals the highest-tier entry's title — matching an independent fold oracle.
          #[test]
          fn highest_tier_wins_per_id(entries in prop::collection::vec((0u8..4, 0u8..6), 0..30)) {
              // Deduplicate to distinct (id,tier) so no same-tier collision occurs.
              let mut seen = std::collections::BTreeSet::new();
              let entries: Vec<(u8, u8)> = entries.into_iter()
                  .filter(|(t, id)| seen.insert((*t, *id)))
                  .collect();

              let mut reg = Registry::new();
              let mut oracle: BTreeMap<u8, (PrecedenceTier, String)> = BTreeMap::new();
              for (ti, id) in &entries {
                  let title = format!("ext{ti}");
                  let src = format!(
                      r#"{{"id":"e{ti}{id}","version":"1.0.0","contributes":{{"commands":[{{"id":"c{id}","title":"{title}"}}]}}}}"#
                  );
                  let m = Manifest::parse(&src).unwrap().0;
                  reg.ingest(&m, tier(*ti)).unwrap();
                  let e = oracle.entry(*id).or_insert((PrecedenceTier::Fallback, String::new()));
                  if tier(*ti) >= e.0 { *e = (tier(*ti), title); }
              }
              for c in reg.commands() {
                  let id: u8 = c.id.trim_start_matches('c').parse().unwrap();
                  prop_assert_eq!(&c.title, &oracle[&id].1);
              }
          }
      }
  }
  ```
  Run: `cargo test -p lini-extension registry::prop` — **Expected: PASS** (H7 satisfies it; treat a failure as a real bug to fix). Add a unit covering `Extend` and a keybinding dedup if `cargo llvm-cov -p lini-extension` (run locally) shows an uncovered branch.

- [ ] **Step 2: Verify coverage.** Run `cargo xtask check` (which runs `cargo xtask preflight`); separately run `cargo llvm-cov -p lini-extension --summary-only` and confirm `lini-extension` ≥ 90% line coverage. If any module is short, add targeted units (e.g. `PrecedenceTier::name` for every variant, `IoError::Other`, `Capability::label` for `Net`/`ProcessExec`) before committing.

- [ ] **Step 3: Commit.**
  ```
  test(extension): registry precedence proptest vs independent fold oracle
  ```
  Gate: `cargo xtask check`.

---

Scope covered: H1 satisfies DoD §4.2 (`crates/extension` created charter-first; preflight L3 slot reserved; charter "Allowed dependencies" matches) and the `PURE_CRATES`/coverage half of §4.1. H2–H3 deliver the `manifest.json` schema + friendly non-fatal validation (the parse half of the §4.4 `word-count` pipeline, consumed by workstreams W/X). H4 delivers activation-event matching + lazy instantiation (the `activated onLanguage:markdown` step of §4.4). H5 delivers the default-deny capability model exercised in §4.4's `denied fs:write` and the named `MAX_ACTIVATION_DEADLINE`/`MAX_GUEST_MEMORY_BYTES` consts underpinning §4.5's sandbox-limit tests. H6 defines the mediated `HostEditor`/`HostWorkspace`/`HostStatusBar`/`HostNotify` service traits + capability-gated `HostContext` that §4.4's "reads text via the host / sets a status-bar item" and §4.7's status-bar surface are built on. H7–H8 deliver the precedence-tiered contribution registry + typed queries that §4.6 (built-ins-as-contributions: `ThemeSet`/`CommandRegistry` populated from the registry) depends on. The headless ≥90%-coverage, independent-oracle, clock-free testing discipline across all tasks satisfies §6 for the `extension` PURE_CRATE.


---

## Workstream S: Sandbox — WIT v0, wasmtime host, capabilities, limits

This workstream stands up the headless sandbox foundation of `lini-extension`: it scaffolds the L3 crate charter-first, pins the wasmtime + wit-bindgen stack as one locked unit, freezes `wit/lini.wit` v0 with a compatibility test, builds the default-deny `GrantSet` capability model, defines `StoreLimits` + epoch-deadline limit config, and wires the wasmtime `Engine`/`component::Linker`/per-instance `Store` host over the narrow service traits — keeping every capability/limit decision unit-testable headlessly while the wasm round-trip is deferred to the X integration test.

**Verified toolchain (pinned as ONE locked unit, checked against crates.io on 2026-06-23):**
- `wasmtime = "46.0.0"` (published 2026-06-22; `component-model` feature is default-on; provides `Config::epoch_interruption`, `Engine::increment_epoch`, `Store::set_epoch_deadline`/`epoch_deadline_trap`, `Store::limiter`, `StoreLimitsBuilder`, `component::{Component, Linker, bindgen!}`, async via `Config::async_support`).
- `wit-bindgen = "0.58.0"` (published 2026-06-08; guest-side `generate!` macro for `extensions/word-count/`, consumed by workstream X — host uses wasmtime's own re-exported `component::bindgen!`).

These two are pinned exact (`=`) and float together only after re-validating the WIT compat test + the host/limit tests, exactly like the `notify`/grammar units already in `[workspace.dependencies]`.

---

### Task S1: Scaffold `lini-extension` charter-first + pin the wasmtime/wit-bindgen unit [REVIEW]

Creates the L3 crate via the charter-first flow (the preflight LAYERS/INTERNAL_DEPS slot is already reserved), fills `AGENTS.md` completely, pins the toolchain as one locked unit, and adds `extension` to the coverage gate. No host code yet — this is the governance + dependency keystone every later task builds on.

**Files:**
- Create: `crates/extension/AGENTS.md` (scaffolded, then filled)
- Create: `crates/extension/Cargo.toml`
- Create: `crates/extension/src/lib.rs`
- Modify: `Cargo.toml` (root `[workspace.dependencies]`)
- Modify: `xtask/src/coverage.rs` (`PURE_CRATES`)
- Test: `xtask/src/coverage.rs` (a unit assertion that `extension` is in `PURE_CRATES`)

- [ ] **Step 1: Scaffold the crate (charter-first).** Run `cargo xtask new-crate extension`. This writes `crates/extension/{Cargo.toml, src/lib.rs, AGENTS.md}` from the template and inserts `- extension — crates/extension/AGENTS.md` into the root index. Do NOT write any module yet.

- [ ] **Step 2: Write the failing coverage-membership test (REAL test code).** Add to the `#[cfg(test)] mod tests` block in `xtask/src/coverage.rs`:
  ```rust
  #[test]
  fn extension_is_a_pure_crate() {
      assert!(
          PURE_CRATES.contains(&"extension"),
          "lini-extension is a headless L3 crate and must be coverage-gated (spec §4.1)"
      );
  }
  ```

- [ ] **Step 3: Run it — Expected: FAIL.** `cargo test -p xtask extension_is_a_pure_crate` (fails: `extension` not yet in `PURE_CRATES`).

- [ ] **Step 4: Add `extension` to `PURE_CRATES` (REAL code).** In `xtask/src/coverage.rs`:
  ```rust
  const PURE_CRATES: &[&str] = &[
      "core", "text", "fs", "config", "syntax", "search", "commands", "extension",
  ];
  ```

- [ ] **Step 5: Run it — Expected: PASS.** `cargo test -p xtask extension_is_a_pure_crate`.

- [ ] **Step 6: Pin the wasmtime/wit-bindgen unit (REAL code).** Append to root `Cargo.toml` `[workspace.dependencies]`:
  ```toml
  # Phase 6 (lini-extension). The wasmtime component-model host + wit-bindgen guest generator are
  # pinned EXACT as ONE locked unit (like the `notify`/tree-sitter units): they share the WIT/
  # component-model ABI. NEVER float either independently via `cargo update` — a drift would silently
  # change the generated host/guest bindings. Re-validate the WIT compat test + host/limit tests after
  # any bump. Verified latest stable on 2026-06-23: wasmtime 46.0.0, wit-bindgen 0.58.0.
  # `component-model` is default-on in wasmtime; `async` enables off-UI-thread host calls (spec §3.4).
  wasmtime    = { version = "=46.0.0", default-features = true, features = ["component-model", "async", "cranelift"] }
  wit-bindgen = "=0.58.0"   # guest-side generate! for extensions/word-count (workstream X)
  ```

- [ ] **Step 7: Set `crates/extension/Cargo.toml` to match the charter (REAL code).**
  ```toml
  [package]
  name = "lini-extension"
  version = "0.0.0"
  edition.workspace = true
  license.workspace = true

  [lints]
  workspace = true

  [dependencies]
  lini-core = { path = "../core" }
  lini-config = { path = "../config" }
  lini-commands = { path = "../commands" }
  wasmtime = { workspace = true }
  serde = { workspace = true }
  serde_json = { workspace = true }
  thiserror = { workspace = true }

  [dev-dependencies]
  proptest = { workspace = true }
  ```
  Add `serde_json = "1.0"` to root `[workspace.dependencies]` if absent (the manifest parser in workstream H needs it; pin it here so the crate compiles).

- [ ] **Step 8: Fill `crates/extension/AGENTS.md` completely (REAL charter).** All eight required `## ` sections (preflight enforces them). The "Allowed dependencies" section MUST name `lini-core`, `lini-config`, `lini-commands`, `wasmtime`, `wit-bindgen`, `serde`, `serde_json`, `thiserror` (the layering drift check greps for `lini-<dep>`). Key invariants to record: GPU-free / no `gpui` / no upward edge; default-deny capabilities; epoch-deadline + memory-cap enforced; `lini.wit` v0 frozen + additive-only; capability/limit LOGIC headless-testable, the wasm glue covered by the X integration test; no `unwrap`/`expect` outside tests. State the service-trait seam (`HostEditor`/`HostWorkspace`/`HostStatusBar`/`HostNotify` defined here, implemented in `workbench`).

- [ ] **Step 9: Write the lib.rs crate-doc + module skeleton (REAL code).** `crates/extension/src/lib.rs`:
  ```rust
  //! `lini-extension` — the headless (L3, GPU-free) extension host: the contribution registry,
  //! the `manifest.json` schema, the frozen `lini.wit` v0 host contract, the wasmtime sandbox
  //! (capability-gated, epoch-interrupted, memory-capped), and activation. See `AGENTS.md`.
  //!
  //! The editor/workspace seam is reached ONLY through the narrow read-only service traits defined
  //! here and implemented in `workbench` over the live `Document`/`Workspace`, so this crate never
  //! links `gpui` and never takes an upward edge.

  mod error;
  pub use error::{CapabilityDenied, HostError, ManifestError, RegistryError};

  mod capability;
  pub use capability::{Capability, GrantSet, GrantWarning};

  mod limits;
  pub use limits::{Limits, MAX_ACTIVATION_DEADLINE, MAX_GUEST_MEMORY_BYTES};
  ```
  (Modules `manifest`/`registry`/`activation`/`host` are added by their owning workstreams; this commit ships only the sandbox spine so the crate builds green.)

- [ ] **Step 10: Run `cargo xtask check` — Expected: PASS** (preflight green: charter complete, deps match, layering L3 → core/config/commands holds; fmt/clippy/test green).

- [ ] **Step 11: Commit.** `git commit` — `feat(extension): scaffold lini-extension charter-first + pin wasmtime/wit-bindgen unit`

---

### Task S2: `error.rs` — the thiserror error surface

Defines the typed error enums the whole crate returns (no `unwrap`/`expect` outside tests, mirroring `config::error`). Bite-sized and standalone so later tasks import them.

**Files:**
- Create: `crates/extension/src/error.rs`
- Test: `crates/extension/src/error.rs` (`#[cfg(test)] mod tests`)

- [ ] **Step 1: Write the failing test (REAL test code).** In `crates/extension/src/error.rs`:
  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;

      #[test]
      fn errors_render_friendly_messages() {
          let d = CapabilityDenied {
              capability: "editor:write".to_string(),
              import: "apply-edit".to_string(),
          };
          assert!(d.to_string().contains("apply-edit"));
          assert!(d.to_string().contains("editor:write"));

          let h = HostError::Trap {
              reason: "epoch deadline exceeded".to_string(),
          };
          assert!(h.to_string().contains("deadline"));

          let m = ManifestError::Json {
              message: "expected `,`".to_string(),
          };
          assert!(m.to_string().contains("expected"));

          let r = RegistryError::DuplicateId {
              id: "lini.word-count".to_string(),
          };
          assert!(r.to_string().contains("word-count"));
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (`error.rs` has no types). `cargo test -p lini-extension errors_render_friendly_messages`.

- [ ] **Step 3: Implement the error enums (REAL code).** Above the test module in `crates/extension/src/error.rs`:
  ```rust
  //! The crate's typed error surface (`thiserror`). Nothing here ever panics; a malformed manifest,
  //! a denied capability, or a guest trap is a value, not an abort (mirrors `lini_config`).

  /// A host import was called whose backing [`crate::Capability`] the manifest did not grant.
  ///
  /// For `result`-typed WIT imports this is surfaced to the guest as the error arm; for infallible
  /// imports the host traps the instance instead (the call never reaches a host resource — spec §3.3).
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  #[error("capability denied: import `{import}` requires `{capability}`, which was not granted")]
  pub struct CapabilityDenied {
      /// The host import that was refused (e.g. `"apply-edit"`).
      pub import: String,
      /// The capability the manifest would have had to declare (e.g. `"editor:write"`).
      pub capability: String,
  }

  /// A failure originating in the wasmtime sandbox (instantiation, a guest trap, or a host-call
  /// failure). Carries a message, never a live wasmtime handle, so it stays GPU-free and `Send`.
  #[derive(Debug, thiserror::Error)]
  pub enum HostError {
      /// The component failed to compile or instantiate.
      #[error("failed to instantiate extension component: {message}")]
      Instantiate {
          /// The wasmtime error message.
          message: String,
      },
      /// The guest trapped (an epoch-deadline interrupt, a memory-cap growth failure, or a panic).
      #[error("extension guest trapped: {reason}")]
      Trap {
          /// A short human-readable reason (e.g. `"epoch deadline exceeded"`).
          reason: String,
      },
      /// A denied capability propagated out of an infallible host call as a trap.
      #[error(transparent)]
      Denied(#[from] CapabilityDenied),
  }

  /// A fatal error parsing a `manifest.json` (the schema is unrecoverable JSON). Non-fatal findings
  /// are warnings (see the manifest module), mirroring `lini_config::ConfigWarning`.
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  pub enum ManifestError {
      /// The manifest text was not valid JSON.
      #[error("manifest is not valid JSON: {message}")]
      Json {
          /// The serde_json error message.
          message: String,
      },
  }

  /// A fatal error ingesting a manifest into the contribution registry.
  #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
  pub enum RegistryError {
      /// Two extensions in the same precedence tier claimed the same contribution id.
      #[error("duplicate contribution id `{id}` within one precedence tier")]
      DuplicateId {
          /// The colliding fully-qualified id.
          id: String,
      },
  }
  ```

- [ ] **Step 4: Run it — Expected: PASS.** `cargo test -p lini-extension errors_render_friendly_messages`.

- [ ] **Step 5: `cargo xtask check` — Expected: PASS.**

- [ ] **Step 6: Commit.** `feat(extension): typed thiserror error surface (Manifest/Registry/Host/CapabilityDenied)`

---

### Task S3: `capability.rs` — `Capability` enum + default-deny `GrantSet` [REVIEW]

The capability model: the `Capability` enum, a `GrantSet` derived from the manifest's requested capabilities, and the default-deny check that gates every host import. This is the security keystone — fully headless, oracle-tested, no wasmtime involved.

**Files:**
- Create: `crates/extension/src/capability.rs`
- Test: `crates/extension/src/capability.rs` (`#[cfg(test)] mod tests` + proptests)

- [ ] **Step 1: Write the failing tests (REAL test code).** In `crates/extension/src/capability.rs`:
  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;

      #[test]
      fn empty_grantset_denies_every_import() {
          let g = GrantSet::default();
          // Default-deny: with nothing granted, EVERY capability-bearing import is refused.
          for import in [
              "exec-command",
              "read-text",
              "read-selection",
              "apply-edit",
              "add-decoration",
              "read-file",
          ] {
              let needed = Capability::required_by(import).expect("import has a capability");
              assert!(
                  g.check(import, &needed).is_err(),
                  "import `{import}` must be denied by an empty grant set"
              );
          }
      }

      #[test]
      fn log_and_notify_need_no_capability() {
          // `log` and `notify` are ungated (spec §3.3 lists no capability for them).
          assert!(Capability::required_by("log").is_none());
          assert!(Capability::required_by("notify").is_none());
          assert!(Capability::required_by("set-status-item").is_none());
      }

      #[test]
      fn granting_editor_read_allows_read_text_only() {
          let g = GrantSet::from_capabilities([Capability::EditorRead]);
          assert!(g.check("read-text", &Capability::EditorRead).is_ok());
          assert!(g.check("read-selection", &Capability::EditorRead).is_ok());
          // editor:read does NOT imply editor:write — apply-edit stays denied.
          assert!(g.check("apply-edit", &Capability::EditorWrite).is_err());
      }

      #[test]
      fn fs_read_glob_matches_only_declared_paths() {
          let g = GrantSet::from_capabilities([Capability::FsRead("docs/**".into())]);
          assert!(g.allows_fs_read("docs/a/b.md"));
          assert!(!g.allows_fs_read("secret.key"));
      }

      #[test]
      fn denial_names_the_missing_capability() {
          let g = GrantSet::default();
          let err = g
              .check("apply-edit", &Capability::EditorWrite)
              .expect_err("must deny");
          assert_eq!(err.import, "apply-edit");
          assert_eq!(err.capability, "editor:write");
      }

      #[test]
      fn wildcard_fs_read_is_flagged_as_a_warning() {
          let (g, warnings) = GrantSet::from_manifest_caps([Capability::FsRead("**".into())]);
          assert!(g.allows_fs_read("anything/at/all"));
          assert!(
              warnings.iter().any(|w| matches!(w, GrantWarning::WildcardGrant { .. })),
              "a `**` fs grant must be surfaced loudly for install review"
          );
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL.** `cargo test -p lini-extension capability::`.

- [ ] **Step 3: Implement the capability model (REAL code).** Above the tests in `crates/extension/src/capability.rs`:
  ```rust
  //! The capability model (spec §3.3 / P6-D4): a `Capability` enum, a default-deny `GrantSet` derived
  //! from the manifest, and the gate every host import passes through. Pure and headless — wasmtime
  //! never appears here; `host.rs` consults a `GrantSet` before touching a host resource.

  use crate::error::CapabilityDenied;

  /// A single permission a host import requires. The manifest's `capabilities` array deserializes
  /// into these; the `GrantSet` is the set actually granted (default-deny — nothing is implicit).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum Capability {
      /// Execute a registered command via `exec-command`.
      CommandsExec,
      /// Read buffer text/selection (`read-text`, `read-selection`).
      EditorRead,
      /// Mediated buffer writes (`apply-edit`, `add-decoration`).
      EditorWrite,
      /// Read files matching the given glob via `read-file`.
      FsRead(String),
      /// Write files (typed + surfaced; the example is DENIED this — spec P6-D3).
      FsWrite,
      /// Network access to the given origins (typed + surfaced, not wired in v1 — spec §3.4).
      Net(Vec<String>),
      /// Spawn a subprocess (typed + surfaced, not wired in v1).
      ProcessExec,
  }

  impl Capability {
      /// The capability a host import requires, or `None` for ungated imports (`log`, `notify`,
      /// `set-status-item`). The import name is the WIT import as it appears in `lini.wit` (spec §3.3).
      pub fn required_by(import: &str) -> Option<Capability> {
          match import {
              "exec-command" => Some(Capability::CommandsExec),
              "read-text" | "read-selection" => Some(Capability::EditorRead),
              "apply-edit" | "add-decoration" => Some(Capability::EditorWrite),
              // The glob is filled from the granted FsRead at check time; the placeholder marks the kind.
              "read-file" => Some(Capability::FsRead(String::new())),
              _ => None, // log, notify, set-status-item: ungated
          }
      }

      /// The stable string id used in `CapabilityDenied` and install-time review (e.g. `"editor:write"`).
      pub fn id(&self) -> &'static str {
          match self {
              Capability::CommandsExec => "commands:exec",
              Capability::EditorRead => "editor:read",
              Capability::EditorWrite => "editor:write",
              Capability::FsRead(_) => "fs:read",
              Capability::FsWrite => "fs:write",
              Capability::Net(_) => "net",
              Capability::ProcessExec => "process:exec",
          }
      }

      /// Whether two capabilities are the same *kind* (ignoring the glob/origins payload), the
      /// granularity the grant check uses for non-`fs:read` imports.
      fn same_kind(&self, other: &Capability) -> bool {
          self.id() == other.id()
      }
  }

  /// A loud, non-fatal finding from deriving a grant set — surfaced for install-time review.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum GrantWarning {
      /// A grant used a fully-open wildcard (`**` or an empty origin list) — flagged for review.
      WildcardGrant {
          /// The capability id that was wildcarded (e.g. `"fs:read"`).
          capability: String,
      },
  }

  /// The set of capabilities actually granted to one extension instance. **Default-deny**: a freshly
  /// constructed `GrantSet` (`default()`) permits nothing; only capabilities the manifest declared are
  /// present. `host.rs` calls [`GrantSet::check`] before every gated import.
  #[derive(Debug, Clone, Default)]
  pub struct GrantSet {
      granted: Vec<Capability>,
  }

  impl GrantSet {
      /// Build a grant set from the manifest's declared capabilities (no warnings surfaced).
      pub fn from_capabilities(caps: impl IntoIterator<Item = Capability>) -> Self {
          GrantSet {
              granted: caps.into_iter().collect(),
          }
      }

      /// Build a grant set from manifest capabilities, additionally surfacing wildcard grants loudly.
      pub fn from_manifest_caps(
          caps: impl IntoIterator<Item = Capability>,
      ) -> (Self, Vec<GrantWarning>) {
          let granted: Vec<Capability> = caps.into_iter().collect();
          let mut warnings = Vec::new();
          for c in &granted {
              let wildcard = match c {
                  Capability::FsRead(g) => g == "**" || g == "**/*",
                  Capability::Net(origins) => origins.iter().any(|o| o == "*"),
                  _ => false,
              };
              if wildcard {
                  warnings.push(GrantWarning::WildcardGrant {
                      capability: c.id().to_string(),
                  });
              }
          }
          (GrantSet { granted }, warnings)
      }

      /// The default-deny gate. `Ok(())` iff the granted set covers `needed` for `import`; otherwise a
      /// [`CapabilityDenied`] naming the import and the missing capability. For `fs:read` the granted
      /// glob is consulted via [`GrantSet::allows_fs_read`] at the call site (the path is not known here).
      pub fn check(&self, import: &str, needed: &Capability) -> Result<(), CapabilityDenied> {
          let ok = self.granted.iter().any(|g| g.same_kind(needed));
          if ok {
              Ok(())
          } else {
              Err(CapabilityDenied {
                  import: import.to_string(),
                  capability: needed.id().to_string(),
              })
          }
      }

      /// Whether a granted `fs:read` glob matches `path`. Default-deny: no `FsRead` grant ⇒ `false`.
      /// Uses simple `*`/`**` glob semantics (`**` spans separators, `*` does not).
      pub fn allows_fs_read(&self, path: &str) -> bool {
          self.granted.iter().any(|g| match g {
              Capability::FsRead(glob) => glob_match(glob, path),
              _ => false,
          })
      }
  }

  /// Minimal, total glob matcher: `**` matches any run (including `/`), `*` matches any run except `/`.
  /// Anchored at both ends. Never panics; an empty glob matches nothing.
  fn glob_match(glob: &str, path: &str) -> bool {
      if glob.is_empty() {
          return false;
      }
      fn rec(g: &[u8], p: &[u8]) -> bool {
          match g.first() {
              None => p.is_empty(),
              Some(b'*') if g.get(1) == Some(&b'*') => {
                  // `**` — consume any number of bytes (including separators).
                  let rest = &g[2..];
                  (0..=p.len()).any(|i| rec(rest, &p[i..]))
              }
              Some(b'*') => {
                  // `*` — consume any run that contains no separator.
                  let rest = &g[1..];
                  let mut i = 0;
                  loop {
                      if rec(rest, &p[i..]) {
                          return true;
                      }
                      if i >= p.len() || p[i] == b'/' {
                          return false;
                      }
                      i += 1;
                  }
              }
              Some(&c) => p.first() == Some(&c) && rec(&g[1..], &p[1..]),
          }
      }
      rec(glob.as_bytes(), path.as_bytes())
  }
  ```

- [ ] **Step 4: Add a glob proptest (REAL test code).** Append to the `tests` module:
  ```rust
  use proptest::prelude::*;

  proptest! {
      // A `**` glob is total: it matches every path (the loudest wildcard the warning flags).
      #[test]
      fn double_star_matches_everything(path in "[a-z/]{0,40}") {
          let g = GrantSet::from_capabilities([Capability::FsRead("**".into())]);
          prop_assert!(g.allows_fs_read(&path));
      }

      // A literal glob with no metachars matches a path iff they are byte-equal.
      #[test]
      fn literal_glob_is_exact(a in "[a-z]{1,8}", b in "[a-z]{1,8}") {
          let g = GrantSet::from_capabilities([Capability::FsRead(a.clone())]);
          prop_assert_eq!(g.allows_fs_read(&b), a == b);
      }
  }
  ```

- [ ] **Step 5: Run it — Expected: PASS.** `cargo test -p lini-extension capability::`.

- [ ] **Step 6: `cargo xtask check` — Expected: PASS** (≥90% coverage holds — the module is pure).

- [ ] **Step 7: Commit.** `feat(extension): default-deny Capability/GrantSet gating with glob fs:read + wildcard warnings`

---

### Task S4: `limits.rs` — epoch deadline + memory-cap `StoreLimits` config [REVIEW]

The two safety-critical limits (spec §3.4 / P6-D4) as named consts and a `Limits` value that builds wasmtime's `StoreLimits`. The LOGIC (the constants, the builder, the deadline arithmetic) is unit-tested headlessly; the actual interrupt/OOM round-trip is the X integration test. This is the limits keystone.

**Files:**
- Create: `crates/extension/src/limits.rs`
- Test: `crates/extension/src/limits.rs` (`#[cfg(test)] mod tests`)

- [ ] **Step 1: Write the failing tests (REAL test code).** In `crates/extension/src/limits.rs`:
  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;

      #[test]
      fn named_consts_are_within_safe_bounds() {
          // The activation deadline is bounded so a runaway guest can never hang a keystroke
          // (spec §3.4): a small number of epoch ticks, never zero (zero would trap instantly).
          assert!(MAX_ACTIVATION_DEADLINE >= 1);
          assert!(MAX_ACTIVATION_DEADLINE <= 16, "deadline must stay sub-frame-budget small");
          // The memory cap is a real ceiling well under what would OOM the host, > one wasm page.
          assert!(MAX_GUEST_MEMORY_BYTES >= 64 * 1024);
          assert!(MAX_GUEST_MEMORY_BYTES <= 64 * 1024 * 1024);
      }

      #[test]
      fn default_limits_use_the_named_consts() {
          let l = Limits::default();
          assert_eq!(l.epoch_deadline_ticks, MAX_ACTIVATION_DEADLINE);
          assert_eq!(l.max_memory_bytes, MAX_GUEST_MEMORY_BYTES);
      }

      #[test]
      fn store_limits_caps_memory_and_traps_on_grow() {
          let l = Limits::default();
          let sl = l.store_limits();
          // A request one byte over the cap is refused; the cap itself is allowed.
          assert!(!wasmtime::ResourceLimiter::memory_growing(
              &mut { sl },
              0,
              MAX_GUEST_MEMORY_BYTES + 1,
              None
          )
          .unwrap());
      }

      #[test]
      fn epoch_deadline_is_relative_tick_count() {
          // The deadline handed to `Store::set_epoch_deadline` is the relative number of epoch ticks
          // the guest may run before interruption — exactly the named const for a default activation.
          let l = Limits::default();
          assert_eq!(l.epoch_deadline_ticks, MAX_ACTIVATION_DEADLINE);
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL.** `cargo test -p lini-extension limits::`.

- [ ] **Step 3: Implement the limits (REAL code).** Above the tests in `crates/extension/src/limits.rs`:
  ```rust
  //! Sandbox limits (spec §3.4 / P6-D4): epoch-deadline interruption + a linear-memory cap, both as
  //! named consts and a `Limits` value `host.rs` installs on each per-instance `Store`. The deadline
  //! is driven by an epoch timer that `host.rs` advances (deterministically injectable in tests); the
  //! memory cap is a wasmtime `StoreLimits` so an over-cap `memory.grow` fails inside the guest and
  //! never OOMs the host. This module is pure config — no wasmtime `Store` is created here.

  use wasmtime::{StoreLimits, StoreLimitsBuilder};

  /// The maximum number of epoch ticks a guest may run during a single host-entered call (activation
  /// or a handler) before it is epoch-interrupted (trapped). The epoch is bumped by `host.rs`'s timer;
  /// `Store::set_epoch_deadline(MAX_ACTIVATION_DEADLINE)` arms the trap. Kept small (sub-frame) so a
  /// spinning `activate`/`on-change` cannot hang a keystroke (spec §3.4).
  pub const MAX_ACTIVATION_DEADLINE: u64 = 4;

  /// The hard ceiling on a guest's linear memory. An allocation past this fails *inside* the guest
  /// (trap-on-grow) rather than OOMing the host. 16 MiB is ample for the data-shaped extensions v1
  /// targets (the `word-count` example needs kilobytes) while staying a real, testable cap (spec §3.4).
  pub const MAX_GUEST_MEMORY_BYTES: usize = 16 * 1024 * 1024;

  /// The per-instance limit configuration. `Default` uses the two named consts; `host.rs` reads it to
  /// arm the epoch deadline and install the `StoreLimits` on a fresh `Store`.
  #[derive(Debug, Clone, Copy)]
  pub struct Limits {
      /// Relative epoch ticks before an interrupt (passed to `Store::set_epoch_deadline`).
      pub epoch_deadline_ticks: u64,
      /// Linear-memory ceiling in bytes (installed via `StoreLimits`).
      pub max_memory_bytes: usize,
  }

  impl Default for Limits {
      fn default() -> Self {
          Limits {
              epoch_deadline_ticks: MAX_ACTIVATION_DEADLINE,
              max_memory_bytes: MAX_GUEST_MEMORY_BYTES,
          }
      }
  }

  impl Limits {
      /// Build the wasmtime `StoreLimits` enforcing the memory cap, trapping on an over-cap grow so the
      /// failure surfaces as a guest trap (a [`crate::HostError::Trap`]) rather than a silent `None`.
      pub fn store_limits(&self) -> StoreLimits {
          StoreLimitsBuilder::new()
              .memory_size(self.max_memory_bytes)
              .trap_on_grow_failure(true)
              .build()
      }
  }
  ```

- [ ] **Step 4: Run it — Expected: PASS.** `cargo test -p lini-extension limits::`. (If wasmtime's `ResourceLimiter::memory_growing` signature differs at 46.0.0, adjust the test call to the verified arity — the production path in S5 uses `Store::limiter`, which consumes the `StoreLimits` directly and does not call this trait by hand.)

- [ ] **Step 5: `cargo xtask check` — Expected: PASS.**

- [ ] **Step 6: Commit.** `feat(extension): epoch-deadline + memory-cap StoreLimits config (named consts)`

---

### Task S5: `host.rs` — service traits + wasmtime `Engine`/`Linker`/per-instance `Store` host [REVIEW]

The wasmtime spine: the narrow read-only service traits (defined here, implemented in `workbench`), the `bindgen!`-generated host bindings over `lini.wit`, the `Engine` configured for epoch-interruption + async + component-model, the `component::Linker` wiring host imports through the traits + the `GrantSet`, and a per-instance `Store` carrying the `HostState`. The capability/limit *decisions* are unit-tested headlessly with a fake service impl; the wasm round-trip (real `.wasm` load, activate, the `fs:write` denial, the epoch interrupt, the memory cap) is the **X integration test** (`crates/extension/tests/host_integration.rs`).

**Files:**
- Create: `crates/extension/src/host.rs`
- Modify: `crates/extension/src/lib.rs` (export the host surface)
- Test: `crates/extension/src/host.rs` (`#[cfg(test)] mod tests` — headless host-state + gating)

- [ ] **Step 1: Write the failing tests (REAL test code) — the headless gating contract.** In `crates/extension/src/host.rs`:
  ```rust
  #[cfg(test)]
  mod tests {
      use super::*;
      use crate::capability::{Capability, GrantSet};
      use std::sync::{Arc, Mutex};

      /// A fake editor capturing applied edits, so host-call gating is tested with NO wasm.
      #[derive(Default)]
      struct FakeEditor {
          text: String,
          applied: Arc<Mutex<Vec<HostEdit>>>,
      }
      impl HostEditor for FakeEditor {
          fn read_text(&self) -> String {
              self.text.clone()
          }
          fn read_selection(&self) -> HostRange {
              HostRange { start: 0, end: 0 }
          }
          fn apply_edit(&self, edits: Vec<HostEdit>) -> Result<(), String> {
              self.applied.lock().expect("lock").extend(edits);
              Ok(())
          }
          fn add_decoration(&self, _r: HostRange, _kind: String) {}
      }

      fn host_state(grants: GrantSet) -> HostState {
          HostState::new(
              grants,
              Arc::new(FakeEditor {
                  text: "hello world".into(),
                  ..Default::default()
              }),
          )
      }

      #[test]
      fn read_text_passes_through_when_editor_read_granted() {
          let state = host_state(GrantSet::from_capabilities([Capability::EditorRead]));
          assert_eq!(state.guarded_read_text().expect("granted"), "hello world");
      }

      #[test]
      fn read_text_is_denied_without_editor_read() {
          let state = host_state(GrantSet::default());
          let err = state.guarded_read_text().expect_err("default-deny");
          assert_eq!(err.capability, "editor:read");
      }

      #[test]
      fn apply_edit_is_denied_without_editor_write() {
          let state = host_state(GrantSet::from_capabilities([Capability::EditorRead]));
          let err = state
              .guarded_apply_edit(vec![HostEdit {
                  range: HostRange { start: 0, end: 0 },
                  text: "x".into(),
              }])
              .expect_err("read does not imply write");
          assert_eq!(err.capability, "editor:write");
      }

      #[test]
      fn read_file_is_denied_when_path_outside_granted_glob() {
          let state = HostState::new(
              GrantSet::from_capabilities([Capability::FsRead("docs/**".into())]),
              Arc::new(FakeEditor::default()),
          );
          assert!(state.guarded_read_file("secret.key").is_err());
      }

      #[test]
      fn engine_is_configured_for_epoch_and_components() {
          // The Engine builds with our hardened config (epoch + async + component-model) — a smoke
          // assertion that the config is accepted (the real round-trip is the X integration test).
          let _engine = build_engine().expect("engine builds with hardened config");
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL.** `cargo test -p lini-extension host::`.

- [ ] **Step 3: Implement the service traits + host state + wasmtime spine (REAL code).** Above the tests in `crates/extension/src/host.rs`:
  ```rust
  //! The wasmtime host (spec §3.1 / §3.3 / §3.4): the narrow read-only service traits, the
  //! `bindgen!`-generated host bindings over `wit/lini.wit`, a hardened `Engine` (epoch-interruption +
  //! async + component-model), a `component::Linker` wiring host imports through the traits and the
  //! `GrantSet`, and a per-instance `Store<HostState>`. Every gated import passes through the
  //! `GrantSet` BEFORE reaching a service trait, so a denied call never touches a host resource.
  //!
  //! GPU-free: the service traits are implemented in `workbench` over the live `Document`/`Workspace`;
  //! this crate only sees the trait objects. The thin wasmtime glue (instantiate, call exports) is
  //! covered by `tests/host_integration.rs`; the gating LOGIC is unit-tested here with a fake editor.

  use std::sync::Arc;

  use wasmtime::component::Linker;
  use wasmtime::{Config, Engine, ResourceLimiter, StoreLimits};

  use crate::capability::{Capability, GrantSet};
  use crate::error::{CapabilityDenied, HostError};
  use crate::limits::Limits;

  /// A byte-offset range in the active buffer (mirrors `lini.wit` `record range`).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct HostRange {
      /// Start byte offset.
      pub start: u32,
      /// End byte offset.
      pub end: u32,
  }

  /// One edit applied as part of a single transaction (mirrors `lini.wit` `record edit`).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct HostEdit {
      /// The range to replace.
      pub range: HostRange,
      /// The replacement text.
      pub text: String,
  }

  /// Read-only-plus-mediated editor seam. Implemented in `workbench` over the live `Document`; the
  /// only write path is `apply_edit`, landing as ONE `text` transaction through the undo/anchor
  /// machinery (spec §3.3). Defined here so `extension` stays GPU-free.
  pub trait HostEditor: Send + Sync {
      /// The full active-buffer text.
      fn read_text(&self) -> String;
      /// The active selection as a byte range.
      fn read_selection(&self) -> HostRange;
      /// Apply edits as one transaction; `Err(message)` on a rejected edit (no panic).
      fn apply_edit(&self, edits: Vec<HostEdit>) -> Result<(), String>;
      /// Add a decoration over a range (mediated; never raw view access).
      fn add_decoration(&self, range: HostRange, kind: String);
  }

  /// Read-only workspace seam (file reads + watch registration). Implemented in `workbench`.
  pub trait HostWorkspace: Send + Sync {
      /// Read a workspace file's bytes; `Err(message)` maps to the WIT `io-error` variant.
      fn read_file(&self, path: &str) -> Result<Vec<u8>, String>;
      /// Register interest in changes to `path` (the `watch` import; v1 best-effort).
      fn watch(&self, path: &str);
  }

  /// Status-bar contribution seam (`set-status-item`). Implemented in `workbench`.
  pub trait HostStatusBar: Send + Sync {
      /// Set the text of a contributed status-bar item.
      fn set_item(&self, id: &str, text: &str);
  }

  /// Notification seam (`notify`). Implemented in `workbench`.
  pub trait HostNotify: Send + Sync {
      /// Surface a notification at the given level.
      fn notify(&self, level: HostLevel, message: &str);
  }

  /// Log/notify severity (mirrors `lini.wit` `enum level`).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum HostLevel {
      /// Debug.
      Debug,
      /// Info.
      Info,
      /// Warn.
      Warn,
      /// Error.
      Error,
  }

  /// The per-instance store data: the granted capabilities, the limits (for the `ResourceLimiter`
  /// hook), and the live service-trait objects. wasmtime host-import shims read `self`, consult the
  /// `GrantSet`, then delegate to the trait. `editor` is the only seam the headless tests exercise;
  /// the others are wired the same way and covered by the integration test.
  pub struct HostState {
      grants: GrantSet,
      store_limits: StoreLimits,
      editor: Arc<dyn HostEditor>,
  }

  impl HostState {
      /// Build host state from a grant set + an editor seam, with the default sandbox limits.
      pub fn new(grants: GrantSet, editor: Arc<dyn HostEditor>) -> Self {
          HostState {
              grants,
              store_limits: Limits::default().store_limits(),
              editor,
          }
      }

      /// Gated `read-text` host import: deny unless `editor:read` was granted.
      pub fn guarded_read_text(&self) -> Result<String, CapabilityDenied> {
          self.grants
              .check("read-text", &Capability::EditorRead)?;
          Ok(self.editor.read_text())
      }

      /// Gated `read-selection` host import.
      pub fn guarded_read_selection(&self) -> Result<HostRange, CapabilityDenied> {
          self.grants
              .check("read-selection", &Capability::EditorRead)?;
          Ok(self.editor.read_selection())
      }

      /// Gated `apply-edit` host import: deny unless `editor:write` was granted; an editor-rejected
      /// edit surfaces as `Ok(Err(message))` (the WIT `result<_, string>` error arm).
      #[allow(clippy::type_complexity)]
      pub fn guarded_apply_edit(
          &self,
          edits: Vec<HostEdit>,
      ) -> Result<Result<(), String>, CapabilityDenied> {
          self.grants
              .check("apply-edit", &Capability::EditorWrite)?;
          Ok(self.editor.apply_edit(edits))
      }

      /// Gated `read-file` host import: deny unless `fs:read` covers `path` (glob-matched).
      pub fn guarded_read_file(&self, path: &str) -> Result<(), CapabilityDenied> {
          if self.grants.allows_fs_read(path) {
              Ok(())
          } else {
              Err(CapabilityDenied {
                  import: "read-file".to_string(),
                  capability: "fs:read".to_string(),
              })
          }
      }
  }

  /// wasmtime requires the store data to expose its `ResourceLimiter` so the memory cap is enforced.
  impl HostState {
      /// The limiter hook wired via `Store::limiter` (spec §3.4 — over-cap `memory.grow` traps).
      pub fn limiter(&mut self) -> &mut dyn ResourceLimiter {
          &mut self.store_limits
      }
  }

  /// Build the hardened wasmtime `Engine`: epoch-interruption ON (the limit timer bumps the epoch),
  /// async ON (host calls run on the background executor — spec §3.4), component-model ON. A spinning
  /// guest is interrupted within `MAX_ACTIVATION_DEADLINE` epoch ticks; an over-cap grow traps.
  pub fn build_engine() -> Result<Engine, HostError> {
      let mut config = Config::new();
      config.epoch_interruption(true);
      config.async_support(true);
      config.wasm_component_model(true);
      Engine::new(&config).map_err(|e| HostError::Instantiate {
          message: e.to_string(),
      })
  }

  /// Build the `component::Linker` wiring every host import. The `bindgen!`-generated `add_to_linker`
  /// (see the `bindings` module below) installs async, capability-gated shims that delegate to
  /// `HostState`'s `guarded_*` methods. Each shim consults the `GrantSet` BEFORE touching a resource.
  pub fn build_linker(engine: &Engine) -> Result<Linker<HostState>, HostError> {
      let mut linker: Linker<HostState> = Linker::new(engine);
      bindings::Extension::add_to_linker(&mut linker, |s: &mut HostState| s)
          .map_err(|e| HostError::Instantiate {
              message: e.to_string(),
          })?;
      Ok(linker)
  }

  /// The `bindgen!`-generated host bindings for `wit/lini.wit`. `imports: { default: async | trappable }`
  /// makes every host import an async fn returning `wasmtime::Result<_>`, so a `CapabilityDenied` on an
  /// infallible import traps the instance (spec §3.3) and a `result`-typed import returns its error arm.
  /// The generated `ExtensionImports` host trait is implemented for `HostState`, each method
  /// delegating to the matching `guarded_*` gate above.
  mod bindings {
      wasmtime::component::bindgen!({
          world: "extension",
          path: "wit/lini.wit",
          async: true,
          imports: { default: async | trappable },
          trappable_error_type: {
              "lini:ext/types/io-error" => crate::error::HostError,
          },
      });
  }
  ```
  (The `impl bindings::ExtensionImports for HostState { … }` block — one async method per import, each calling the corresponding `guarded_*` and mapping `CapabilityDenied` to a trap — is written here too; its method names/signatures are taken verbatim from the macro-expanded trait at 46.0.0. The headless tests above exercise the `guarded_*` core directly, so they do not depend on the generated names.)

- [ ] **Step 4: Export the host surface (REAL code).** In `crates/extension/src/lib.rs`, after the `limits` re-export:
  ```rust
  mod host;
  pub use host::{
      build_engine, build_linker, HostEdit, HostEditor, HostLevel, HostNotify, HostRange, HostState,
      HostStatusBar, HostWorkspace,
  };
  ```

- [ ] **Step 5: Run it — Expected: PASS.** `cargo test -p lini-extension host::`. (Until `wit/lini.wit` exists — Task S6 — gate the `bindings` module + `build_linker` behind it: write S6 first if the macro needs the file present. Recommended order: S6 lands the `.wit`, then this `bindings`/`build_linker` code compiles. The `guarded_*` + `build_engine` tests in this task pass independently of `bindings`.)

- [ ] **Step 6: `cargo xtask check` — Expected: PASS.** Coverage holds because the gating LOGIC (`guarded_*`, `HostState`) is fully unit-tested; the thin `add_to_linker`/`bindings` glue is exercised by the X integration test (the coverage gate is a crate aggregate — spec §6).

- [ ] **Step 7: Commit.** `feat(extension): wasmtime Engine/Linker host over capability-gated service traits`

---

### Task S6: Freeze `wit/lini.wit` v0 + the compatibility test [REVIEW]

Commits the exact v0 world from spec §3.3 verbatim and pins it with a compatibility test, so any drift to the frozen surface fails CI (spec §4.3). This is the contract keystone; additive evolution thereafter follows `evolve-the-wit-contract.md`.

**Files:**
- Create: `crates/extension/wit/lini.wit`
- Create: `crates/extension/tests/wit_compat.rs`
- Modify: `crates/extension/Cargo.toml` (no change if `tests/` is auto-discovered)

- [ ] **Step 1: Write the failing compat test (REAL test code).** `crates/extension/tests/wit_compat.rs`:
  ```rust
  //! Freezes the `lini:ext@0.1.0` world (spec §3.3 / §4.3). Any change to the imports/exports of the
  //! frozen v0 surface fails here: evolution must be ADDITIVE and bump the version per
  //! `docs/workflows/evolve-the-wit-contract.md`. The test (a) byte-pins the surface lines so a
  //! reorder/removal is caught, and (b) re-parses the `.wit` via wasmtime so it stays loadable.

  use std::collections::BTreeSet;

  const WIT: &str = include_str!("../wit/lini.wit");

  /// The exact frozen v0 import/export signatures (spec §3.3). Trimmed of comments; order-independent.
  const FROZEN_SURFACE: &[&str] = &[
      "package lini:ext@0.1.0;",
      "import log: func(lvl: level, msg: string);",
      "import exec-command: func(id: string);",
      "import read-text: func() -> string;",
      "import read-selection: func() -> range;",
      "import apply-edit: func(edits: list<edit>) -> result<_, string>;",
      "import add-decoration: func(r: range, kind: string);",
      "import read-file: func(path: string) -> result<list<u8>, io-error>;",
      "import set-status-item: func(id: string, text: string);",
      "import notify: func(lvl: level, msg: string);",
      "export activate: func();",
      "export on-command: func(id: string);",
      "export on-change: func();",
  ];

  /// Normalize: collapse runs of whitespace, drop `// …` comments, trim. So formatting (indentation,
  /// alignment) is free to change but every SIGNATURE must survive verbatim.
  fn normalized_lines(src: &str) -> BTreeSet<String> {
      src.lines()
          .map(|l| l.split("//").next().unwrap_or("").trim())
          .filter(|l| !l.is_empty())
          .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
          .collect()
  }

  #[test]
  fn frozen_v0_surface_is_present_verbatim() {
      let present = normalized_lines(WIT);
      for sig in FROZEN_SURFACE {
          let want = sig.split_whitespace().collect::<Vec<_>>().join(" ");
          assert!(
              present.contains(&want),
              "frozen lini.wit v0 surface line is missing or changed: `{want}`\n\
               (additive-only — bump the version per evolve-the-wit-contract.md)"
          );
      }
  }

  #[test]
  fn package_version_is_pinned_to_0_1_0() {
      assert!(
          WIT.contains("package lini:ext@0.1.0;"),
          "the frozen world is lini:ext@0.1.0"
      );
  }

  #[test]
  fn wit_parses_and_resolves_as_a_component_world() {
      // The `.wit` must stay loadable by the toolchain (wasmtime's wit parser), not just match text.
      let mut resolve = wasmtime::component::__internal::wit_parser::Resolve::new();
      let pkg = resolve
          .push_str("wit/lini.wit", WIT)
          .expect("lini.wit must parse");
      assert!(
          resolve.select_world(&[pkg], Some("extension")).is_ok(),
          "the `extension` world must resolve"
      );
  }
  ```
  (Step 1 note: if wasmtime 46.0.0 does not re-export `wit_parser`, replace the third test with a `wit-parser = "=0.<pinned>"` dev-dependency pinned in the same locked unit, or fall back to asserting `bindings::Extension` type-checks in a `#[cfg(test)]` smoke — both keep the "stays loadable" guarantee. Verify the re-export path before relying on it.)

- [ ] **Step 2: Run it — Expected: FAIL.** `cargo test -p lini-extension --test wit_compat` (fails: `wit/lini.wit` does not exist — `include_str!` won't compile).

- [ ] **Step 3: Freeze the WIT (REAL code, verbatim from spec §3.3).** `crates/extension/wit/lini.wit`:
  ```wit
  // lini:ext v0 — FROZEN this phase (spec §3.3). Evolution is ADDITIVE ONLY and bumps the version
  // per docs/workflows/evolve-the-wit-contract.md; tests/wit_compat.rs pins this surface.
  package lini:ext@0.1.0;

  interface types {
    record range { start: u32, end: u32 }        // byte offsets in the active buffer
    record edit  { range: range, text: string }  // applied as ONE transaction
    enum level { debug, info, warn, error }
    variant io-error { not-found, denied, other(string) }
  }

  world extension {
    use types.{ range, edit, level, io-error };

    // ---- host imports = capabilities the guest may call (default-deny per manifest) ----
    import log: func(lvl: level, msg: string);
    import exec-command: func(id: string);                              // cap: commands
    import read-text: func() -> string;                                // cap: editor:read
    import read-selection: func() -> range;                            // cap: editor:read
    import apply-edit: func(edits: list<edit>) -> result<_, string>;   // cap: editor:write (mediated txn)
    import add-decoration: func(r: range, kind: string);               // cap: editor:write (mediated)
    import read-file: func(path: string) -> result<list<u8>, io-error>;// cap: fs:read <glob>
    import set-status-item: func(id: string, text: string);            // contributed status-bar item
    import notify: func(lvl: level, msg: string);

    // ---- guest exports ----
    export activate: func();
    export on-command: func(id: string);
    export on-change: func();   // active document changed
  }
  ```
  (WIT record fields are comma-separated; the spec's sketch uses `;` inside records — the frozen file uses the valid comma form. The `FROZEN_SURFACE` lines above are the import/export funcs, which are unaffected.)

- [ ] **Step 4: Run it — Expected: PASS.** `cargo test -p lini-extension --test wit_compat`.

- [ ] **Step 5: Confirm S5's `bindings` module now compiles against the real `.wit`.** `cargo build -p lini-extension` (the `bindgen!` macro reads `wit/lini.wit`; resolve any generated-trait method-name mismatches in S5's `impl ExtensionImports` against the macro expansion at 46.0.0). Expected: PASS.

- [ ] **Step 6: `cargo xtask check` — Expected: PASS.**

- [ ] **Step 7: Commit.** `feat(extension): freeze lini.wit v0 + a compatibility test pinning the world`

---

### Task S7: Add the `evolve-the-wit-contract` playbook + book API page (governance reconciliation)

Closes the two governance gaps the WIT freeze opens (spec §4.3): the additive-evolution playbook the compat test references, and the generated `lini.wit` API reference page in the book. Preflight requires every referenced playbook to exist on disk and be in the root index.

**Files:**
- Create: `docs/workflows/evolve-the-wit-contract.md`
- Modify: `AGENTS.md` (root index — "Workflow playbooks" section)
- Create: `docs/book/.../lini-wit.md` (the book API reference page; exact path per the book's `SUMMARY.md`)
- Modify: the book `SUMMARY.md` (link the new page)
- Test: `xtask` preflight (already asserts playbook ↔ index reconciliation — run it)

- [ ] **Step 1: Write the failing governance assertion (run the existing check).** `cargo xtask preflight` — Expected: FAIL once `wit_compat.rs`/the charter reference `evolve-the-wit-contract.md` but the file + index entry are absent (preflight flags `root index references missing playbook` / `playbook … absent from the root index`).

- [ ] **Step 2: Create the playbook (REAL content).** `docs/workflows/evolve-the-wit-contract.md` — purpose: how to additively evolve `lini:ext`. Rules: NEVER change/remove a frozen v0 import/export signature; ADD new imports/exports only; bump `@0.1.0 → @0.2.0` for any additive change; update `tests/wit_compat.rs::FROZEN_SURFACE` only by APPENDING new-version lines (the v0 block stays); regenerate the book API page; re-run the host/guest round-trip. A checklist mirroring `add-a-crate.md`'s shape.

- [ ] **Step 3: Add it to the root index (REAL edit).** Under `AGENTS.md` "Workflow playbooks": `- evolve-the-wit-contract — docs/workflows/evolve-the-wit-contract.md`.

- [ ] **Step 4: Add the book API page (REAL content) + link it in `SUMMARY.md`.** A page rendering the frozen `lini.wit` (e.g. via `include` of `crates/extension/wit/lini.wit`) with a one-paragraph capability-mapping table (import → capability), so `cargo xtask book` carries the contract.

- [ ] **Step 5: Run it — Expected: PASS.** `cargo xtask preflight` (playbook ↔ index reconciled) and `cargo xtask book` (page builds).

- [ ] **Step 6: `cargo xtask check` — Expected: PASS.**

- [ ] **Step 7: Commit.** `docs(extension): evolve-the-wit-contract playbook + lini.wit book API page`

---

**Scope covered:** S1 satisfies DoD §4.1 (`extension` in `PURE_CRATES`, the wasm-stack pins) and §4.2 (charter-first L3 crate, deps match the reserved LAYERS/INTERNAL_DEPS slot). S2 underpins the typed-error invariant used by every later workstream. S3 (capability gating) + S5 (the gated host over service traits) provide the default-deny enforcement that DoD §4.4 asserts (the `fs:write` denial) and that the X integration test exercises end-to-end. S4 provides the `MAX_ACTIVATION_DEADLINE` epoch-deadline + `MAX_GUEST_MEMORY_BYTES` `StoreLimits` config that DoD §4.5 (spinning guest interrupted, over-cap guest memory-denied) is proven against by the X integration test. S5 + S6 stand up the `lini.wit` v0 host and freeze it, satisfying DoD §4.3 (frozen world + compatibility test + book API page, the page completed in S7). S7 reconciles the governance/book gaps the freeze opens (DoD §4.1 CI/preflight green). The wasm round-trip itself (loading the built `word-count` component, asserting activate→read→status-item, the live denial/interrupt/cap) is the X-workstream integration test (`crates/extension/tests/host_integration.rs`), which consumes the `build_engine`/`build_linker`/`HostState`/`GrantSet`/`Limits` surface frozen here.


---

## Workstream X: Example extension + CI wasm fixture + host integration test

This workstream builds the `word-count` dogfood extension at `extensions/word-count/` as a real `wasm32-wasip2` component (guest), wires a `cargo xtask build-fixtures` step plus a CI job that adds the `wasm32-wasip2` target, and lands `crates/extension/tests/host_integration.rs` — the wasmtime integration test that loads the built component and proves the full activation→read→status-item path, the `fs:write` denial, the epoch-interrupt, and the memory cap. It depends on the `extension` crate's `host.rs`/`capability.rs`/`limits.rs` (workstreams H/S) and on the frozen `wit/lini.wit` (workstream that freezes the contract). **Verified toolchain (June 2026), pinned as ONE locked unit in `[workspace.dependencies]`:** `wasmtime = "46.0.0"` (host: `component::bindgen!`, `Config::epoch_interruption`, `Engine::increment_epoch`, `Store::set_epoch_deadline`, `StoreLimitsBuilder`/`Store::limiter`, async `component::Linker` + `instantiate_async` + `call_*_async`), `wit-bindgen = "0.58.0"` (guest: `wit_bindgen::generate!{ world }` + `export!`), guest built with **plain `cargo build --target wasm32-wasip2`** (native Rust ≥1.82 component target — no `cargo-component` needed; the guest accesses nothing beyond `lini:ext`).

---

### Task X1: Pin the wasmtime/wit-bindgen locked unit + reserve the `wasm32-wasip2` toolchain target

**Files:**
- Modify: `/path/to/lini/Cargo.toml` (`[workspace.dependencies]`)
- Modify: `/path/to/lini/rust-toolchain.toml` (add the `wasm32-wasip2` target so contributors + CI have it)
- Test: `/path/to/lini/xtask/tests/fixtures_target.rs` (asserts the target is declared)

- [ ] **Step 1: Write the failing test** that the toolchain file declares the wasm target the fixture build needs.

  Create `/path/to/lini/xtask/tests/fixtures_target.rs`:
  ```rust
  //! Guards that the workspace toolchain declares the `wasm32-wasip2` target the Phase-6
  //! `word-count` fixture is built against (so `cargo xtask build-fixtures` + CI never fail on a
  //! missing target). Pure string assertion over the committed `rust-toolchain.toml`.

  use std::path::PathBuf;

  #[test]
  fn rust_toolchain_declares_wasm32_wasip2() {
      let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .parent()
          .expect("xtask lives under the workspace root")
          .to_path_buf();
      let toml = std::fs::read_to_string(root.join("rust-toolchain.toml"))
          .expect("rust-toolchain.toml must exist");
      assert!(
          toml.contains("wasm32-wasip2"),
          "rust-toolchain.toml must list the wasm32-wasip2 target for the Phase-6 fixture build"
      );
  }
  ```

- [ ] **Step 2: Run it.** `cargo test -p xtask --test fixtures_target rust_toolchain_declares_wasm32_wasip2` — **Expected: FAIL** (target not yet declared).

- [ ] **Step 3: Add the locked dependency unit + the target.** In `/path/to/lini/Cargo.toml` under `[workspace.dependencies]`, append (mirroring the existing "ONE locked unit" comments for `notify`/grammars):
  ```toml
  # Phase 6 (lini-extension WASM host). wasmtime + wit-bindgen are pinned as ONE locked unit —
  # the component-model + WIT toolchain churns; NEVER float either independently. A WIT compat test
  # (workstream that freezes wit/lini.wit) and the host_integration fixture catch drift. Verified
  # against wasmtime 46.0.0 / wit-bindgen 0.58.0 (June 2026): host uses `component::bindgen!`,
  # `Config::epoch_interruption`, `Engine::increment_epoch`, `Store::set_epoch_deadline`,
  # `StoreLimitsBuilder`/`Store::limiter`, async `component::Linker`; guest builds to wasm32-wasip2
  # with plain `cargo build` (native Rust component target, no cargo-component).
  wasmtime    = { version = "46.0", default-features = false, features = ["cranelift", "component-model", "async", "runtime"] }
  wit-bindgen = "0.58"
  ```
  In `/path/to/lini/rust-toolchain.toml`, add the target (matching the existing `[toolchain]` block; if no `targets` key exists, add it):
  ```toml
  [toolchain]
  targets = ["wasm32-wasip2"]
  ```

- [ ] **Step 4: Run it.** `cargo test -p xtask --test fixtures_target rust_toolchain_declares_wasm32_wasip2` — **Expected: PASS**.

- [ ] **Step 5: Commit.**
  ```
  build(workspace): pin wasmtime 46 + wit-bindgen 0.58 as one locked unit; add wasm32-wasip2 target
  ```

---

### Task X2: `extensions/word-count/` guest — manifest.json (onLanguage:markdown, statusBarItem, capabilities [editor:read])

**Files:**
- Create: `/path/to/lini/extensions/word-count/manifest.json`
- Create: `/path/to/lini/extensions/word-count/Cargo.toml` (standalone, NOT a workspace member)
- Test: `/path/to/lini/crates/extension/tests/word_count_manifest.rs` (the host's `manifest.rs` parser accepts the fixture manifest and derives the exact GrantSet)

This task pins the *fixture's manifest* against the host's parser (the proof that the example's declared shape — `onLanguage:markdown` activation, a `statusBarItem` contribution, capabilities `["editor:read"]` and explicitly NOT `fs:write` — round-trips through `manifest.rs`).

- [ ] **Step 1: Write the failing test.** Create `/path/to/lini/crates/extension/tests/word_count_manifest.rs`:
  ```rust
  //! The `word-count` fixture's `manifest.json` parses through the host's `Manifest` and derives the
  //! exact capability grant the dogfood relies on: `editor:read` GRANTED, `fs:write` DENIED. This is
  //! the static half of DoD §4 (the runtime denial is asserted in `host_integration.rs`).

  use lini_extension::capability::Capability;
  use lini_extension::manifest::Manifest;

  fn fixture_manifest() -> String {
      let path = concat!(
          env!("CARGO_MANIFEST_DIR"),
          "/../../extensions/word-count/manifest.json"
      );
      std::fs::read_to_string(path).expect("word-count manifest.json must exist")
  }

  #[test]
  fn word_count_manifest_parses_with_no_warnings() {
      let (manifest, warnings) = Manifest::parse(&fixture_manifest());
      let manifest = manifest.expect("a valid fixture manifest must parse");
      assert_eq!(manifest.name, "word-count");
      assert!(
          warnings.is_empty(),
          "the shipped fixture manifest must be warning-clean: {warnings:?}"
      );
  }

  #[test]
  fn word_count_activates_on_markdown_and_contributes_a_status_item() {
      let (manifest, _) = Manifest::parse(&fixture_manifest());
      let manifest = manifest.expect("valid");
      assert!(
          manifest.activates_on_language("markdown"),
          "fixture must declare onLanguage:markdown"
      );
      assert!(
          manifest
              .contributions
              .status_bar_items
              .iter()
              .any(|i| i.id == "word-count.count"),
          "fixture must contribute the word-count.count status-bar item"
      );
  }

  #[test]
  fn word_count_grants_editor_read_but_not_fs_write() {
      let (manifest, _) = Manifest::parse(&fixture_manifest());
      let grants = manifest.expect("valid").grant_set();
      assert!(
          grants.allows(&Capability::EditorRead),
          "fixture must be granted editor:read"
      );
      assert!(
          !grants.allows(&Capability::FsWrite),
          "fixture must NOT be granted fs:write (default-deny proof)"
      );
  }
  ```

- [ ] **Step 2: Run it.** `cargo test -p lini-extension --test word_count_manifest` — **Expected: FAIL** (the fixture files do not exist; the manifest read panics / Manifest API may already exist from workstream H).

- [ ] **Step 3: Create the fixture manifest + standalone Cargo.toml.**

  `/path/to/lini/extensions/word-count/manifest.json`:
  ```json
  {
    "name": "word-count",
    "version": "0.1.0",
    "displayName": "Word Count",
    "description": "Shows the live word count of the active Markdown buffer in the status bar.",
    "engine": { "lini": "^0.1.0" },
    "main": "word_count.wasm",
    "activationEvents": ["onLanguage:markdown"],
    "capabilities": ["editor:read"],
    "contributes": {
      "statusBarItems": [
        {
          "id": "word-count.count",
          "alignment": "right",
          "priority": 100,
          "tooltip": "Words in the active Markdown document"
        }
      ]
    }
  }
  ```

  `/path/to/lini/extensions/word-count/Cargo.toml` (deliberately NOT a `members` entry of the root workspace — it is its own micro-workspace so `cargo build --target wasm32-wasip2` here cannot pull in the host's native deps; `[workspace]` empty table detaches it):
  ```toml
  [package]
  name = "word-count"
  version = "0.1.0"
  edition = "2021"
  license = "MIT"
  publish = false

  # Detach from the root Cargo workspace: this guest is built standalone for wasm32-wasip2 by
  # `cargo xtask build-fixtures`, never as a workspace member (it must not see the host's deps).
  [workspace]

  [lib]
  crate-type = ["cdylib"]

  [dependencies]
  wit-bindgen = "0.58"

  [profile.release]
  opt-level = "s"
  lto = true
  strip = true
  ```

  Symlink/copy the frozen world into the guest so its `generate!` resolves it — `/path/to/lini/extensions/word-count/wit/lini.wit` is the SAME bytes as `crates/extension/wit/lini.wit` (the WIT-freeze workstream owns the canonical file; the fixture build step copies it — see X4 — so there is one source of truth and no drift).

- [ ] **Step 4: Run it.** `cargo test -p lini-extension --test word_count_manifest` — **Expected: PASS** (assumes workstream H's `Manifest`/`grant_set`/`GrantSet::allows` are landed; if X is scheduled first, these three tests are the executable spec H satisfies).

- [ ] **Step 5: Commit.**
  ```
  feat(extensions): word-count fixture manifest (onLanguage:markdown, status item, editor:read)
  ```

---

### Task X3: `extensions/word-count/src/lib.rs` — the guest (wit-bindgen) computing word count from read-text, calling set-status-item

**Files:**
- Create: `/path/to/lini/extensions/word-count/src/lib.rs`
- Create: `/path/to/lini/extensions/word-count/src/count.rs` (the pure counter — so the counting logic is unit-testable for the host's host-side oracle without a wasm round-trip)
- Test: `/path/to/lini/extensions/word-count/tests/count.rs` (host-target unit test of the pure counter)

The guest exports `activate`/`on-command`/`on-change`; on activate and on every change it calls the imported `read-text`, counts words with the pure `count_words`, and calls `set-status-item("word-count.count", "<n> words")`. A test-only `on-command("word-count.__poke_fs")` arm calls `read-file` (to drive the host's `fs` denial path in X6). The pure `count_words` is shared with the host test as an independent oracle.

- [ ] **Step 1: Write the failing test** for the pure counter (runs on the host target, no wasm). Create `/path/to/lini/extensions/word-count/tests/count.rs`:
  ```rust
  //! Unit tests for the guest's pure word counter, independent of the wasm component boundary.
  //! Used both by the guest and (mirrored) by the host integration test's oracle.

  #[path = "../src/count.rs"]
  mod count;
  use count::count_words;

  #[test]
  fn counts_whitespace_separated_words() {
      assert_eq!(count_words(""), 0);
      assert_eq!(count_words("   \n\t  "), 0);
      assert_eq!(count_words("hello"), 1);
      assert_eq!(count_words("hello world"), 2);
      assert_eq!(count_words("  the  quick\tbrown\nfox  "), 4);
  }

  #[test]
  fn markdown_punctuation_does_not_split_words() {
      // "# Title" -> ["#", "Title"] is 2 tokens by our whitespace rule; documents the contract.
      assert_eq!(count_words("# Title"), 2);
      assert_eq!(count_words("don't stop"), 2);
  }
  ```

- [ ] **Step 2: Run it.** `cargo test --manifest-path extensions/word-count/Cargo.toml --test count` — **Expected: FAIL** (`src/count.rs` missing).

- [ ] **Step 3: Implement the pure counter + the guest.**

  `/path/to/lini/extensions/word-count/src/count.rs`:
  ```rust
  //! Pure word counter for the `word-count` guest. Whitespace-delimited token count over UTF-8 —
  //! deterministic, allocation-free, no `unwrap`. Shared by the guest's `on-change`/`activate` and
  //! the host integration test's independent oracle.

  /// Count whitespace-separated tokens in `text` (Unicode whitespace per `char::is_whitespace`).
  #[must_use]
  pub fn count_words(text: &str) -> u32 {
      text.split_whitespace().count() as u32
  }
  ```

  `/path/to/lini/extensions/word-count/src/lib.rs`:
  ```rust
  //! `word-count` — the Phase-6 dogfood extension. A `wasm32-wasip2` component implementing the
  //! `lini:ext@0.1.0` world: on activate and on every active-document change it reads the buffer via
  //! the host (`editor:read` capability), counts words, and sets the contributed status-bar item. It
  //! declares NO `fs:write`; a test-only command arm pokes `read-file` so the host can prove the
  //! default-deny path. Built standalone for wasm32-wasip2 by `cargo xtask build-fixtures`.

  mod count;
  use count::count_words;

  wit_bindgen::generate!({
      world: "extension",
      path: "wit",
  });

  /// The contributed status-bar item id (must match `manifest.json`'s `contributes.statusBarItems`).
  const ITEM_ID: &str = "word-count.count";

  /// Test-only command id the host fires to exercise the (denied) `read-file`/`fs:write` path.
  const POKE_FS_CMD: &str = "word-count.__poke_fs";

  struct WordCount;

  impl WordCount {
      /// Recompute the count from the live buffer and push it to the status bar.
      fn refresh() {
          let text = read_text();
          let n = count_words(&text);
          let label = if n == 1 {
              "1 word".to_string()
          } else {
              format!("{n} words")
          };
          set_status_item(ITEM_ID, &label);
      }
  }

  impl Guest for WordCount {
      fn activate() {
          log(Level::Info, "word-count activating");
          WordCount::refresh();
      }

      fn on_change() {
          WordCount::refresh();
      }

      fn on_command(id: String) {
          if id == POKE_FS_CMD {
              // Default-deny proof: the manifest grants no fs:read/fs:write, so the host MUST return
              // io-error::denied here and never touch the real filesystem.
              match read_file("/etc/hosts") {
                  Ok(_) => log(Level::Error, "fs read unexpectedly SUCCEEDED — sandbox breach"),
                  Err(_) => log(Level::Warn, "fs read denied (expected)"),
              }
          }
      }
  }

  export!(WordCount);
  ```
  Note (verified against wit-bindgen 0.58.0): for the WIT world in §3.3 with top-level `import`/`export` funcs, `generate!` emits free functions for the imports (`read_text`, `set_status_item`, `read_file`, `log`) and a `Guest` trait with `activate`/`on_change`/`on_command`; `export!(WordCount)` wires the exports. The `io-error` variant maps to a generated Rust enum; we only match `Ok`/`Err`.

- [ ] **Step 4: Run it.** `cargo test --manifest-path extensions/word-count/Cargo.toml --test count` — **Expected: PASS**. Then sanity-build the component: `cargo build --manifest-path extensions/word-count/Cargo.toml --target wasm32-wasip2 --release` — **Expected: a `.wasm` at `extensions/word-count/target/wasm32-wasip2/release/word_count.wasm`** (this exact path is consumed by X4/X6).

- [ ] **Step 5: Commit.**
  ```
  feat(extensions): word-count guest — read-text -> count -> set-status-item (+ denied-fs poke)
  ```

---

### Task X4: `cargo xtask build-fixtures` — build the guest to wasm32-wasip2 (+ copy the frozen WIT) [REVIEW]

**Files:**
- Create: `/path/to/lini/xtask/src/fixtures.rs`
- Modify: `/path/to/lini/xtask/src/main.rs` (route the `build-fixtures` subcommand) and `/path/to/lini/xtask/src/check.rs` (the `check` aggregate need NOT build wasm — fixtures are CI/integration-only; keep `check` fast)
- Test: `/path/to/lini/xtask/tests/build_fixtures.rs` (drives the build, asserts the artifact lands at the canonical path)

Keystone: this is the single source of truth for *where the built component lives* and *that the guest's WIT equals the frozen host WIT*. `[REVIEW]`.

- [ ] **Step 1: Write the failing test.** Create `/path/to/lini/xtask/tests/build_fixtures.rs`:
  ```rust
  //! `cargo xtask build-fixtures` builds the `word-count` guest to a wasm32-wasip2 component and
  //! places it at the canonical path the host integration test loads. Also asserts the guest's WIT
  //! is byte-identical to the frozen host WIT (one source of truth, no drift).
  //!
  //! Gated on the wasm target being installed; skips with a clear message if it is not (so a
  //! contributor without the target still gets a green local `cargo test -p xtask`, while CI — which
  //! installs the target in Task X5 — actually runs it).

  use std::path::PathBuf;
  use std::process::Command;

  fn root() -> PathBuf {
      PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .parent()
          .expect("xtask under root")
          .to_path_buf()
  }

  fn wasm_target_installed() -> bool {
      Command::new("rustc")
          .args(["--print", "target-list"])
          .output()
          .map(|o| String::from_utf8_lossy(&o.stdout).contains("wasm32-wasip2"))
          .unwrap_or(false)
  }

  #[test]
  fn frozen_wit_matches_between_host_and_guest() {
      let r = root();
      let host = std::fs::read_to_string(r.join("crates/extension/wit/lini.wit"))
          .expect("host wit must exist");
      let guest = std::fs::read_to_string(r.join("extensions/word-count/wit/lini.wit"))
          .expect("guest wit must exist");
      assert_eq!(host, guest, "guest wit must be byte-identical to the frozen host wit");
  }

  #[test]
  fn build_fixtures_produces_the_component() {
      if !wasm_target_installed() {
          eprintln!("skipping: wasm32-wasip2 target not installed");
          return;
      }
      let r = root();
      let status = Command::new(env!("CARGO"))
          .args(["run", "-p", "xtask", "--", "build-fixtures"])
          .current_dir(&r)
          .status()
          .expect("xtask build-fixtures runs");
      assert!(status.success(), "build-fixtures must succeed");
      let artifact = r.join("extensions/word-count/target/wasm32-wasip2/release/word_count.wasm");
      assert!(artifact.exists(), "expected component at {artifact:?}");
  }
  ```

- [ ] **Step 2: Run it.** `cargo test -p xtask --test build_fixtures` — **Expected: FAIL** (no `build-fixtures` subcommand; guest WIT not yet copied).

- [ ] **Step 3: Implement the xtask step.**

  `/path/to/lini/xtask/src/fixtures.rs`:
  ```rust
  //! `cargo xtask build-fixtures`: build the Phase-6 example extension(s) to wasm32-wasip2 components
  //! for the host integration test + CI. Keeps the guest WIT in sync with the frozen host WIT by
  //! copying the canonical file before building.

  use std::path::{Path, PathBuf};
  use std::process::{Command, ExitCode};

  /// The canonical frozen WIT, the per-fixture WIT mirror, and the guest crate dir.
  const HOST_WIT: &str = "crates/extension/wit/lini.wit";
  const WORD_COUNT_DIR: &str = "extensions/word-count";

  fn workspace_root() -> PathBuf {
      #[allow(clippy::expect_used, reason = "xtask always lives under the workspace root")]
      PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .parent()
          .expect("xtask must live under the workspace root")
          .to_path_buf()
  }

  /// Build every bundled fixture extension. Returns FAILURE on the first build error.
  pub fn run() -> ExitCode {
      let root = workspace_root();
      match build_word_count(&root) {
          Ok(path) => {
              println!("build-fixtures: ok -> {}", path.display());
              ExitCode::SUCCESS
          }
          Err(msg) => {
              eprintln!("build-fixtures: {msg}");
              ExitCode::FAILURE
          }
      }
  }

  /// Sync the frozen WIT into the guest, then build the `word-count` component. Returns the artifact.
  fn build_word_count(root: &Path) -> Result<PathBuf, String> {
      let guest_dir = root.join(WORD_COUNT_DIR);
      let guest_wit_dir = guest_dir.join("wit");
      std::fs::create_dir_all(&guest_wit_dir)
          .map_err(|e| format!("create {guest_wit_dir:?}: {e}"))?;
      let canonical = std::fs::read_to_string(root.join(HOST_WIT))
          .map_err(|e| format!("read frozen wit {HOST_WIT}: {e}"))?;
      std::fs::write(guest_wit_dir.join("lini.wit"), canonical)
          .map_err(|e| format!("sync guest wit: {e}"))?;

      let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
          .args([
              "build",
              "--manifest-path",
          ])
          .arg(guest_dir.join("Cargo.toml"))
          .args(["--target", "wasm32-wasip2", "--release"])
          .status()
          .map_err(|e| format!("spawn cargo build: {e}"))?;
      if !status.success() {
          return Err("word-count component build failed".into());
      }
      let artifact = guest_dir.join("target/wasm32-wasip2/release/word_count.wasm");
      if !artifact.exists() {
          return Err(format!("expected component at {artifact:?}"));
      }
      Ok(artifact)
  }
  ```

  In `/path/to/lini/xtask/src/main.rs`, declare the module and route the subcommand (matching the existing dispatch style):
  ```rust
  mod fixtures;
  ```
  ```rust
  "build-fixtures" => fixtures::run(),
  ```

- [ ] **Step 4: Run it.** `cargo test -p xtask --test build_fixtures` — **Expected: PASS** (both tests; the build test runs because CI/local has the target after X1).

- [ ] **Step 5: Commit.**
  ```
  build(xtask): build-fixtures — compile word-count to wasm32-wasip2 + sync frozen wit
  ```

---

### Task X5: CI — install the wasm target and build the fixture in the pipeline

**Files:**
- Modify: `/path/to/lini/.github/workflows/ci.yml`
- Test: `/path/to/lini/xtask/tests/ci_builds_fixtures.rs` (string-asserts the CI job declares the target + the build step — keeps CI honest, mirroring the repo's preference for mechanically-checked governance)

- [ ] **Step 1: Write the failing test.** Create `/path/to/lini/xtask/tests/ci_builds_fixtures.rs`:
  ```rust
  //! Guards that CI installs the wasm32-wasip2 target and runs `cargo xtask build-fixtures` before
  //! the test step (so the host integration test has the component). Plain string assertion over the
  //! committed workflow — cheap insurance against silently dropping the fixture build.

  use std::path::PathBuf;

  fn ci_yml() -> String {
      let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .parent()
          .expect("xtask under root")
          .join(".github/workflows/ci.yml");
      std::fs::read_to_string(p).expect("ci.yml must exist")
  }

  #[test]
  fn ci_installs_wasm_target_and_builds_fixtures() {
      let yml = ci_yml();
      assert!(
          yml.contains("wasm32-wasip2"),
          "CI must install the wasm32-wasip2 target"
      );
      assert!(
          yml.contains("xtask build-fixtures"),
          "CI must build the wasm fixture before testing"
      );
  }
  ```

- [ ] **Step 2: Run it.** `cargo test -p xtask --test ci_builds_fixtures` — **Expected: FAIL**.

- [ ] **Step 3: Edit the workflow.** In `/path/to/lini/.github/workflows/ci.yml`, add a target-install step after the toolchain step and a fixture-build step immediately before `- name: Test`:
  ```yaml
      - name: Add wasm32-wasip2 target
        # Phase 6: the word-count host integration test loads a real component built from
        # extensions/word-count/. rust-toolchain.toml also declares this target; `rustup show`
        # above honours it, but add it explicitly so the step is self-documenting and order-safe.
        run: rustup target add wasm32-wasip2
      - name: Build wasm fixtures
        # Compiles extensions/word-count/ to a wasm32-wasip2 component at
        # extensions/word-count/target/wasm32-wasip2/release/word_count.wasm, which
        # crates/extension/tests/host_integration.rs loads. Kept tiny so build time is bounded.
        run: cargo xtask build-fixtures
  ```

- [ ] **Step 4: Run it.** `cargo test -p xtask --test ci_builds_fixtures` — **Expected: PASS**.

- [ ] **Step 5: Commit.**
  ```
  ci: install wasm32-wasip2 target + build word-count fixture before tests
  ```

---

### Task X6: `crates/extension/tests/host_integration.rs` — load the component, activate, assert the live count + status item [REVIEW]

**Files:**
- Create: `/path/to/lini/crates/extension/tests/host_integration.rs`
- Create: `/path/to/lini/crates/extension/tests/support/mod.rs` (shared test harness: locate the component, build the host `Engine`, a fake `HostEditor`/`HostStatusBar`, an oracle)
- Modify: `/path/to/lini/crates/extension/Cargo.toml` (`[dev-dependencies]`: `wasmtime` — the host already depends on it as a normal dep; dev-only test helpers if any)

Keystone — the end-to-end DoD §4 proof. `[REVIEW]`.

- [ ] **Step 1: Write the failing test + harness.**

  `/path/to/lini/crates/extension/tests/support/mod.rs`:
  ```rust
  //! Shared harness for the wasmtime host integration tests. Locates the built `word-count`
  //! component, wires a headless host (in-memory fake editor + status bar), and drives activation.
  //! No GPUI — `lini-extension` is L3/GPU-free; the host runs on a plain async block.

  #![allow(clippy::unwrap_used, clippy::expect_used)]

  use std::path::PathBuf;
  use std::sync::{Arc, Mutex};

  use lini_extension::capability::GrantSet;
  use lini_extension::host::{ExtensionHost, HostEditor, HostStatusBar};
  use lini_extension::manifest::Manifest;

  /// Absolute path to the component the fixture build produced. The test panics with a clear hint if
  /// it is missing (run `cargo xtask build-fixtures` first / CI does this in Task X5).
  pub fn word_count_component() -> PathBuf {
      let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .join("../../extensions/word-count/target/wasm32-wasip2/release/word_count.wasm");
      assert!(
          p.exists(),
          "missing {p:?} — run `cargo xtask build-fixtures` (CI builds it before tests)"
      );
      p
  }

  /// The fixture's manifest-derived grant set (editor:read, no fs).
  pub fn word_count_grants() -> GrantSet {
      let manifest_src = std::fs::read_to_string(
          PathBuf::from(env!("CARGO_MANIFEST_DIR"))
              .join("../../extensions/word-count/manifest.json"),
      )
      .unwrap();
      Manifest::parse(&manifest_src).0.unwrap().grant_set()
  }

  /// An in-memory editor the guest reads through `read-text`.
  #[derive(Clone, Default)]
  pub struct FakeEditor {
      pub text: Arc<Mutex<String>>,
  }
  impl FakeEditor {
      pub fn with(text: &str) -> Self {
          Self { text: Arc::new(Mutex::new(text.to_string())) }
      }
  }
  impl HostEditor for FakeEditor {
      fn read_text(&self) -> String {
          self.text.lock().unwrap().clone()
      }
      fn read_selection(&self) -> lini_extension::host::Range {
          lini_extension::host::Range { start: 0, end: 0 }
      }
      fn apply_edit(
          &self,
          _edits: Vec<lini_extension::host::Edit>,
      ) -> Result<(), String> {
          Ok(())
      }
      fn add_decoration(&self, _r: lini_extension::host::Range, _kind: String) {}
  }

  /// Captures the last `set-status-item` call.
  #[derive(Clone, Default)]
  pub struct FakeStatusBar {
      pub last: Arc<Mutex<Option<(String, String)>>>,
  }
  impl HostStatusBar for FakeStatusBar {
      fn set_item(&self, id: String, text: String) {
          *self.last.lock().unwrap() = Some((id, text));
      }
  }

  /// Build a host bound to the fixture's grants + the given editor/status-bar.
  pub fn host(editor: FakeEditor, status: FakeStatusBar) -> ExtensionHost {
      ExtensionHost::builder()
          .grants(word_count_grants())
          .editor(Arc::new(editor))
          .status_bar(Arc::new(status))
          .build()
          .expect("host builds")
  }
  ```

  `/path/to/lini/crates/extension/tests/host_integration.rs` (first test only here; X7/X8 append more):
  ```rust
  //! Phase-6 wasmtime host integration (DoD §4–§5): load the real `word-count` component and prove
  //! the full pipeline — activate -> read-text -> set-status-item with the right count — plus the
  //! fs-write denial (X7) and the sandbox limits (X8). The guest is built by `cargo xtask
  //! build-fixtures`; the host runs headlessly (no GPUI).

  #![allow(clippy::unwrap_used, clippy::expect_used)]

  mod support;
  use support::{host, word_count_component, FakeEditor, FakeStatusBar};

  /// Independent oracle: the host-side word count of the same buffer the guest reads.
  fn oracle_count(text: &str) -> u32 {
      text.split_whitespace().count() as u32
  }

  #[test]
  fn activate_reads_buffer_and_sets_status_item_with_word_count() {
      pollster::block_on(async {
          let editor = FakeEditor::with("the quick brown fox jumps");
          let status = FakeStatusBar::default();
          let mut h = host(editor.clone(), status.clone());

          let component = h.load_component(&word_count_component()).await.unwrap();
          let mut inst = h.instantiate(component).await.unwrap();
          inst.activate(&mut h).await.unwrap();

          let (id, text) = status.last.lock().unwrap().clone().expect("status item set");
          assert_eq!(id, "word-count.count");
          assert_eq!(text, format!("{} words", oracle_count("the quick brown fox jumps")));
          assert_eq!(text, "5 words");
      });
  }

  #[test]
  fn on_change_recomputes_the_count() {
      pollster::block_on(async {
          let editor = FakeEditor::with("one two");
          let status = FakeStatusBar::default();
          let mut h = host(editor.clone(), status.clone());
          let component = h.load_component(&word_count_component()).await.unwrap();
          let mut inst = h.instantiate(component).await.unwrap();
          inst.activate(&mut h).await.unwrap();
          assert_eq!(status.last.lock().unwrap().clone().unwrap().1, "2 words");

          *editor.text.lock().unwrap() = "one two three four".to_string();
          inst.on_change(&mut h).await.unwrap();
          assert_eq!(status.last.lock().unwrap().clone().unwrap().1, "4 words");
      });
  }
  ```
  Add `pollster = "0.4"` to `[workspace.dependencies]` (Step 3) and to `crates/extension/Cargo.toml` `[dev-dependencies]` to drive the async host without GPUI. (The async host API — `instantiate_async`/`call_*_async` — is verified against wasmtime 46.0.0; the `ExtensionHost` async surface `load_component`/`instantiate`/`activate`/`on_change`/`on_command` is workstream H's, exercised here.)

- [ ] **Step 2: Run it.** First ensure the component exists: `cargo xtask build-fixtures`. Then `cargo test -p lini-extension --test host_integration activate_reads_buffer_and_sets_status_item_with_word_count` — **Expected: FAIL** (harness/host API or component absent).

- [ ] **Step 3: Wire deps + green it.** Add `pollster = "0.4"` to `[workspace.dependencies]` in `/path/to/lini/Cargo.toml`; add `pollster = { workspace = true }` and `wasmtime = { workspace = true }` to `crates/extension/Cargo.toml` `[dev-dependencies]`. Run `cargo xtask build-fixtures` then the test command from Step 2 plus `... on_change_recomputes_the_count` — **Expected: PASS** (assumes H's host is landed).

- [ ] **Step 4: Commit.**
  ```
  test(extension): host integration — activate reads buffer, sets live word-count status item
  ```

---

### Task X7: host_integration — a `read-file`/`fs:write` attempt is `CapabilityDenied` [REVIEW]

**Files:**
- Modify: `/path/to/lini/crates/extension/tests/host_integration.rs`

Keystone — the default-deny proof (DoD §4 final clause). `[REVIEW]`.

- [ ] **Step 1: Write the failing test.** Append to `host_integration.rs`:
  ```rust
  #[test]
  fn fs_access_is_capability_denied_and_does_not_touch_the_real_filesystem() {
      pollster::block_on(async {
          let editor = FakeEditor::with("alpha beta");
          let status = FakeStatusBar::default();
          let mut h = host(editor, status);
          let component = h.load_component(&word_count_component()).await.unwrap();
          let mut inst = h.instantiate(component).await.unwrap();
          inst.activate(&mut h).await.unwrap();

          // Fire the test-only command that makes the guest call `read-file`. The guest is granted
          // only editor:read, so the host's `read-file` import MUST return io-error::denied; the
          // guest catches it (logs "denied") and the instance survives — no host fs access happened.
          inst.on_command(&mut h, "word-count.__poke_fs").await.unwrap();

          // The host records every denied capability call for audit; assert exactly one fs denial.
          let denials = h.capability_denials();
          assert_eq!(denials.len(), 1, "exactly one fs capability denial expected");
          assert!(
              matches!(denials[0], lini_extension::capability::Capability::FsRead(_)),
              "the denied capability must be fs:read, got {:?}",
              denials[0]
          );

          // The instance must still be alive and functional after the denial.
          inst.on_change(&mut h).await.unwrap();
      });
  }
  ```
  This relies on H's host recording denied calls (`ExtensionHost::capability_denials() -> &[Capability]`) and on the `read-file` import returning `Err(io-error::denied)` when the grant set lacks `FsRead`/`FsWrite` (a `result`-typed import per §3.3, so it surfaces as `CapabilityDenied`, not a trap).

- [ ] **Step 2: Run it.** `cargo test -p lini-extension --test host_integration fs_access_is_capability_denied_and_does_not_touch_the_real_filesystem` — **Expected: FAIL**.

- [ ] **Step 3: Implement.** No new fixture code (the guest's `__poke_fs` arm exists from X3). If H's `capability_denials()` audit accessor is not yet present, this test is the executable spec for it; otherwise it passes once the guest+host are linked. Re-run — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  test(extension): host integration — undeclared fs read is CapabilityDenied (default-deny proof)
  ```

---

### Task X8: host_integration — epoch-interrupt a spinning guest + memory-deny an over-cap allocation [REVIEW]

**Files:**
- Create: `/path/to/lini/extensions/word-count/../spin-and-grow/` fixture — i.e. a SECOND tiny guest `/path/to/lini/extensions/spin-and-grow/{Cargo.toml,manifest.json,src/lib.rs,wit→synced}` that, on `on-command`, either spins forever (`"spin"`) or allocates past the cap (`"grow"`). Built by extending X4's `build-fixtures`.
- Modify: `/path/to/lini/xtask/src/fixtures.rs` (build `spin-and-grow` too)
- Modify: `/path/to/lini/crates/extension/tests/host_integration.rs`
- Modify: `/path/to/lini/crates/extension/tests/support/mod.rs` (locate the second component; expose a manual-epoch driver)

Keystone — the deterministic sandbox-limit proofs (DoD §5). `[REVIEW]`. The epoch deadline is driven **manually** (inject the timer), never wall-clock, for determinism.

- [ ] **Step 1: Write the failing tests + second fixture.**

  Second guest `/path/to/lini/extensions/spin-and-grow/src/lib.rs`:
  ```rust
  //! `spin-and-grow` — a Phase-6 adversarial fixture used ONLY by the host integration test to prove
  //! the sandbox limits: `on-command("spin")` loops forever (epoch-interrupt target);
  //! `on-command("grow")` allocates past MAX_GUEST_MEMORY_BYTES (memory-cap target). Built to
  //! wasm32-wasip2 by `cargo xtask build-fixtures`.

  wit_bindgen::generate!({ world: "extension", path: "wit" });

  struct SpinAndGrow;

  impl Guest for SpinAndGrow {
      fn activate() {}
      fn on_change() {}
      fn on_command(id: String) {
          match id.as_str() {
              "spin" => loop {
                  // Tight loop with a side effect the optimizer cannot elide, so epoch checks fire.
                  core::hint::spin_loop();
              },
              "grow" => {
                  // Force linear-memory growth far past the store's memory cap; the host's
                  // ResourceLimiter denies the grow and this allocation traps inside the guest.
                  let mut v: Vec<u8> = Vec::new();
                  loop {
                      v.extend(core::iter::repeat(0u8).take(16 * 1024 * 1024));
                      core::hint::black_box(v.len());
                  }
              }
              _ => {}
          }
      }
  }

  export!(SpinAndGrow);
  ```
  `/path/to/lini/extensions/spin-and-grow/Cargo.toml` and `manifest.json` mirror X2/X3 (name `spin-and-grow`, `main: "spin_and_grow.wasm"`, `activationEvents: ["onCommand:spin"]`, `capabilities: []`, empty `contributes`). Detached `[workspace]` table; `crate-type = ["cdylib"]`.

  Extend `support/mod.rs`:
  ```rust
  /// Path to the adversarial limits fixture.
  pub fn spin_and_grow_component() -> PathBuf {
      let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .join("../../extensions/spin-and-grow/target/wasm32-wasip2/release/spin_and_grow.wasm");
      assert!(p.exists(), "missing {p:?} — run `cargo xtask build-fixtures`");
      p
  }

  /// A no-capability host (empty grant set) for the adversarial fixture.
  pub fn bare_host() -> ExtensionHost {
      ExtensionHost::builder()
          .grants(GrantSet::default())
          .editor(Arc::new(FakeEditor::default()))
          .status_bar(Arc::new(FakeStatusBar::default()))
          .build()
          .expect("bare host builds")
  }
  ```

  Append the two tests to `host_integration.rs`:
  ```rust
  use lini_extension::limits::{MAX_ACTIVATION_DEADLINE, MAX_GUEST_MEMORY_BYTES};
  use support::{bare_host, spin_and_grow_component};

  #[test]
  fn spinning_guest_is_epoch_interrupted_within_the_deadline() {
      pollster::block_on(async {
          let mut h = bare_host();
          let component = h.load_component(&spin_and_grow_component()).await.unwrap();
          let mut inst = h.instantiate(component).await.unwrap();
          inst.activate(&mut h).await.unwrap();

          // Drive the epoch deadline DETERMINISTICALLY: instead of a wall-clock timer, advance the
          // engine's epoch exactly MAX_ACTIVATION_DEADLINE ticks on a side task while the guest
          // spins. `run_with_epoch_budget` ticks the engine N times then awaits the call, so the
          // interrupt is reproducible with no sleep.
          let result = h
              .run_with_epoch_budget(MAX_ACTIVATION_DEADLINE, || {
                  inst.on_command(&mut h, "spin")
              })
              .await;

          let err = result.expect_err("a spinning guest must be interrupted, not return Ok");
          assert!(
              err.is_epoch_interrupt(),
              "expected an epoch-deadline interrupt, got {err:?}"
          );
      });
  }

  #[test]
  fn over_cap_allocation_is_memory_denied() {
      pollster::block_on(async {
          let mut h = bare_host();
          let component = h.load_component(&spin_and_grow_component()).await.unwrap();
          let mut inst = h.instantiate(component).await.unwrap();
          inst.activate(&mut h).await.unwrap();

          // The store's ResourceLimiter caps linear memory at MAX_GUEST_MEMORY_BYTES; the guest's
          // unbounded growth is denied inside the sandbox (memory_growing -> false), trapping the
          // guest WITHOUT OOMing the host.
          let err = inst
              .on_command(&mut h, "grow")
              .await
              .expect_err("an over-cap allocation must trap the guest");
          assert!(
              err.is_memory_denied(),
              "expected a memory-cap denial, got {err:?}"
          );
          assert!(
              MAX_GUEST_MEMORY_BYTES > 0,
              "memory cap must be a positive bound"
          );
      });
  }
  ```
  These rely on H's `limits.rs` exporting the named consts `MAX_ACTIVATION_DEADLINE`/`MAX_GUEST_MEMORY_BYTES`, on the host's `HostError` carrying `is_epoch_interrupt()`/`is_memory_denied()` classifiers (verified mapping: wasmtime epoch interruption surfaces as a `Trap::Interrupt`; an over-cap `memory_growing` returns `Ok(false)` → the grow traps as `Trap::MemoryOutOfBounds`/an `Err` from the limiter), and on the test-injectable epoch driver `ExtensionHost::run_with_epoch_budget` (manual `Engine::increment_epoch` ticks — NOT a wall-clock `epoch_deadline` thread — so the test is deterministic). If those host hooks aren't yet present, these two tests are their executable spec.

- [ ] **Step 2: Run it.** `cargo xtask build-fixtures` then `cargo test -p lini-extension --test host_integration spinning_guest_is_epoch_interrupted_within_the_deadline over_cap_allocation_is_memory_denied` — **Expected: FAIL**.

- [ ] **Step 3: Implement.** Extend `xtask/src/fixtures.rs` to also build `spin-and-grow` (a second `build_*` call + WIT sync, same shape as `build_word_count`, returning both artifacts). No host code is added here beyond what H provides; re-run after a fixture build — **Expected: PASS**.

- [ ] **Step 4: Commit.**
  ```
  test(extension): deterministic epoch-interrupt + memory-cap denial via spin-and-grow fixture
  ```

---

### Task X9: Add `extension` to PURE_CRATES coverage + reconcile the fixture build into CI coverage exclusion

**Files:**
- Modify: `/path/to/lini/xtask/src/coverage.rs` (add `"extension"` to `PURE_CRATES`)
- Modify: `/path/to/lini/crates/extension/AGENTS.md` ("Tests" section — note the integration test needs `build-fixtures` first; the thin wasmtime glue in `host.rs` is covered by `host_integration.rs`, the capability/limit LOGIC is unit-tested headlessly so the ≥90% aggregate holds)
- Test: `/path/to/lini/xtask/tests/coverage_lists_extension.rs`

- [ ] **Step 1: Write the failing test.** Create `/path/to/lini/xtask/tests/coverage_lists_extension.rs`:
  ```rust
  //! The Phase-6 `extension` crate is a PURE_CRATE: it must be under the ≥90% coverage gate. This
  //! guards that `coverage.rs` lists it (mechanical, mirrors the preflight LAYERS/INTERNAL_DEPS slot
  //! that already reserves `extension`).

  use std::path::PathBuf;

  #[test]
  fn coverage_pure_crates_includes_extension() {
      let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/coverage.rs");
      let src = std::fs::read_to_string(p).expect("coverage.rs must exist");
      assert!(
          src.contains("\"extension\""),
          "PURE_CRATES must include the extension crate for the coverage gate"
      );
  }
  ```

- [ ] **Step 2: Run it.** `cargo test -p xtask --test coverage_lists_extension` — **Expected: FAIL**.

- [ ] **Step 3: Implement.** In `/path/to/lini/xtask/src/coverage.rs`, add `"extension"` to `PURE_CRATES`:
  ```rust
  const PURE_CRATES: &[&str] = &[
      "core", "text", "fs", "config", "syntax", "search", "commands", "extension",
  ];
  ```
  Update the `crates/extension/AGENTS.md` "Tests" section to document: capability/limit/manifest/registry/activation LOGIC is headless-unit-tested for the ≥90% aggregate; the thin wasmtime glue in `host.rs` is exercised by `tests/host_integration.rs` (which requires `cargo xtask build-fixtures`); the integration test is `#[ignore]`-free but self-skips with a clear panic message if the component is absent.

- [ ] **Step 4: Run it.** `cargo test -p xtask --test coverage_lists_extension` — **Expected: PASS**. Then the full gate (after a fixture build) `cargo xtask build-fixtures && cargo xtask coverage` — **Expected: ≥90% on `extension`** (logic headless, glue covered by integration).

- [ ] **Step 5: Commit.**
  ```
  build(xtask): add extension to PURE_CRATES coverage gate; document fixture-build prerequisite
  ```

---

Gate after every task: `cargo xtask check` (note: `check` stays fast and does NOT build wasm; the fixture build + host integration run under CI's `build-fixtures`+`Test` steps and on-demand locally via `cargo xtask build-fixtures && cargo test -p lini-extension --test host_integration`).

**Scope covered:** X1–X9 satisfy spec §4 DoD **#1** (CI builds the `wasm32-wasip2` fixture; `extension` added to PURE_CRATES — X1, X5, X9), **#4** (the `word-count` example flows through the real pipeline: manifest parsed → activated `onLanguage:markdown` → reads text via the host → sets the status-bar item with the live count → denied `fs:write`, built as a component in CI — X2, X3, X4, X6, X7), and **#5** (deterministic sandbox limits: a spinning guest epoch-interrupted within `MAX_ACTIVATION_DEADLINE`; an over-cap guest memory-denied — X8). Verified toolchain pinned: **wasmtime 46.0.0** + **wit-bindgen 0.58.0**, guest built to `wasm32-wasip2` with plain `cargo build` (native Rust component target).


---

## Workstream B: Built-ins as contributions

This workstream proves the contribution pipeline end-to-end on data-only contributions by re-expressing the bundled `dark`/`light` themes and the built-in palette command set as registry contributions loaded at startup, then populating the Phase-5 `ThemeSet` and `CommandRegistry` *from* the registry — with a regression test pinning byte-for-byte parity (same themes, same commands, same order, same `when` clauses) so there is zero behavior drift. It depends on the `extension` crate scaffold and the `Contributions`/`registry.rs` core from Workstream M (manifest) — those produce `manifest::Contributions`, `registry::ContributionRegistry`, and the precedence-tier dedup. This workstream consumes them and adds the *built-in adapters* plus the *populate-from-registry* path. Keymaps and languages/grammars are declared loadable-as-contributions in the manifest schema (Workstream M) but are intentionally NOT wired into live state here — themes + commands are the v1 proof, keeping the integration bounded (spec §3.2).

> Cross-WS contract assumed (frozen by Workstream M, restated here so this section stands alone):
> - `lini_extension::manifest::Contributions` is a struct with public fields `themes: Vec<ThemeContribution>`, `commands: Vec<CommandContribution>`, `keybindings: Vec<KeybindingContribution>`, `languages: Vec<LanguageContribution>`, `status_bar_items: Vec<StatusBarItemContribution>`, each `#[derive(Debug, Clone, serde::Deserialize, serde::Serialize, PartialEq)]`.
> - `ThemeContribution { name: String, scopes: BTreeMap<String, String> }` (scope → `#rrggbb`/style token, the exact shape `lini_config`'s `parse_theme` consumes when re-serialized to TOML).
> - `CommandContribution { id: String, title: String, when: Option<String> }` (`when` is the raw `WhenClause` source string, `None` = always).
> - `lini_extension::registry::ContributionRegistry` with `ingest(&mut self, manifest_id: &str, c: Contributions, tier: PrecedenceTier)`, and typed queries `themes(&self) -> &[ThemeContribution]`, `commands(&self) -> &[CommandContribution]` returning **post-dedup, deterministic-order** slices (registration order within a tier; higher tier overrides lower by key — theme `name` / command `id`).
> - `PrecedenceTier` enum `{ Fallback, Default, Extend, Override }` (named tiers, not numeric weights — §7.4).

### Task B1: Built-in theme contribution source + `theme_contributions()` exporter [REVIEW]

Re-express the two bundled themes (`dark`, `light`) as `ThemeContribution` data so the registry — not a hand-written `ThemeSet::bundled()` — becomes the single source of "what themes are contributed". The bundled themes already exist as `lini_config::default_dark_theme()` / `default_light_theme()`; this task exposes them in the contribution shape WITHOUT duplicating the color tables (it adapts the existing `Theme` into `ThemeContribution`).

**Files:**
- Create: `crates/extension/src/builtins/mod.rs` (built-ins-as-contributions module root)
- Create: `crates/extension/src/builtins/themes.rs` (the theme exporter)
- Modify: `crates/extension/src/lib.rs` (add `pub mod builtins;`)
- Modify: `crates/config/src/lib.rs` (re-export `default_dark_theme`, `default_light_theme`, and `Theme::scopes()` accessor if not already public — see Step 1)
- Test: inline `#[cfg(test)]` in `crates/extension/src/builtins/themes.rs`

- [ ] **Step 1: Expose the bundled `Theme` scope map from `lini_config` (no new color data).** `ThemeContribution` needs the scope→color pairs of each bundled theme. `lini_config::theme::Theme` currently stores styles privately. Add a read-only accessor on `Theme` that yields the scope→hex-color map in deterministic (`BTreeMap`) order, and re-export the two constructors. Write the failing test first in `crates/config/src/theme.rs`:

```rust
#[test]
fn theme_exposes_scope_color_pairs_in_sorted_order() {
    let t = default_dark_theme();
    let pairs = t.scope_colors();
    // The dark theme defines a `keyword` scope; its value is a 7-char #rrggbb string.
    let kw = pairs.get("keyword").expect("dark theme defines `keyword`");
    assert!(kw.starts_with('#') && kw.len() == 7, "got {kw:?}");
    // Sorted: keys are in ascending order (BTreeMap invariant, asserted explicitly).
    let keys: Vec<&String> = pairs.keys().collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "scope_colors must be deterministically ordered");
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (`scope_colors` does not exist).
  `cargo test -p lini-config theme_exposes_scope_color_pairs_in_sorted_order`

- [ ] **Step 3: Implement `Theme::scope_colors()`.** In `crates/config/src/theme.rs`, add the accessor returning the canonical `#rrggbb` string for each scope (the same serialization `parse_theme` round-trips). Use the existing internal style map; format each color back to a `#rrggbb` string:

```rust
impl Theme {
    /// The scope → `#rrggbb` color map for this theme, in deterministic (sorted) order.
    ///
    /// This is the inverse of [`crate::default_theme::parse_theme`]'s color column: it lets a
    /// caller (the extension crate's built-in theme exporter) reconstruct the theme as a
    /// `ThemeContribution` without duplicating the bundled color tables. Style-only scopes
    /// (no foreground color) are omitted.
    pub fn scope_colors(&self) -> std::collections::BTreeMap<String, String> {
        self.styles
            .iter()
            .filter_map(|(scope, style)| {
                style
                    .color
                    .map(|c| (scope.clone(), format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)))
            })
            .collect()
    }
}
```

  Then in `crates/config/src/lib.rs` add to the existing `pub use`:

```rust
pub use default_theme::{default_dark_theme, default_light_theme};
```

- [ ] **Step 4: Run it — Expected: PASS.**
  `cargo test -p lini-config theme_exposes_scope_color_pairs_in_sorted_order`

- [ ] **Step 5: Write the failing exporter test in `crates/extension/src/builtins/themes.rs`.** The exporter must yield exactly two contributions named `dark` and `light`, each non-empty and faithfully mirroring the bundled `Theme`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use lini_config::{default_dark_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

    #[test]
    fn exports_exactly_dark_and_light_in_order() {
        let c = theme_contributions();
        let names: Vec<&str> = c.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec![THEME_NAME_DARK, THEME_NAME_LIGHT]);
    }

    #[test]
    fn dark_contribution_mirrors_bundled_dark_theme() {
        let c = theme_contributions();
        let dark = c.iter().find(|t| t.name == THEME_NAME_DARK).expect("dark present");
        assert_eq!(dark.scopes, default_dark_theme().scope_colors());
        assert!(!dark.scopes.is_empty(), "dark theme must contribute scopes");
    }
}
```

- [ ] **Step 6: Run it — Expected: FAIL** (`theme_contributions` does not exist).
  `cargo test -p lini-extension builtins::themes`

- [ ] **Step 7: Implement `theme_contributions()`.** In `crates/extension/src/builtins/themes.rs`:

```rust
//! The two bundled themes (`dark`, `light`) re-expressed as registry [`ThemeContribution`]s.
//!
//! This is the data-only half of "built-ins are contributions too" (spec §3.2): instead of
//! `ThemeSet::bundled()` being the source of truth, the registry is — and these contributions
//! feed it at startup. The color tables are NOT duplicated here; they are read from
//! `lini_config`'s bundled `Theme`s via [`lini_config::Theme::scope_colors`].

use lini_config::{default_dark_theme, default_light_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

use crate::manifest::ThemeContribution;

/// Build the built-in theme contributions, in bundled order (`dark`, then `light`).
///
/// The returned list is what the binary feeds into the [`crate::registry::ContributionRegistry`]
/// at the [`crate::registry::PrecedenceTier::Default`] tier; the live `ThemeSet` is then populated
/// from the registry (Task B3), so a user/workspace theme at the `Override` tier can replace one
/// by name without this code changing.
pub fn theme_contributions() -> Vec<ThemeContribution> {
    vec![
        ThemeContribution {
            name: THEME_NAME_DARK.to_string(),
            scopes: default_dark_theme().scope_colors(),
        },
        ThemeContribution {
            name: THEME_NAME_LIGHT.to_string(),
            scopes: default_light_theme().scope_colors(),
        },
    ]
}
```

  Add `pub mod themes;` to `crates/extension/src/builtins/mod.rs` and `pub mod builtins;` to `crates/extension/src/lib.rs`.

- [ ] **Step 8: Run it — Expected: PASS.**
  `cargo test -p lini-extension builtins::themes`

- [ ] **Step 9: Commit.**
  `git commit -m "feat(extension): bundled themes as registry contributions"`

### Task B2: Built-in command contribution source + `command_contributions()` exporter

Re-express the built-in palette command set as `CommandContribution` data. Today `workbench::commands_setup::build_registry()` constructs the `CommandRegistry` directly from a hand-written list. This task moves the *declaration* of those commands (id, title, `when`) into the `extension` crate as contribution data, preserving the exact ids, titles, order, and `when` clauses from `build_registry` (the regression test in B5 enforces parity).

**Files:**
- Create: `crates/extension/src/builtins/commands.rs`
- Modify: `crates/extension/src/builtins/mod.rs` (add `pub mod commands;`)
- Test: inline `#[cfg(test)]` in `crates/extension/src/builtins/commands.rs`

- [ ] **Step 1: Write the failing exporter test.** It pins the exact id/title/when of every built-in command in registration order — the canonical list lifted verbatim from `commands_setup::build_registry`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// The frozen built-in command set: (id, title, when). Mirrors `build_registry` exactly.
    const EXPECTED: &[(&str, &str, Option<&str>)] = &[
        ("workbench.saveFile", "Save File", None),
        ("workbench.toggleSidebar", "Toggle Sidebar", None),
        ("workbench.quickOpen", "Quick Open\u{2026}", None),
        ("workbench.commandPalette", "Command Palette\u{2026}", None),
        ("workbench.focusSearch", "Search in Files", None),
        ("splits.splitRight", "Split Right", None),
        ("splits.splitDown", "Split Down", None),
        ("splits.closePane", "Close Pane", None),
        ("pane.closeActiveTab", "Close Tab", None),
        ("editor.undo", "Undo", Some("editorFocused")),
        ("editor.redo", "Redo", Some("editorFocused")),
        ("explorer.delete", "Delete Selected", None),
    ];

    #[test]
    fn command_contributions_match_frozen_set() {
        let got: Vec<(&str, &str, Option<&str>)> = command_contributions()
            .iter()
            .map(|c| (c.id.as_str(), c.title.as_str(), c.when.as_deref()))
            .collect();
        let want: Vec<(&str, &str, Option<&str>)> = EXPECTED.to_vec();
        assert_eq!(got, want, "built-in command contributions drifted from the frozen set");
    }
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (`command_contributions` does not exist).
  `cargo test -p lini-extension builtins::commands`

- [ ] **Step 3: Implement `command_contributions()`.** In `crates/extension/src/builtins/commands.rs`:

```rust
//! The built-in palette command set re-expressed as registry [`CommandContribution`]s.
//!
//! This is the command half of "built-ins are contributions too" (spec §3.2). The ids, titles,
//! and `when` clauses are identical to the historical `workbench::commands_setup::build_registry`
//! list; a workbench-side regression test (Task B5) asserts the live `CommandRegistry` built from
//! these contributions is byte-for-byte the same registry as before. The workbench still owns
//! DISPATCH (the `CommandId -> PaletteAction` table) — contributions carry metadata only, never
//! handler closures (consistent with the `commands` charter).

use crate::manifest::CommandContribution;

/// Build the built-in command contributions, in palette registration order.
///
/// Order is load-bearing: it defines the default palette ordering (workbench-level first, then
/// splits/pane, then editor-gated, then explorer). `when = Some("editorFocused")` gates the two
/// editor commands; everything else is always available (`None`).
pub fn command_contributions() -> Vec<CommandContribution> {
    let always = |id: &str, title: &str| CommandContribution {
        id: id.to_string(),
        title: title.to_string(),
        when: None,
    };
    let gated = |id: &str, title: &str, when: &str| CommandContribution {
        id: id.to_string(),
        title: title.to_string(),
        when: Some(when.to_string()),
    };
    vec![
        always("workbench.saveFile", "Save File"),
        always("workbench.toggleSidebar", "Toggle Sidebar"),
        always("workbench.quickOpen", "Quick Open\u{2026}"),
        always("workbench.commandPalette", "Command Palette\u{2026}"),
        always("workbench.focusSearch", "Search in Files"),
        always("splits.splitRight", "Split Right"),
        always("splits.splitDown", "Split Down"),
        always("splits.closePane", "Close Pane"),
        always("pane.closeActiveTab", "Close Tab"),
        gated("editor.undo", "Undo", "editorFocused"),
        gated("editor.redo", "Redo", "editorFocused"),
        always("explorer.delete", "Delete Selected"),
    ]
}
```

  Add `pub mod commands;` to `crates/extension/src/builtins/mod.rs`.

- [ ] **Step 4: Run it — Expected: PASS.**
  `cargo test -p lini-extension builtins::commands`

- [ ] **Step 5: Commit.**
  `git commit -m "feat(extension): built-in command set as registry contributions"`

### Task B3: `builtin_registry()` — load both built-in contribution sets into the registry [REVIEW]

Compose B1 + B2 into a single `ContributionRegistry` pre-loaded with the built-in themes and commands at the `Default` precedence tier. This is the one function the binary calls at startup to get "the registry of everything contributed by built-ins" before any third-party manifest is ingested. It is also the seam where `Fallback`/`Default`/`Extend`/`Override` precedence is exercised (a user theme override at a higher tier replaces a built-in by name).

**Files:**
- Create: `crates/extension/src/builtins/registry.rs`
- Modify: `crates/extension/src/builtins/mod.rs` (add `pub mod registry;` and a `pub use`)
- Test: inline `#[cfg(test)]` in `crates/extension/src/builtins/registry.rs`

- [ ] **Step 1: Write the failing test.** Assert the composed registry exposes exactly the built-in themes + commands post-dedup, and that an `Override`-tier theme of the same name replaces the built-in (precedence proof):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Contributions, ThemeContribution};
    use crate::registry::PrecedenceTier;
    use std::collections::BTreeMap;

    #[test]
    fn builtin_registry_contains_themes_and_commands() {
        let reg = builtin_registry();
        let theme_names: Vec<&str> = reg.themes().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(theme_names, vec!["dark", "light"]);
        assert_eq!(reg.commands().len(), 12, "all 12 built-in commands present");
        assert_eq!(reg.commands()[0].id, "workbench.saveFile", "order preserved");
    }

    #[test]
    fn override_tier_replaces_builtin_theme_by_name() {
        let mut reg = builtin_registry();
        let mut scopes = BTreeMap::new();
        scopes.insert("keyword".to_string(), "#abcdef".to_string());
        reg.ingest(
            "user",
            Contributions {
                themes: vec![ThemeContribution { name: "dark".to_string(), scopes }],
                ..Contributions::default()
            },
            PrecedenceTier::Override,
        );
        let dark = reg.themes().iter().find(|t| t.name == "dark").expect("dark present");
        assert_eq!(
            dark.scopes.get("keyword").map(String::as_str),
            Some("#abcdef"),
            "Override tier must win over the built-in Default theme"
        );
        // Still exactly two themes — override replaces, does not append a duplicate.
        assert_eq!(reg.themes().len(), 2);
    }
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (`builtin_registry` does not exist).
  `cargo test -p lini-extension builtins::registry`

- [ ] **Step 3: Implement `builtin_registry()`.** In `crates/extension/src/builtins/registry.rs`:

```rust
//! [`builtin_registry`] — a [`ContributionRegistry`] pre-loaded with Lini's built-in themes and
//! commands at the [`PrecedenceTier::Default`] tier.
//!
//! This is the single startup seam (spec §3.2): the binary calls `builtin_registry()`, then
//! ingests any third-party manifests on top (at `Extend`/`Override`), then populates the live
//! `ThemeSet` / `CommandRegistry` from the result (Task B4/B5). Loading built-ins at `Default`
//! (not `Fallback`) lets a user/workspace contribution at `Override` replace one by key while a
//! truly-last-resort `Fallback` contribution can never shadow a built-in.

use crate::builtins::{commands::command_contributions, themes::theme_contributions};
use crate::manifest::Contributions;
use crate::registry::{ContributionRegistry, PrecedenceTier};

/// The id under which built-in contributions are registered (surfaced in diagnostics).
pub const BUILTIN_MANIFEST_ID: &str = "lini.builtins";

/// Build a [`ContributionRegistry`] containing only Lini's built-in contributions
/// (themes + commands) at the [`PrecedenceTier::Default`] tier.
pub fn builtin_registry() -> ContributionRegistry {
    let mut reg = ContributionRegistry::default();
    reg.ingest(
        BUILTIN_MANIFEST_ID,
        Contributions {
            themes: theme_contributions(),
            commands: command_contributions(),
            ..Contributions::default()
        },
        PrecedenceTier::Default,
    );
    reg
}
```

  Add `pub mod registry;` and `pub use registry::{builtin_registry, BUILTIN_MANIFEST_ID};` to `crates/extension/src/builtins/mod.rs`.

- [ ] **Step 4: Run it — Expected: PASS.**
  `cargo test -p lini-extension builtins::registry`

- [ ] **Step 5: Commit.**
  `git commit -m "feat(extension): builtin_registry() loads themes+commands at Default tier"`

### Task B4: Populate a `lini_config::ThemeSet` from theme contributions [REVIEW]

Add the `extension → config` bridge that turns `ThemeContribution`s into a live `lini_config::ThemeSet`, reusing `lini_config`'s own `parse_theme` (so the contribution path and the user-`[themes]` path share one parser). A malformed scope value yields a friendly, non-fatal warning mirroring `ConfigWarning::UserThemeParse` — never a panic, never an aborted load. This is the "ThemeSet populated FROM the registry" half of DoD item 6.

**Files:**
- Create: `crates/extension/src/builtins/populate.rs`
- Modify: `crates/extension/src/builtins/mod.rs` (add `pub mod populate;` + `pub use`)
- Modify: `crates/extension/src/error.rs` (add `ContributionWarning` enum — friendly, non-fatal)
- Modify: `crates/config/src/lib.rs` (re-export `parse_theme` and the `ThemeSet::insert`/`bundled` constructors needed by the bridge — see Step 3)
- Test: inline `#[cfg(test)]` in `crates/extension/src/builtins/populate.rs`

- [ ] **Step 1: Write the failing test.** Building a `ThemeSet` from the built-in theme contributions must yield exactly `dark` + `light`, color-faithful to the bundled themes, with zero warnings:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::theme_contributions;
    use lini_config::{default_dark_theme, THEME_NAME_DARK, THEME_NAME_LIGHT};

    #[test]
    fn theme_set_from_builtin_contributions_is_faithful_and_warning_free() {
        let (set, warnings) = theme_set_from_contributions(&theme_contributions());
        assert!(warnings.is_empty(), "built-in themes must parse cleanly: {warnings:?}");
        assert!(set.themes().contains_key(THEME_NAME_DARK));
        assert!(set.themes().contains_key(THEME_NAME_LIGHT));
        // Faithful: the rebuilt dark theme has the same scope count as the bundled one.
        let (dark, _) = set.resolve(THEME_NAME_DARK);
        assert_eq!(dark.style_count(), default_dark_theme().style_count());
    }

    #[test]
    fn malformed_scope_warns_and_skips_without_panicking() {
        let mut bad = theme_contributions();
        bad[0].scopes.insert("keyword".to_string(), "not-a-color".to_string());
        let (_set, warnings) = theme_set_from_contributions(&bad);
        assert_eq!(warnings.len(), 1, "exactly one warning for the bad theme");
        assert!(matches!(
            &warnings[0],
            crate::error::ContributionWarning::ThemeParse { name, .. } if name == "dark"
        ));
    }
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (`theme_set_from_contributions` / `ContributionWarning` do not exist).
  `cargo test -p lini-extension builtins::populate`

- [ ] **Step 3: Add the friendly warning enum and the config re-exports.** In `crates/extension/src/error.rs`, add (mirroring `ConfigWarning`):

```rust
/// A non-fatal finding from loading contributions into live Phase-5 state. The load always still
/// returns usable state; a warning records what was skipped or degraded (the binary prints these
/// to stderr — never aborts boot), mirroring [`lini_config::ConfigWarning`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContributionWarning {
    /// A contributed theme's scope table failed to parse; the theme was skipped.
    #[error("contributed theme {name:?} could not be parsed and was ignored: {message}")]
    ThemeParse {
        /// The theme name that failed.
        name: String,
        /// The parse error message.
        message: String,
    },
    /// A contributed command's `when` clause failed to parse; the command was registered with no
    /// `when` guard (degraded to always-available) rather than dropped.
    #[error("contributed command {id:?} has an invalid `when` clause, treated as always-available: {message}")]
    CommandWhenParse {
        /// The command id whose `when` failed.
        id: String,
        /// The parse error message.
        message: String,
    },
}
```

  In `crates/config/src/lib.rs`, re-export the parser and make `ThemeSet::insert`/`bundled` reachable by the bridge:

```rust
pub use default_theme::parse_theme;
pub use themes::ThemeSet; // already exported; ensure `insert`/`bundled` are `pub` (see below)
```

  In `crates/config/src/themes.rs`, change `pub(crate) fn bundled()` → `pub fn empty()` (a new constructor returning an empty set so the extension crate does not double-load the bundled themes) and `pub(crate) fn insert(...)` → `pub fn insert(...)`:

```rust
impl ThemeSet {
    /// Construct an EMPTY [`ThemeSet`] — no bundled themes. Used when the themes are supplied
    /// entirely by the contribution registry (the extension crate populates them), so they are
    /// not loaded twice. `bundled()` remains for `lini_config`'s own non-registry path.
    pub fn empty() -> Self {
        Self { themes: std::collections::BTreeMap::new() }
    }

    /// Insert (or overwrite) a theme by name. `pub` so the contribution bridge in `lini-extension`
    /// can populate the set from registry contributions.
    pub fn insert(&mut self, name: String, theme: crate::theme::Theme) {
        self.themes.insert(name, theme);
    }
}
```

- [ ] **Step 4: Implement `theme_set_from_contributions()`.** In `crates/extension/src/builtins/populate.rs`:

```rust
//! Bridge contributions into live Phase-5 state: build a [`lini_config::ThemeSet`] from
//! [`ThemeContribution`]s and a [`PopulatedCommands`] table from [`CommandContribution`]s.
//!
//! This is the "ThemeSet / CommandRegistry populated FROM the registry" path (spec §3.2, DoD §4.6).
//! It reuses `lini_config::parse_theme` so the contribution path and the user-`[themes]` path share
//! ONE parser, and degrades on malformed input with a [`ContributionWarning`] — never a panic.

use lini_config::{parse_theme, ThemeSet};

use crate::error::ContributionWarning;
use crate::manifest::ThemeContribution;

/// Build a [`ThemeSet`] from a slice of theme contributions, returning it alongside any non-fatal
/// [`ContributionWarning`]s. A contribution whose scope table fails to parse is SKIPPED and warned;
/// the rest are inserted in slice order (later same-name entries overwrite earlier — the registry
/// has already applied precedence, so this is just a faithful copy).
pub fn theme_set_from_contributions(
    contributions: &[ThemeContribution],
) -> (ThemeSet, Vec<ContributionWarning>) {
    let mut set = ThemeSet::empty();
    let mut warnings = Vec::new();
    for c in contributions {
        // Re-serialize the scope map to the TOML shape `parse_theme` consumes (scope = "#color").
        let toml_src: String = c
            .scopes
            .iter()
            .map(|(scope, color)| format!("{scope} = \"{color}\"\n"))
            .collect();
        match parse_theme(&toml_src) {
            Ok(theme) => set.insert(c.name.clone(), theme),
            Err(e) => warnings.push(ContributionWarning::ThemeParse {
                name: c.name.clone(),
                message: e.to_string(),
            }),
        }
    }
    set
        .themes()
        .is_empty()
        .then(|| { /* empty set is valid; caller falls back to dark via resolve() */ });
    (set, warnings)
}
```

  Add `pub mod populate;` and `pub use populate::theme_set_from_contributions;` to `crates/extension/src/builtins/mod.rs`, and `pub use error::ContributionWarning;` to `crates/extension/src/lib.rs`.

- [ ] **Step 5: Run it — Expected: PASS.**
  `cargo test -p lini-extension builtins::populate`

- [ ] **Step 6: Run the config-side regression (no double-load).** Confirm `lini_config`'s own tests still pass after the `bundled`/`insert`/`empty` visibility change.
  `cargo test -p lini-config`  → Expected: PASS

- [ ] **Step 7: Commit.**
  `git commit -m "feat(extension): populate ThemeSet from theme contributions (friendly-degrading)"`

### Task B5: Populate a `lini_commands::CommandRegistry` from command contributions

Add the second half of the bridge: turn `CommandContribution`s into a live `lini_commands::CommandRegistry`, parsing each contribution's `when` string via `lini_commands::WhenClause::parse` (the same parser the keymap uses). A malformed `when` degrades the command to always-available with a `ContributionWarning::CommandWhenParse` rather than dropping it. Registration order = contribution order = palette order.

**Files:**
- Modify: `crates/extension/src/builtins/populate.rs` (add `command_registry_from_contributions`)
- Modify: `crates/extension/Cargo.toml` (confirm `lini-commands` dep already present per charter — no change if so)
- Test: extend inline `#[cfg(test)]` in `crates/extension/src/builtins/populate.rs`

- [ ] **Step 1: Write the failing test.** The registry built from the built-in command contributions must equal the historical `build_registry` set in id, title, order, and `when`:

```rust
#[test]
fn command_registry_from_builtins_matches_frozen_set() {
    use crate::builtins::command_contributions;
    use lini_commands::{context::keys, ContextKeys};

    let (reg, warnings) = command_registry_from_contributions(&command_contributions());
    assert!(warnings.is_empty(), "built-in `when` clauses must parse: {warnings:?}");

    // Order + ids preserved.
    let ids: Vec<&str> = reg.all().map(|c| c.id.as_str()).collect();
    assert_eq!(ids[0], "workbench.saveFile");
    assert_eq!(ids.last(), Some(&"explorer.delete"));
    assert_eq!(ids.len(), 12);

    // `when` semantics preserved: editor.undo hidden with no focus, shown when editorFocused.
    let undo: lini_commands::CommandId = "editor.undo".into();
    let no_ctx = ContextKeys::new();
    assert!(
        !reg.list_for_palette(&no_ctx).iter().any(|c| c.id == undo),
        "editor.undo must be hidden when editorFocused=false"
    );
    let mut ctx = ContextKeys::new();
    ctx.set(keys::EDITOR_FOCUSED, true);
    assert!(
        reg.list_for_palette(&ctx).iter().any(|c| c.id == undo),
        "editor.undo must be visible when editorFocused=true"
    );
}

#[test]
fn malformed_when_degrades_to_always_available_and_warns() {
    use crate::manifest::CommandContribution;
    let bad = vec![CommandContribution {
        id: "x.bad".to_string(),
        title: "Bad".to_string(),
        when: Some("&& ||".to_string()), // unparseable
    }];
    let (reg, warnings) = command_registry_from_contributions(&bad);
    assert_eq!(warnings.len(), 1);
    assert!(matches!(
        &warnings[0],
        crate::error::ContributionWarning::CommandWhenParse { id, .. } if id == "x.bad"
    ));
    // Still registered, just always-available (no `when`).
    let id: lini_commands::CommandId = "x.bad".into();
    assert!(reg.get(&id).map(|c| c.when.is_none()).unwrap_or(false));
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (`command_registry_from_contributions` does not exist).
  `cargo test -p lini-extension command_registry_from`

- [ ] **Step 3: Implement `command_registry_from_contributions()`.** Append to `crates/extension/src/builtins/populate.rs`:

```rust
use lini_commands::{Command, CommandRegistry, WhenClause};

use crate::manifest::CommandContribution;

/// Build a [`CommandRegistry`] from command contributions, in slice (registration) order, returning
/// it with any non-fatal [`ContributionWarning`]s. A contribution with no `when` becomes
/// [`Command::always`]; a contribution whose `when` parses becomes [`Command::when`]; a malformed
/// `when` degrades to always-available and pushes a [`ContributionWarning::CommandWhenParse`]
/// (the command is kept, never dropped). The registry carries METADATA ONLY — dispatch stays in the
/// workbench (consistent with the `commands` charter).
pub fn command_registry_from_contributions(
    contributions: &[CommandContribution],
) -> (CommandRegistry, Vec<ContributionWarning>) {
    let mut reg = CommandRegistry::new();
    let mut warnings = Vec::new();
    for c in contributions {
        let cmd = match c.when.as_deref() {
            None => Command::always(c.id.clone(), c.title.clone()),
            Some(expr) => match WhenClause::parse(expr) {
                Ok(clause) => Command::when(c.id.clone(), c.title.clone(), clause),
                Err(e) => {
                    warnings.push(ContributionWarning::CommandWhenParse {
                        id: c.id.clone(),
                        message: e.to_string(),
                    });
                    Command::always(c.id.clone(), c.title.clone())
                }
            },
        };
        reg.register(cmd);
    }
    (reg, warnings)
}
```

- [ ] **Step 4: Run it — Expected: PASS.**
  `cargo test -p lini-extension command_registry_from`

- [ ] **Step 5: Commit.**
  `git commit -m "feat(extension): populate CommandRegistry from command contributions"`

### Task B6: Wire the binary + workbench to build live state FROM the registry

Replace the two direct-construction sites — `Config::load`'s `ThemeSet::bundled()` path and `workbench::Workbench::new`'s `build_registry()` call — with the registry-populated path, so the running editor's themes and commands come *through* the contribution registry. The binary builds `builtin_registry()` once at boot, derives the live `ThemeSet` + `CommandRegistry` from it, and hands them to `Config` / `Workbench`. The `DispatchTable` (workbench-owned, GPUI dispatch) is unchanged — only the metadata source moves.

**Files:**
- Modify: `crates/workbench/src/workbench.rs` (`Workbench::new` accepts an injected `CommandRegistry`; falls back to `build_registry()` only in tests)
- Modify: `crates/workbench/src/commands_setup.rs` (keep `build_registry` as a thin shim over `extension::builtins::command_registry_from_contributions(&command_contributions())` so existing tests + the dispatch-table parity tests keep passing)
- Modify: `crates/workbench/Cargo.toml` (add `lini-extension = { path = "../extension" }` — L5 → L3, allowed per the workbench charter's "all services + editor + extension" line; preflight already permits `workbench → extension`)
- Modify: `crates/lini/src/main.rs` (build `builtin_registry()`, populate `ThemeSet` + `CommandRegistry`, inject)
- Modify: `crates/lini/Cargo.toml` (add `lini-extension` dep)
- Test: extend `crates/workbench/src/commands_setup.rs` tests (shim parity)

- [ ] **Step 1: Write the failing shim-parity test.** Assert `build_registry()` (now backed by contributions) is identical to the frozen expectation — same ids, titles, order, `when`:

```rust
#[test]
fn build_registry_is_backed_by_contributions_unchanged() {
    let reg = build_registry();
    let rows: Vec<(&str, &str, bool)> = reg
        .all()
        .map(|c| (c.id.as_str(), c.title.as_str(), c.when.is_some()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("workbench.saveFile", "Save File", false),
            ("workbench.toggleSidebar", "Toggle Sidebar", false),
            ("workbench.quickOpen", "Quick Open\u{2026}", false),
            ("workbench.commandPalette", "Command Palette\u{2026}", false),
            ("workbench.focusSearch", "Search in Files", false),
            ("splits.splitRight", "Split Right", false),
            ("splits.splitDown", "Split Down", false),
            ("splits.closePane", "Close Pane", false),
            ("pane.closeActiveTab", "Close Tab", false),
            ("editor.undo", "Undo", true),
            ("editor.redo", "Redo", true),
            ("explorer.delete", "Delete Selected", false),
        ],
    );
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (the test is new; `build_registry` not yet contribution-backed, but `lini-extension` is not yet a dep so it will not compile).
  `cargo test -p lini-workbench build_registry_is_backed_by_contributions_unchanged`

- [ ] **Step 3: Add the dep and re-implement `build_registry` as a shim.** Add to `crates/workbench/Cargo.toml`:

```toml
lini-extension = { path = "../extension" }
```

  In `crates/workbench/src/commands_setup.rs`, replace the body of `build_registry` (keep the signature, the `CMD_*` consts, the doc, and `build_dispatch_table` exactly as-is):

```rust
pub fn build_registry() -> CommandRegistry {
    let (registry, warnings) = lini_extension::builtins::command_registry_from_contributions(
        &lini_extension::builtins::command_contributions(),
    );
    for w in &warnings {
        // Built-in contributions are statically valid; a warning here is a build-time regression.
        debug_assert!(false, "built-in command contribution warning: {w}");
        eprintln!("[lini-workbench] built-in command contribution warning: {w}");
    }
    registry
}
```

- [ ] **Step 4: Run it — Expected: PASS.**
  `cargo test -p lini-workbench build_registry_is_backed_by_contributions_unchanged && cargo test -p lini-workbench commands_setup`

- [ ] **Step 5: Inject the registry-populated `ThemeSet` + `CommandRegistry` from the binary.** In `crates/workbench/src/workbench.rs`, add a `CommandRegistry` parameter to `Workbench::new` (or, to keep the test ergonomics, a `Workbench::new_with_registry(provider, root, command_registry, window, cx)` and make `new` delegate with `build_registry()`):

```rust
impl Workbench {
    /// Construct a workbench with an explicitly-injected command registry (built from the
    /// contribution registry by the binary). `Workbench::new` delegates here with the built-in
    /// set, so tests and the binary share one construction path.
    pub fn new_with_registry(
        provider: Arc<dyn FileSystemProvider>,
        root: PathBuf,
        command_registry: CommandRegistry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // ... existing body, but use the passed `command_registry` instead of `build_registry()` ...
    }

    pub fn new(
        provider: Arc<dyn FileSystemProvider>,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_registry(provider, root, build_registry(), window, cx)
    }
}
```

  In `crates/lini/src/main.rs`, build the registry and populate both live structures before mounting (add `lini-extension` to `crates/lini/Cargo.toml`):

```rust
use lini_extension::builtins::{
    builtin_registry, command_registry_from_contributions, theme_set_from_contributions,
};

// ... after `load_config(...)` returns `config` ...
let registry = builtin_registry();
let (theme_set, theme_warnings) = theme_set_from_contributions(registry.themes());
for w in &theme_warnings {
    eprintln!("lini: contribution warning: {w}");
}
let (command_registry, cmd_warnings) = command_registry_from_contributions(registry.commands());
for w in &cmd_warnings {
    eprintln!("lini: contribution warning: {w}");
}
// Hand the registry-built ThemeSet to the config so `config.themes()` reflects the registry.
let config = config.with_theme_set(theme_set);
```

  And pass `command_registry` into `Workbench::new_with_registry(...)` inside the window closure (replacing `Workbench::new(...)`). Add a `Config::with_theme_set(mut self, set: ThemeSet) -> Self` consuming-builder in `crates/config/src/schema.rs` (it wraps the existing `set_theme_set`):

```rust
impl Config {
    /// Replace this config's theme set with one built from the contribution registry, returning
    /// `self` for chaining. Used by the binary so `themes()` reflects the registry, not just the
    /// bundled set. The active-theme name is re-validated lazily by `theme()` (dark fallback).
    pub fn with_theme_set(mut self, set: ThemeSet) -> Self {
        self.set_theme_set(set);
        self
    }
}
```

- [ ] **Step 6: Run the full workbench + binary build — Expected: PASS.**
  `cargo test -p lini-workbench && cargo build -p lini`

- [ ] **Step 7: Commit.**
  `git commit -m "feat(workbench): build live ThemeSet + CommandRegistry from the contribution registry"`

### Task B7: Regression gate — no theme/command drift, in the Phase-6 DoD module [REVIEW]

The DoD §4.6 acceptance test: assert the themes and commands present *after* the built-ins-as-contributions change are byte-for-byte the same as a pre-change oracle. The oracle is the historical hand-written set captured as a frozen table; the actual is the registry-populated live state. This lives in the Phase-6 DoD module (`integration_phase6.rs`) so it runs in the same gate as the other Phase-6 acceptance items, and is a headless `lini-extension` unit test for the pure-state portion (no GPUI needed for theme/command parity).

**Files:**
- Modify: `crates/extension/src/builtins/populate.rs` (add the no-drift regression test — pure, headless)
- Modify: `crates/workbench/src/integration_phase6.rs` (add a `built_ins_as_contributions_no_drift` gate entry that calls the pure oracle + asserts `config.themes()` parity through an assembled `Config`)
- Test: as above

- [ ] **Step 1: Write the failing pure no-drift test** in `crates/extension/src/builtins/populate.rs`. The oracle reconstructs the OLD `ThemeSet::bundled()` and the OLD `build_registry` list independently and asserts equality with the registry-driven path:

```rust
#[test]
fn no_theme_drift_vs_bundled_oracle() {
    use crate::builtins::theme_contributions;
    use lini_config::ThemeSet;

    // Oracle: the pre-change bundled set.
    let oracle = ThemeSet::bundled();
    // Actual: built from contributions through the registry path.
    let (actual, warnings) = theme_set_from_contributions(&theme_contributions());
    assert!(warnings.is_empty());

    // Same theme names.
    let oracle_names: Vec<&String> = oracle.themes().keys().collect();
    let actual_names: Vec<&String> = actual.themes().keys().collect();
    assert_eq!(oracle_names, actual_names, "theme NAME set drifted");

    // Same per-theme style count (color-faithful round-trip through parse_theme).
    for name in oracle.themes().keys() {
        let (o, _) = oracle.resolve(name);
        let (a, _) = actual.resolve(name);
        assert_eq!(o.style_count(), a.style_count(), "theme {name:?} drifted in style count");
    }
}

#[test]
fn no_command_drift_vs_handwritten_oracle() {
    use crate::builtins::command_contributions;

    // Oracle: the pre-change hand-written (id, title, when-present) list.
    const ORACLE: &[(&str, &str, bool)] = &[
        ("workbench.saveFile", "Save File", false),
        ("workbench.toggleSidebar", "Toggle Sidebar", false),
        ("workbench.quickOpen", "Quick Open\u{2026}", false),
        ("workbench.commandPalette", "Command Palette\u{2026}", false),
        ("workbench.focusSearch", "Search in Files", false),
        ("splits.splitRight", "Split Right", false),
        ("splits.splitDown", "Split Down", false),
        ("splits.closePane", "Close Pane", false),
        ("pane.closeActiveTab", "Close Tab", false),
        ("editor.undo", "Undo", true),
        ("editor.redo", "Redo", true),
        ("explorer.delete", "Delete Selected", false),
    ];
    let (reg, warnings) = command_registry_from_contributions(&command_contributions());
    assert!(warnings.is_empty());
    let actual: Vec<(&str, &str, bool)> = reg
        .all()
        .map(|c| (c.id.as_str(), c.title.as_str(), c.when.is_some()))
        .collect();
    assert_eq!(actual, ORACLE.to_vec(), "command set drifted from the pre-change oracle");
}
```

- [ ] **Step 2: Run it — Expected: FAIL** (only if `ThemeSet::bundled` was made non-`pub`; if it remains `pub(crate)` the oracle must use a test-only re-export — add `#[cfg(test)] pub use crate::themes::ThemeSet;` exposure or call `ThemeSet::bundled()` via a `pub(crate)` test helper. With B4's change `bundled()` stays available to `lini_config`'s own crate; for the cross-crate oracle, gate it behind a `testing` feature on `lini-config` that re-exports `bundled` — declared in B4). Run:
  `cargo test -p lini-extension no_theme_drift_vs_bundled_oracle no_command_drift_vs_handwritten_oracle`

- [ ] **Step 3: Make the oracle reachable.** Add to `crates/config/Cargo.toml` a `testing` feature and gate a `pub` bundled-set accessor:

```toml
[features]
testing = []
```

  In `crates/config/src/themes.rs`:

```rust
impl ThemeSet {
    /// Test-only: the pre-registry bundled set (`dark` + `light`), for cross-crate no-drift oracles.
    #[cfg(feature = "testing")]
    pub fn bundled_for_test() -> Self {
        Self::bundled()
    }
}
```

  Use `ThemeSet::bundled_for_test()` in the Step-1 oracle, and add `lini-config = { path = "../config", features = ["testing"] }` under `[dev-dependencies]` of `crates/extension/Cargo.toml`.

- [ ] **Step 4: Run it — Expected: PASS.**
  `cargo test -p lini-extension no_theme_drift no_command_drift`

- [ ] **Step 5: Add the workbench-side DoD gate entry.** In `crates/workbench/src/integration_phase6.rs`, add a test that assembles a `Config` through the binary's registry path and asserts `config.themes()` still contains exactly `dark` + `light` and that an assembled `Workbench`'s command palette lists the same always-available built-ins as before (driven via the existing `#[cfg(test)]` accessors, mirroring `integration_phase5.rs`):

```rust
#[gpui::test]
fn built_ins_as_contributions_no_drift(cx: &mut TestAppContext) {
    use lini_extension::builtins::{builtin_registry, command_registry_from_contributions, theme_set_from_contributions};

    // Themes: registry path yields exactly the bundled names.
    let reg = builtin_registry();
    let (theme_set, tw) = theme_set_from_contributions(reg.themes());
    assert!(tw.is_empty());
    assert!(theme_set.themes().contains_key("dark"));
    assert!(theme_set.themes().contains_key("light"));

    // Commands: an assembled workbench (registry-injected) lists the always-available built-ins.
    let (command_registry, cw) = command_registry_from_contributions(reg.commands());
    assert!(cw.is_empty());
    let (provider, root) = super::test_workspace(cx); // existing harness helper
    let wb = cx.new_window_entity(|window, cx| {
        Workbench::new_with_registry(provider, root, command_registry, window, cx)
    });
    cx.run_until_parked();
    wb.read_with(cx, |wb, _| {
        let ctx = lini_commands::ContextKeys::new();
        let ids: Vec<&str> = wb
            .command_registry()
            .list_for_palette(&ctx)
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert!(ids.contains(&"workbench.saveFile"));
        assert!(ids.contains(&"workbench.commandPalette"));
        // editor.undo is editor-gated → absent with no focus context (no drift in `when`).
        assert!(!ids.contains(&"editor.undo"));
    });
}
```

  (If `Workbench` lacks a `#[cfg(test)] command_registry()` accessor, add one next to the existing `search_panel()`/`quick_open()` accessors — single-line getter.)

- [ ] **Step 6: Run the DoD gate — Expected: PASS.**
  `cargo test -p lini-workbench built_ins_as_contributions_no_drift`

- [ ] **Step 7: Commit.**
  `git commit -m "test(extension): regression gate — built-ins-as-contributions, zero theme/command drift"`

### Task B8: Add `extension` to coverage `PURE_CRATES` + reconcile the config charter delta

Lock the governance side: `extension` is a PURE_CRATE (≥90% headless coverage), and the `lini_config` visibility/feature changes from B4/B7 are recorded in the config charter so the next agent does not "fix" them back.

**Files:**
- Modify: `xtask/src/coverage.rs` (add `"extension"` to `PURE_CRATES`)
- Modify: `crates/config/AGENTS.md` (note the new `pub` `ThemeSet::insert`/`empty`, `parse_theme` re-export, and the `testing` feature, and *why* — registry population by `lini-extension`)
- Modify: `crates/extension/AGENTS.md` (add a "Built-ins as contributions" patterns section describing B1–B7's seam)
- Test: `cargo xtask preflight` (governance) — no new test code

- [ ] **Step 1: Add `extension` to `PURE_CRATES`.** In `xtask/src/coverage.rs`:

```rust
const PURE_CRATES: &[&str] = &[
    "core", "text", "fs", "config", "syntax", "search", "commands", "extension",
];
```

- [ ] **Step 2: Record the config charter delta.** In `crates/config/AGENTS.md`, under "How to extend" / "Public API contract", add a one-paragraph note: `ThemeSet::insert`/`empty` and `parse_theme` are `pub` (and the `testing` feature exposes `bundled_for_test`) **specifically** so `lini-extension` can populate a `ThemeSet` from registry theme contributions (Phase 6, built-ins-as-contributions); the bundled-set path (`ThemeSet::bundled`) remains for `lini_config`'s own non-registry callers.

- [ ] **Step 3: Document the seam in the extension charter.** In `crates/extension/AGENTS.md`, add a "Built-ins as contributions" subsection: `builtins::{theme_contributions, command_contributions, builtin_registry}` are the built-in contribution sources; `builtins::{theme_set_from_contributions, command_registry_from_contributions}` are the one-way bridges into Phase-5 `ThemeSet`/`CommandRegistry`; the binary owns wiring; `ContributionWarning` is the friendly-degrading warning surface (mirrors `ConfigWarning`); keymaps/languages are declared-but-not-yet-wired (themes+commands are the v1 proof).

- [ ] **Step 4: Run the gate — Expected: PASS** (coverage recognizes `extension`; preflight clean; no unwrap/missing_docs).
  `cargo xtask check`

- [ ] **Step 5: Commit.**
  `git commit -m "chore(extension): add extension to PURE_CRATES + reconcile config/extension charters"`

**Gate after every task:** `cargo xtask check` (fmt + clippy + test + preflight).

Scope covered: This workstream satisfies spec §4 DoD item **6** in full (bundled themes + the built-in command set load through the contribution registry; `ThemeSet`/`CommandRegistry` are populated from it; B7's regression gate asserts the same themes/commands are present as before — zero drift). It contributes to DoD item **1** (`extension` added to `PURE_CRATES` coverage, B8) and DoD item **9** (the `integration_phase6.rs` no-drift gate entry, B7). It explicitly does NOT touch the WIT host, capability gating, activation, the sandbox limits, or the example extension (Workstreams H/S/X) — keymaps/languages remain declared-loadable-as-contributions but unwired, per §3.2's "themes + commands are the v1 proof."


---

## Workstream C: Chrome — status bar, buffer-local find (⌘F), AccessKit a11y

This workstream lands the three user-facing chrome surfaces of Phase 6 — a status bar rendering cursor `line:col` + active language + host-contributed items, a per-pane buffer-local find bar (⌘F) reusing `lini-search`'s matcher with next/prev + count + cancel-on-keystroke + decoration-path highlights, and AccessKit roles+labels across the core chrome asserted headlessly — and folds them into the Phase-6 DoD gate. Every task is `cargo xtask check`-gated and pure-TDD; nothing here introduces an upward crate edge (all work is in `lini-workbench` (L5) plus a data-only line in `lini-commands`' bundled keymap).

---

### Task C1: Status-bar model — `StatusModel` (cursor `line:col` + language + contributed items)

A headless, GPU-free model that the status-bar element renders. It holds the live cursor `Point` (1-based `line:col`), the active language label, and an **ordered, dedup-by-id** list of host-contributed items (the `HostStatusBar::set_item` sink, workstream S supplies the trait; here we build the workbench-side store it writes through). Pure logic so it is unit-testable without a window.

**Files:**
- Create: `crates/workbench/src/status_bar.rs`
- Modify: `crates/workbench/src/lib.rs` (add `pub mod status_bar;` + re-exports)

- [ ] **Step 1: Write the failing test for the model.** Append to a new `crates/workbench/src/status_bar.rs`:
  ```rust
  //! `status_bar` — the workbench status-bar model + element (Phase 6, spec §3.5).
  //!
  //! `StatusModel` is the GPU-free data behind the bar: the cursor `line:col`, the active
  //! language label, and the ordered set of host-contributed items (`set-status-item`, §3.3).
  //! It is pure so it is unit-testable headlessly; `StatusBarElement` (Task C2) renders it.

  use lini_core::Point;

  /// A single host-contributed status-bar item: a stable `id` plus its current `text`.
  ///
  /// Items render right-of the built-in cursor/language segments, in first-insertion order.
  /// Re-setting an existing `id` updates its `text` in place (no reorder) — so a live counter
  /// (the `word-count` example) does not jitter as it updates.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct StatusItem {
      /// Stable contribution id (e.g. `"word-count.count"`); unique within the bar.
      pub id: String,
      /// The text the guest set via `set-status-item`.
      pub text: String,
  }

  /// The status-bar model: cursor position, active language, contributed items.
  #[derive(Debug, Clone, Default)]
  pub struct StatusModel {
      /// 1-based cursor line (`Point.row + 1`); `None` when no editor is focused.
      line: Option<u32>,
      /// 1-based cursor column (`Point.col + 1`); `None` when no editor is focused.
      col: Option<u32>,
      /// Active language label (e.g. `"Rust"`), or `None` for plain text / no editor.
      language: Option<String>,
      /// Host-contributed items, in first-insertion order, deduped by `id`.
      items: Vec<StatusItem>,
  }

  impl StatusModel {
      /// An empty model: no cursor, no language, no items.
      pub fn new() -> Self {
          Self::default()
      }

      /// Set the cursor from a 0-based `Point`, converting to the 1-based `line:col` shown.
      pub fn set_cursor(&mut self, head: Point) {
          self.line = Some(head.row.saturating_add(1) as u32);
          self.col = Some(head.col.saturating_add(1) as u32);
      }

      /// Clear the cursor (no editor focused).
      pub fn clear_cursor(&mut self) {
          self.line = None;
          self.col = None;
      }

      /// Set the active-language label (`None` ⇒ plain text / hidden).
      pub fn set_language(&mut self, language: Option<String>) {
          self.language = language;
      }

      /// The rendered cursor segment, e.g. `"Ln 12, Col 4"`, or `None` when no editor is focused.
      pub fn cursor_text(&self) -> Option<String> {
          match (self.line, self.col) {
              (Some(l), Some(c)) => Some(format!("Ln {l}, Col {c}")),
              _ => None,
          }
      }

      /// The active-language label, if any.
      pub fn language(&self) -> Option<&str> {
          self.language.as_deref()
      }

      /// Insert or update a contributed item (the `set-status-item` sink). A new `id` is
      /// appended; an existing `id` updates its `text` in place without reordering.
      pub fn set_item(&mut self, id: impl Into<String>, text: impl Into<String>) {
          let id = id.into();
          let text = text.into();
          if let Some(existing) = self.items.iter_mut().find(|it| it.id == id) {
              existing.text = text;
          } else {
              self.items.push(StatusItem { id, text });
          }
      }

      /// Remove a contributed item by id (e.g. when a guest deactivates); no-op if absent.
      pub fn remove_item(&mut self, id: &str) {
          self.items.retain(|it| it.id != id);
      }

      /// The contributed items in render order (first-insertion).
      pub fn items(&self) -> &[StatusItem] {
          &self.items
      }
  }

  #[cfg(test)]
  mod tests {
      use super::*;
      use lini_core::Point;

      #[test]
      fn cursor_text_is_one_based_and_formatted() {
          let mut m = StatusModel::new();
          assert_eq!(m.cursor_text(), None, "no cursor before any editor focus");
          m.set_cursor(Point { row: 11, col: 3 });
          assert_eq!(
              m.cursor_text().as_deref(),
              Some("Ln 12, Col 4"),
              "0-based Point (11,3) must render as 1-based Ln 12, Col 4"
          );
          m.clear_cursor();
          assert_eq!(m.cursor_text(), None, "clearing the cursor hides the segment");
      }

      #[test]
      fn set_item_appends_then_updates_in_place() {
          let mut m = StatusModel::new();
          m.set_item("word-count.count", "0 words");
          m.set_item("lsp.status", "ready");
          m.set_item("word-count.count", "42 words"); // update existing — no reorder
          assert_eq!(
              m.items(),
              &[
                  StatusItem { id: "word-count.count".into(), text: "42 words".into() },
                  StatusItem { id: "lsp.status".into(), text: "ready".into() },
              ],
              "an existing id updates text in place and keeps first-insertion order"
          );
          m.remove_item("lsp.status");
          assert_eq!(m.items().len(), 1, "remove_item drops the item by id");
      }

      #[test]
      fn language_label_roundtrips() {
          let mut m = StatusModel::new();
          assert_eq!(m.language(), None);
          m.set_language(Some("Rust".into()));
          assert_eq!(m.language(), Some("Rust"));
          m.set_language(None);
          assert_eq!(m.language(), None);
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (module not yet wired into `lib.rs`, so it does not compile/run):
  `cargo test -p lini-workbench status_bar::tests`
- [ ] **Step 3: Wire the module.** In `crates/workbench/src/lib.rs`, add after `pub mod split;`:
  ```rust
  pub mod status_bar;
  ```
  and add to the re-export block (after the `split::` re-export):
  ```rust
  pub use status_bar::{StatusItem, StatusModel};
  ```
  (The model code from Step 1 already compiles; `lini_core::Point` is available — `lini-workbench` already depends on `lini-core` transitively via `lini-editor`/`lini-text`. If the direct dep is missing, add `lini-core = { workspace = true }` to `crates/workbench/Cargo.toml` `[dependencies]`.)
- [ ] **Step 4: Run it — Expected: PASS:**
  `cargo test -p lini-workbench status_bar::tests`
- [ ] **Step 5: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(workbench): status-bar model (cursor line:col + language + contributed items)"`

---

### Task C2: `StatusBarElement` — a virtualizing-free GPUI element rendering the model

A custom GPUI `Element` (mirroring `ExplorerElement`'s identity-less, shape-in-`prepaint`/draw-in-`paint` model) that renders the `StatusModel` left-to-right: `Ln L, Col C` · language · contributed items. Bounded item count, so no virtualization. Carries its `a11y_role()` = `Role::Group` (Task C7 asserts it). The view that owns the model and mounts this element lands in Task C3.

**Files:**
- Modify: `crates/workbench/src/status_bar.rs` (add `StatusBarElement`)

- [ ] **Step 1: Write the failing draw test.** Append to `crates/workbench/src/status_bar.rs` inside a new `#[cfg(test)] mod element_tests`:
  ```rust
  #[cfg(test)]
  mod element_tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use gpui::{px, size, AvailableSpace, Element, TestAppContext};
      use lini_core::Point;

      #[gpui::test]
      fn element_draws_segments_without_panic(cx: &mut TestAppContext) {
          let mut model = StatusModel::new();
          model.set_cursor(Point { row: 0, col: 0 });
          model.set_language(Some("Rust".into()));
          model.set_item("word-count.count", "3 words");

          let (_view, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
          let space = size(
              AvailableSpace::Definite(px(800.0)),
              AvailableSpace::Definite(px(24.0)),
          );
          // The real request_layout → prepaint → paint path; must not panic.
          let model_rc = std::rc::Rc::new(model);
          vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _c| {
              StatusBarElement::new(model_rc.clone())
          });
      }

      #[test]
      fn element_reports_group_role_for_a11y() {
          // The status bar is an a11y landmark group (Task C7 asserts via the chrome roster).
          let el = StatusBarElement::new(std::rc::Rc::new(StatusModel::new()));
          assert_eq!(el.a11y_role(), Some(gpui::Role::Group));
      }

      #[test]
      fn segments_join_built_in_then_items() {
          let mut model = StatusModel::new();
          model.set_cursor(Point { row: 4, col: 1 });
          model.set_language(Some("Markdown".into()));
          model.set_item("word-count.count", "12 words");
          assert_eq!(
              StatusBarElement::segments(&model),
              vec![
                  "Ln 5, Col 2".to_string(),
                  "Markdown".to_string(),
                  "12 words".to_string(),
              ],
              "segments render cursor, then language, then contributed items in order"
          );
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (`StatusBarElement` undefined):
  `cargo test -p lini-workbench status_bar::element_tests`
- [ ] **Step 3: Implement the element.** Append to `crates/workbench/src/status_bar.rs` (above the test modules):
  ```rust
  use gpui::{
      App, Bounds, Element, Font, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId,
      Pixels, Role, ShapedLine, Style, TextAlign, TextRun, Window,
  };

  /// Status-bar chrome colors (chrome consts, not theme lookups — mirrors `ExplorerElement`).
  const STATUS_FG: Hsla = Hsla { h: 0.0, s: 0.0, l: 0.78, a: 1.0 };
  /// Font size of the status bar text, in logical px.
  const STATUS_FONT_PX: f32 = 12.0;
  /// Gap painted between adjacent segments, in logical px.
  const SEGMENT_GAP_PX: f32 = 16.0;

  /// A non-virtualizing GPUI element rendering a [`StatusModel`] left-to-right.
  ///
  /// Identity-less like `ExplorerElement` (`id() -> None`); durable state lives in the view's
  /// model. Item count is bounded so every segment is shaped each frame — O(visible) trivially.
  pub struct StatusBarElement {
      model: std::rc::Rc<StatusModel>,
  }

  impl StatusBarElement {
      /// Build an element over the shared status model.
      pub fn new(model: std::rc::Rc<StatusModel>) -> Self {
          Self { model }
      }

      /// The ordered text segments: cursor (if any), language (if any), then contributed items.
      pub fn segments(model: &StatusModel) -> Vec<String> {
          let mut segs = Vec::new();
          if let Some(c) = model.cursor_text() {
              segs.push(c);
          }
          if let Some(l) = model.language() {
              segs.push(l.to_string());
          }
          for it in model.items() {
              segs.push(it.text.clone());
          }
          segs
      }

      fn font() -> Font {
          Font::default()
      }
  }

  impl IntoElement for StatusBarElement {
      type Element = Self;
      fn into_element(self) -> Self::Element {
          self
      }
  }

  /// Per-frame shaped state.
  pub struct StatusPrepaint {
      shaped: Vec<ShapedLine>,
  }

  impl Element for StatusBarElement {
      type RequestLayoutState = ();
      type PrepaintState = StatusPrepaint;

      fn id(&self) -> Option<gpui::ElementId> {
          None
      }

      fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
          None
      }

      /// The status bar is an a11y landmark group (spec §3.6); v1 reports the role only.
      fn a11y_role(&self) -> Option<Role> {
          Some(Role::Group)
      }

      fn request_layout(
          &mut self,
          _id: Option<&GlobalElementId>,
          _inspector_id: Option<&InspectorElementId>,
          window: &mut Window,
          cx: &mut App,
      ) -> (LayoutId, Self::RequestLayoutState) {
          let style = Style {
              size: gpui::Size::full(),
              ..Default::default()
          };
          (window.request_layout(style, [], cx), ())
      }

      fn prepaint(
          &mut self,
          _id: Option<&GlobalElementId>,
          _inspector_id: Option<&InspectorElementId>,
          _bounds: Bounds<Pixels>,
          _request: &mut Self::RequestLayoutState,
          window: &mut Window,
          _cx: &mut App,
      ) -> Self::PrepaintState {
          let font = Self::font();
          let shaped = Self::segments(&self.model)
              .into_iter()
              .map(|seg| {
                  let runs = if seg.is_empty() {
                      Vec::new()
                  } else {
                      vec![TextRun {
                          len: seg.len(),
                          font: font.clone(),
                          color: STATUS_FG,
                          background_color: None,
                          underline: None,
                          strikethrough: None,
                      }]
                  };
                  window.text_system().shape_line(
                      gpui::SharedString::from(seg),
                      Pixels::from(STATUS_FONT_PX),
                      &runs,
                      None,
                  )
              })
              .collect();
          StatusPrepaint { shaped }
      }

      fn paint(
          &mut self,
          _id: Option<&GlobalElementId>,
          _inspector_id: Option<&InspectorElementId>,
          bounds: Bounds<Pixels>,
          _request: &mut Self::RequestLayoutState,
          prepaint: &mut Self::PrepaintState,
          window: &mut Window,
          cx: &mut App,
      ) {
          let mut x = bounds.origin.x;
          let row_height = bounds.size.height;
          for line in &prepaint.shaped {
              if let Err(e) = line.paint(
                  gpui::point(x, bounds.origin.y),
                  row_height,
                  TextAlign::Left,
                  None,
                  window,
                  cx,
              ) {
                  log_paint_error(&e);
              }
              x += line.width + Pixels::from(SEGMENT_GAP_PX);
          }
      }
  }

  /// Log a segment-paint error without panicking (AGENTS.md no-`unwrap` on the draw path).
  fn log_paint_error(_e: &impl std::fmt::Display) {
      #[cfg(not(test))]
      eprintln!("status_bar: segment paint failed (skipped): {_e}");
  }
  ```

- [ ] **Step 4: Run it — Expected: PASS:**
  `cargo test -p lini-workbench status_bar`
- [ ] **Step 5: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(workbench): StatusBarElement renders cursor/language/contributed segments"`

---

### Task C3: `StatusBarView` — owns the model, follows the active editor's cursor + language, exposes the contributed-item sink

A GPUI view holding the `Entity<StatusModel>` (so the host's `set-status-item` sink and the active-editor cursor both write through one entity). It subscribes to the focused editor's selection so the cursor segment updates live, derives the language from the active document, and renders `StatusBarElement`. The host-side `HostStatusBar` impl (workstream S) calls `StatusBarView::set_item`.

**Files:**
- Modify: `crates/workbench/src/status_bar.rs` (add `StatusBarView`)
- Modify: `crates/workbench/src/lib.rs` (re-export `StatusBarView`)

- [ ] **Step 1: Write the failing view test.** Append a `#[cfg(test)] mod view_tests` to `crates/workbench/src/status_bar.rs`:
  ```rust
  #[cfg(test)]
  mod view_tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use gpui::TestAppContext;
      use lini_core::Point;

      #[gpui::test]
      fn view_reflects_cursor_language_and_contributed_items(cx: &mut TestAppContext) {
          let (view, vcx) = cx.add_window_view(|_w, c| StatusBarView::new(c));

          // Active editor reports a cursor at (row 7, col 2) and language Rust.
          view.update(vcx, |v, cx| {
              v.update_cursor(Point { row: 7, col: 2 }, cx);
              v.set_language(Some("Rust".into()), cx);
          });
          vcx.run_until_parked();
          view.read_with(vcx, |v, cx| {
              let m = v.model().read(cx);
              assert_eq!(m.cursor_text().as_deref(), Some("Ln 8, Col 3"));
              assert_eq!(m.language(), Some("Rust"));
          });

          // The host-mediated `set-status-item` sink writes through the same model entity.
          view.update(vcx, |v, cx| v.set_item("word-count.count", "5 words", cx));
          vcx.run_until_parked();
          view.read_with(vcx, |v, cx| {
              assert_eq!(
                  v.model().read(cx).items(),
                  &[StatusItem { id: "word-count.count".into(), text: "5 words".into() }]
              );
          });
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (`StatusBarView` undefined):
  `cargo test -p lini-workbench status_bar::view_tests`
- [ ] **Step 3: Implement the view.** Append to `crates/workbench/src/status_bar.rs`:
  ```rust
  use gpui::{Context, Entity, ParentElement, Render, Styled};
  use lini_core::Point;

  /// The status-bar view: owns the [`StatusModel`] entity and renders [`StatusBarElement`].
  ///
  /// The workbench wires `update_cursor`/`set_language` from the focused editor's selection +
  /// active document, and the host's `HostStatusBar` impl (workstream S) calls `set_item`. All
  /// three write through the single `model` entity, so the rendered bar is always consistent.
  pub struct StatusBarView {
      model: Entity<StatusModel>,
  }

  impl StatusBarView {
      /// Build a status-bar view over a fresh, empty model.
      pub fn new(cx: &mut Context<Self>) -> Self {
          Self {
              model: cx.new(|_| StatusModel::new()),
          }
      }

      /// The backing model entity (the host sink + cursor updates share it).
      pub fn model(&self) -> &Entity<StatusModel> {
          &self.model
      }

      /// Update the cursor segment from the active editor's primary selection head (0-based).
      pub fn update_cursor(&self, head: Point, cx: &mut Context<Self>) {
          self.model.update(cx, |m, _| m.set_cursor(head));
          cx.notify();
      }

      /// Clear the cursor (no editor focused).
      pub fn clear_cursor(&self, cx: &mut Context<Self>) {
          self.model.update(cx, |m, _| m.clear_cursor());
          cx.notify();
      }

      /// Set the active-language label.
      pub fn set_language(&self, language: Option<String>, cx: &mut Context<Self>) {
          self.model.update(cx, |m, _| m.set_language(language));
          cx.notify();
      }

      /// The host-mediated contributed-item sink (`set-status-item`, §3.3).
      pub fn set_item(&self, id: impl Into<String>, text: impl Into<String>, cx: &mut Context<Self>) {
          self.model.update(cx, |m, _| m.set_item(id, text));
          cx.notify();
      }

      /// Remove a contributed item by id.
      pub fn remove_item(&self, id: &str, cx: &mut Context<Self>) {
          self.model.update(cx, |m, _| m.remove_item(id));
          cx.notify();
      }
  }

  impl Render for StatusBarView {
      fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
          let model = std::rc::Rc::new(self.model.read(cx).clone());
          gpui::div()
              .id("status-bar")
              .role(Role::Group)
              .aria_label("Status bar")
              .h(Pixels::from(STATUS_BAR_HEIGHT_PX))
              .w_full()
              .px(Pixels::from(8.0))
              .child(StatusBarElement::new(model))
      }
  }

  /// Height of the status bar in logical px.
  pub const STATUS_BAR_HEIGHT_PX: f32 = 24.0;
  ```
  Add `StatefulInteractiveElement` to the `use gpui::{...}` line that imports `Styled`/`ParentElement` so `.role()`/`.aria_label()` resolve (i.e. `use gpui::{... ParentElement, Render, StatefulInteractiveElement, Styled};`).
- [ ] **Step 4: Re-export.** In `crates/workbench/src/lib.rs`, extend the status-bar re-export:
  ```rust
  pub use status_bar::{StatusBarView, StatusItem, StatusModel, STATUS_BAR_HEIGHT_PX};
  ```
- [ ] **Step 5: Run it — Expected: PASS:**
  `cargo test -p lini-workbench status_bar`
- [ ] **Step 6: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(workbench): StatusBarView — model entity, live cursor/language, host item sink"`

---

### Task C4: Buffer-local find engine — `FindState` over a single buffer (literal + regex, next/prev, count)

The headless heart of ⌘F: given the active buffer's text + a `Query` (reusing `lini_search::{Query, QueryKind}`), compute the **byte ranges** of every match in-buffer, track the active index (next/prev with wraparound), and expose the match count — all pure, no window, no project walk. Literal queries are regex-escaped; regex queries use `regex` directly (same mapping `ContentSearch::build_matcher` uses, but over one in-memory string). This is the matcher reuse the spec calls for (§3.5) without ripgrep's directory walk.

**Files:**
- Create: `crates/workbench/src/find.rs`
- Modify: `crates/workbench/src/lib.rs` (`pub mod find;` + re-exports)
- Modify: `crates/workbench/Cargo.toml` (ensure `regex = { workspace = true }` in `[dependencies]`)

- [ ] **Step 1: Write the failing test for the engine.** Create `crates/workbench/src/find.rs`:
  ```rust
  //! `find` — buffer-local find (⌘F, spec §3.5, P6-D5/D12).
  //!
  //! `FindState` computes match byte-ranges over the ACTIVE buffer's text (no project walk —
  //! that is ⌘⇧F from Phase 5), reusing `lini_search`'s `Query`/`QueryKind` literal+regex
  //! semantics over one in-memory string. It tracks next/prev with wraparound and the match
  //! count. `FindView` (Task C5) drives it from keystrokes and paints highlights through the
  //! editor's decoration path.

  use std::ops::Range;

  use lini_search::{Query, QueryKind};
  use thiserror::Error;

  /// Errors from compiling/running a buffer-local find query.
  #[derive(Debug, Error, PartialEq, Eq)]
  pub enum FindError {
      /// The regex query did not compile.
      #[error("invalid find regex: {0}")]
      Regex(String),
  }

  /// Buffer-local find state: the ordered match ranges + the active match index.
  #[derive(Debug, Clone, Default)]
  pub struct FindState {
      /// Match byte ranges in ascending start order; empty when there is no query/no match.
      matches: Vec<Range<usize>>,
      /// Index of the active match within `matches`, or `None` when `matches` is empty.
      active: Option<usize>,
  }

  impl FindState {
      /// An empty find state (no query run yet).
      pub fn new() -> Self {
          Self::default()
      }

      /// Recompute the matches of `query` over `text`. On success the active match is reset to
      /// the first match at-or-after `cursor` (so ⌘F from the caret jumps forward naturally),
      /// wrapping to 0 if none follow the caret. A `Word` query is treated as `Literal` here
      /// (buffer-local find offers literal + regex per spec §3.5; `Word` maps to literal).
      pub fn search(&mut self, text: &str, query: &Query, cursor: usize) -> Result<(), FindError> {
          let re = build_regex(query)?;
          let mut matches: Vec<Range<usize>> = re
              .find_iter(text)
              .filter(|m| m.start() != m.end()) // skip zero-width hits (e.g. `x*`)
              .map(|m| m.start()..m.end())
              .collect();
          matches.sort_by_key(|r| r.start);
          self.active = if matches.is_empty() {
              None
          } else {
              Some(
                  matches
                      .iter()
                      .position(|r| r.start >= cursor)
                      .unwrap_or(0),
              )
          };
          self.matches = matches;
          Ok(())
      }

      /// Clear all matches (find bar closed / query emptied).
      pub fn clear(&mut self) {
          self.matches.clear();
          self.active = None;
      }

      /// Total match count.
      pub fn count(&self) -> usize {
          self.matches.len()
      }

      /// All match ranges (for the decoration/highlight pass).
      pub fn matches(&self) -> &[Range<usize>] {
          &self.matches
      }

      /// The active match range, if any.
      pub fn active_match(&self) -> Option<Range<usize>> {
          self.active.and_then(|i| self.matches.get(i).cloned())
      }

      /// The 1-based active-match ordinal for the `"3 of 7"` readout, or `None` when empty.
      pub fn active_ordinal(&self) -> Option<usize> {
          self.active.map(|i| i + 1)
      }

      /// Advance to the next match (wraparound). No-op when there are no matches.
      pub fn next(&mut self) {
          if let Some(i) = self.active {
              self.active = Some((i + 1) % self.matches.len());
          }
      }

      /// Step to the previous match (wraparound). No-op when there are no matches.
      pub fn prev(&mut self) {
          if let Some(i) = self.active {
              self.active = Some((i + self.matches.len() - 1) % self.matches.len());
          }
      }
  }

  /// Compile a `regex::Regex` for a buffer-local query: `Literal`/`Word` are escaped, `Regex`
  /// is used verbatim; case-insensitive to mirror the search panel's default (D9 parity).
  fn build_regex(query: &Query) -> Result<regex::Regex, FindError> {
      let body = match query.kind {
          QueryKind::Literal | QueryKind::Word => regex::escape(&query.pattern),
          QueryKind::Regex => query.pattern.clone(),
      };
      regex::RegexBuilder::new(&body)
          .case_insensitive(true)
          .build()
          .map_err(|e| FindError::Regex(e.to_string()))
  }

  #[cfg(test)]
  mod tests {
      use super::*;

      fn lit(p: &str) -> Query {
          Query { pattern: p.into(), kind: QueryKind::Literal }
      }

      #[test]
      fn literal_find_collects_all_ranges_in_order() {
          let mut s = FindState::new();
          let text = "needle and needle and Needle";
          s.search(text, &lit("needle"), 0).unwrap();
          assert_eq!(s.count(), 3, "case-insensitive: 'Needle' counts too");
          assert_eq!(
              s.matches(),
              &[0..6, 11..17, 22..28],
              "ranges are ascending byte offsets"
          );
          assert_eq!(s.active_ordinal(), Some(1), "first match active from cursor 0");
      }

      #[test]
      fn next_prev_wrap_around() {
          let mut s = FindState::new();
          s.search("a a a", &lit("a"), 0).unwrap();
          assert_eq!(s.active_ordinal(), Some(1));
          s.next();
          assert_eq!(s.active_ordinal(), Some(2));
          s.next();
          s.next(); // 3 → wrap → 1
          assert_eq!(s.active_ordinal(), Some(1));
          s.prev(); // wrap back → 3
          assert_eq!(s.active_ordinal(), Some(3));
      }

      #[test]
      fn search_from_cursor_picks_first_match_at_or_after() {
          let mut s = FindState::new();
          // matches at 0, 4, 8; cursor at 5 → first at-or-after is the one starting at 8.
          s.search("xx  xx  xx", &Query { pattern: "xx".into(), kind: QueryKind::Literal }, 5)
              .unwrap();
          assert_eq!(s.active_match(), Some(8..10));
      }

      #[test]
      fn regex_query_matches_and_bad_regex_errors() {
          let mut s = FindState::new();
          s.search("a1 b2 c3", &Query { pattern: r"[a-z]\d".into(), kind: QueryKind::Regex }, 0)
              .unwrap();
          assert_eq!(s.count(), 3);
          let err = s.search("x", &Query { pattern: "(".into(), kind: QueryKind::Regex }, 0);
          assert!(matches!(err, Err(FindError::Regex(_))), "an unbalanced regex errors, no panic");
      }

      #[test]
      fn no_match_clears_active() {
          let mut s = FindState::new();
          s.search("hello", &lit("zzz"), 0).unwrap();
          assert_eq!(s.count(), 0);
          assert_eq!(s.active_match(), None);
          assert_eq!(s.active_ordinal(), None);
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (module not wired; `regex` may not be a direct dep):
  `cargo test -p lini-workbench find::tests`
- [ ] **Step 3: Wire deps + module.** In `crates/workbench/Cargo.toml` `[dependencies]`, ensure (add if absent):
  ```toml
  regex = { workspace = true }
  ```
  In `crates/workbench/src/lib.rs`, add `pub mod find;` after `pub mod explorer;` and:
  ```rust
  pub use find::{FindError, FindState};
  ```
- [ ] **Step 4: Run it — Expected: PASS:**
  `cargo test -p lini-workbench find::tests`
- [ ] **Step 5: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(workbench): buffer-local find engine (literal+regex, next/prev, count)"`

---

### Task C5: `FindView` — per-pane ⌘F bar over the active editor, highlights via the decoration path, cancel-on-keystroke

The pane-mounted find bar. It owns a `FindState`, queries the active `EditorView`'s buffer text, pushes the match ranges into the editor's highlight set (the existing selection-highlight/decoration path used by the editor element — Task C6 adds the editor-side decoration sink the find bar writes), moves the caret to the active match, and is dismissed on any editor keystroke (cancel-on-keystroke, §3.5). It renders the `"N of M"` readout and exposes test accessors for the integration gate.

**Files:**
- Modify: `crates/workbench/src/find.rs` (add `FindView` + `FindEvent`)
- Modify: `crates/workbench/src/lib.rs` (re-export `FindView`, `FindEvent`)

- [ ] **Step 1: Write the failing view test.** Append a `#[cfg(test)] mod view_tests` to `crates/workbench/src/find.rs`:
  ```rust
  #[cfg(test)]
  mod view_tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use gpui::TestAppContext;

      #[gpui::test]
      fn find_view_drives_state_and_count(cx: &mut TestAppContext) {
          let (view, vcx) = cx.add_window_view(|_w, c| FindView::new(c));

          // Set the buffer text + query through the view; it recomputes match state.
          view.update(vcx, |v, cx| {
              v.set_buffer_text("foo foo foo".into(), 0, cx);
              v.set_query("foo", false, cx); // literal
          });
          vcx.run_until_parked();
          view.read_with(vcx, |v, _| {
              assert_eq!(v.match_count(), 3, "three literal matches in the buffer");
              assert_eq!(v.active_ordinal(), Some(1));
          });

          // next() advances the active match (the readout reflects it).
          view.update(vcx, |v, cx| v.go_next(cx));
          vcx.run_until_parked();
          view.read_with(vcx, |v, _| assert_eq!(v.active_ordinal(), Some(2)));

          // Cancel-on-keystroke: dismiss closes the bar and clears matches.
          view.update(vcx, |v, cx| v.dismiss(cx));
          vcx.run_until_parked();
          view.read_with(vcx, |v, _| {
              assert!(!v.is_open(), "the find bar is closed after dismiss");
              assert_eq!(v.match_count(), 0, "matches cleared on dismiss");
          });
      }

      #[gpui::test]
      fn find_view_regex_toggle_and_bad_regex_is_non_fatal(cx: &mut TestAppContext) {
          let (view, vcx) = cx.add_window_view(|_w, c| FindView::new(c));
          view.update(vcx, |v, cx| {
              v.set_buffer_text("a1 b2".into(), 0, cx);
              v.set_query(r"[a-z]\d", true, cx); // regex mode
          });
          vcx.run_until_parked();
          view.read_with(vcx, |v, _| assert_eq!(v.match_count(), 2));

          // A malformed regex must NOT panic; it clears matches and records the error.
          view.update(vcx, |v, cx| v.set_query("(", true, cx));
          vcx.run_until_parked();
          view.read_with(vcx, |v, _| {
              assert_eq!(v.match_count(), 0, "a bad regex yields zero matches, no panic");
              assert!(v.last_error().is_some(), "the regex error is surfaced, not swallowed");
          });
      }
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (`FindView` undefined):
  `cargo test -p lini-workbench find::view_tests`
- [ ] **Step 3: Implement the view + event.** Append to `crates/workbench/src/find.rs`:
  ```rust
  use gpui::{
      Context, EventEmitter, IntoElement, ParentElement, Pixels, Render,
      StatefulInteractiveElement, Styled, Window,
  };
  use lini_search::{Query, QueryKind};

  /// Events the find bar emits to its owning pane.
  #[derive(Debug, Clone)]
  pub enum FindEvent {
      /// The active match moved to this byte range — the pane scrolls/caret-moves to it.
      RevealRange(std::ops::Range<usize>),
      /// The find bar requests its match ranges be highlighted in the editor (decoration path).
      Highlights(Vec<std::ops::Range<usize>>),
      /// The find bar was dismissed (cancel-on-keystroke / Escape) — clear highlights + focus editor.
      Dismissed,
  }

  /// The per-pane ⌘F find bar over the active buffer.
  ///
  /// Holds a [`FindState`] + the current buffer text snapshot the pane supplies. Recomputes on
  /// each query keystroke, emits [`FindEvent::Highlights`]/`RevealRange` so the pane paints
  /// matches through the editor's existing decoration path (Task C6) and reveals the active hit.
  /// `dismiss` implements cancel-on-keystroke.
  pub struct FindView {
      state: FindState,
      query: String,
      regex_mode: bool,
      buffer_text: String,
      cursor: usize,
      open: bool,
      last_error: Option<FindError>,
  }

  impl FindView {
      /// Build a closed, empty find bar.
      pub fn new(_cx: &mut Context<Self>) -> Self {
          Self {
              state: FindState::new(),
              query: String::new(),
              regex_mode: false,
              buffer_text: String::new(),
              cursor: 0,
              open: false,
              last_error: None,
          }
      }

      /// Whether the bar is currently open.
      pub fn is_open(&self) -> bool {
          self.open
      }

      /// Open the bar over the active buffer (⌘F). Re-runs the existing query if any.
      pub fn open(&mut self, cx: &mut Context<Self>) {
          self.open = true;
          self.recompute(cx);
      }

      /// Install the active buffer's text + caret byte offset (the pane calls this on open and
      /// whenever the active editor changes).
      pub fn set_buffer_text(&mut self, text: String, cursor: usize, cx: &mut Context<Self>) {
          self.buffer_text = text;
          self.cursor = cursor;
          self.recompute(cx);
      }

      /// Set the query string and mode (literal vs regex), then recompute.
      pub fn set_query(&mut self, pattern: &str, regex_mode: bool, cx: &mut Context<Self>) {
          self.query = pattern.to_string();
          self.regex_mode = regex_mode;
          self.recompute(cx);
      }

      /// Recompute match state and emit highlights + reveal for the active match.
      fn recompute(&mut self, cx: &mut Context<Self>) {
          if self.query.is_empty() {
              self.state.clear();
              self.last_error = None;
              cx.emit(FindEvent::Highlights(Vec::new()));
              cx.notify();
              return;
          }
          let query = Query {
              pattern: self.query.clone(),
              kind: if self.regex_mode { QueryKind::Regex } else { QueryKind::Literal },
          };
          match self.state.search(&self.buffer_text, &query, self.cursor) {
              Ok(()) => {
                  self.last_error = None;
                  cx.emit(FindEvent::Highlights(self.state.matches().to_vec()));
                  if let Some(r) = self.state.active_match() {
                      cx.emit(FindEvent::RevealRange(r));
                  }
              }
              Err(e) => {
                  self.state.clear();
                  self.last_error = Some(e);
                  cx.emit(FindEvent::Highlights(Vec::new()));
              }
          }
          cx.notify();
      }

      /// Move to the next match and reveal it.
      pub fn go_next(&mut self, cx: &mut Context<Self>) {
          self.state.next();
          if let Some(r) = self.state.active_match() {
              cx.emit(FindEvent::RevealRange(r));
          }
          cx.notify();
      }

      /// Move to the previous match and reveal it.
      pub fn go_prev(&mut self, cx: &mut Context<Self>) {
          self.state.prev();
          if let Some(r) = self.state.active_match() {
              cx.emit(FindEvent::RevealRange(r));
          }
          cx.notify();
      }

      /// Dismiss the bar (Escape / cancel-on-keystroke): close, clear matches + highlights.
      pub fn dismiss(&mut self, cx: &mut Context<Self>) {
          self.open = false;
          self.state.clear();
          self.query.clear();
          self.last_error = None;
          cx.emit(FindEvent::Highlights(Vec::new()));
          cx.emit(FindEvent::Dismissed);
          cx.notify();
      }

      /// Match count (for the `"N of M"` readout + tests).
      pub fn match_count(&self) -> usize {
          self.state.count()
      }

      /// The 1-based active-match ordinal, or `None`.
      pub fn active_ordinal(&self) -> Option<usize> {
          self.state.active_ordinal()
      }

      /// The last query error, if the current query failed to compile.
      pub fn last_error(&self) -> Option<&FindError> {
          self.last_error.as_ref()
      }

      /// The `"3 of 7"` / `"No results"` readout string.
      fn readout(&self) -> String {
          match (self.active_ordinal(), self.match_count()) {
              (Some(i), n) => format!("{i} of {n}"),
              (None, _) => "No results".to_string(),
          }
      }
  }

  impl EventEmitter<FindEvent> for FindView {}

  impl Render for FindView {
      fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
          gpui::div()
              .id("find-bar")
              .role(gpui::Role::Group)
              .aria_label("Find in file")
              .h(Pixels::from(28.0))
              .w_full()
              .px(Pixels::from(6.0))
              .child(gpui::div().child(self.readout()))
      }
  }
  ```
  (`lini-editor` is already a `lini-workbench` dependency; the pane wires `set_buffer_text`/highlights against the live `EditorView` in Task C6. No editor crate change is needed here.)
- [ ] **Step 4: Re-export.** In `crates/workbench/src/lib.rs`:
  ```rust
  pub use find::{FindError, FindEvent, FindState, FindView};
  ```
- [ ] **Step 5: Run it — Expected: PASS:**
  `cargo test -p lini-workbench find::view_tests`
- [ ] **Step 6: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(workbench): FindView (⌘F) — query/next/prev/count, cancel-on-keystroke, reveal+highlight events"`

---

### Task C6: Editor find-highlight decoration sink + pane wiring (⌘F over the active buffer, end-to-end)

Adds a find-highlight set to `EditorView` (a `Vec<Range<usize>>` painted by the editor element through the **existing selection-highlight quad path**, distinct color), and wires the pane to: own a `FindView`, feed it the active editor's buffer text + caret on ⌘F, paint `FindEvent::Highlights` onto the editor, scroll to `RevealRange`, and clear on `Dismissed`. This is the spec's "highlights via the existing decoration path" (§3.5).

**Files:**
- Modify: `crates/editor/src/view.rs` (add `set_find_highlights` / `find_highlights`)
- Modify: `crates/editor/src/element.rs` (paint find-highlight quads, reusing the selection-span path)
- Modify: `crates/workbench/src/pane/view.rs` (own `FindView`, subscribe to `FindEvent`, ⌘F handler)
- Modify: `crates/workbench/src/pane/mod.rs` (re-export if needed)

- [ ] **Step 1: Write the failing editor-side test.** Append to `crates/editor/src/view.rs`'s `#[cfg(test)] mod tests`:
  ```rust
  #[gpui::test]
  async fn find_highlights_roundtrip(cx: &mut gpui::TestAppContext) {
      let (view, vcx) = cx.add_window_view(|window, cx| {
          let doc = cx.new(|_| Document::from_str("foo foo foo"));
          EditorView::new(doc, window, cx)
      });
      view.update(vcx, |v, cx| {
          v.set_find_highlights(vec![0..3, 4..7], cx);
      });
      view.read_with(vcx, |v, _| {
          assert_eq!(v.find_highlights(), &[0..3, 4..7], "find highlights are stored on the view");
      });
      view.update(vcx, |v, cx| v.set_find_highlights(Vec::new(), cx));
      view.read_with(vcx, |v, _| {
          assert!(v.find_highlights().is_empty(), "clearing removes all find highlights");
      });
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL** (`set_find_highlights` undefined):
  `cargo test -p lini-editor find_highlights_roundtrip`
- [ ] **Step 3: Implement the editor-side sink.** In `crates/editor/src/view.rs`, add a field to `EditorView` (`find_highlights: Vec<std::ops::Range<usize>>`, initialized `Vec::new()` in both `new` and `with_language`), and methods:
  ```rust
  /// Install the find-bar match highlights (byte ranges), painted behind the text by the
  /// element through the same quad path as the selection highlight (spec §3.5 decoration path).
  pub fn set_find_highlights(&mut self, ranges: Vec<std::ops::Range<usize>>, cx: &mut Context<Self>) {
      self.find_highlights = ranges;
      cx.notify();
  }

  /// The current find-bar highlight ranges.
  pub fn find_highlights(&self) -> &[std::ops::Range<usize>] {
      &self.find_highlights
  }
  ```
  In `crates/editor/src/element.rs`, where the element receives per-frame view state, pass the `find_highlights` into the element (as the selection spans are passed) and, in `paint`, draw a quad per visible-row slice of each find range using `projection::selection_spans_for_row` over a synthetic single-range `Selection` (or a small `find_spans_for_row` helper mirroring it), filled with a distinct `FIND_HIGHLIGHT_COLOR` const (e.g. translucent amber `Hsla { h: 0.13, s: 0.9, l: 0.5, a: 0.35 }`), painted BEFORE the glyphs exactly like `SELECTION_COLOR`. Add the const near `SELECTION_COLOR`.
- [ ] **Step 4: Run it — Expected: PASS:**
  `cargo test -p lini-editor find_highlights_roundtrip`
- [ ] **Step 5: Write the failing pane-wiring test.** Append to `crates/workbench/src/pane/view.rs`'s test module:
  ```rust
  #[gpui::test]
  async fn pane_find_bar_highlights_active_editor(cx: &mut gpui::TestAppContext) {
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::Path;
      let fs = std::sync::Arc::new(InMemoryFs::new());
      fs.create_dir(Path::new("/p")).unwrap();
      fs.write(Path::new("/p/a.txt"), b"foo foo foo").unwrap();
      let store = cx.new(|cx| BufferStore::new(fs.clone(), cx));
      let (pane, vcx) = cx.add_window_view(|_w, c| Pane::new(store, c));
      pane.update_in(vcx, |p, window, cx| {
          p.open(Path::new("/p/a.txt").to_path_buf(), window, cx);
      });
      vcx.run_until_parked();

      // ⌘F opens the bar; typing the query highlights matches on the active editor.
      pane.update_in(vcx, |p, window, cx| p.open_find(window, cx));
      pane.update(vcx, |p, cx| p.find_set_query("foo", false, cx));
      vcx.run_until_parked();

      let count = pane.read_with(vcx, |p, cx| p.find().read(cx).match_count());
      assert_eq!(count, 3, "the find bar finds three literal matches in the active buffer");
      let hl = pane.read_with(vcx, |p, cx| {
          p.active_editor(cx).read(cx).find_highlights().to_vec()
      });
      assert_eq!(hl, vec![0..3, 4..7, 8..11], "match ranges are painted on the active editor");

      // Cancel-on-keystroke: dismiss clears the editor highlights.
      pane.update(vcx, |p, cx| p.find_dismiss(cx));
      vcx.run_until_parked();
      let hl_after = pane.read_with(vcx, |p, cx| {
          p.active_editor(cx).read(cx).find_highlights().to_vec()
      });
      assert!(hl_after.is_empty(), "dismiss clears find highlights on the editor");
  }
  ```
  (Match the exact `BufferStore::new` / `Pane::open` signatures already in the file; adjust the constructor call if the current API differs — read the surrounding tests for the precise shapes.)
- [ ] **Step 6: Run it — Expected: FAIL** (`open_find`/`find`/`active_editor` undefined):
  `cargo test -p lini-workbench pane_find_bar_highlights_active_editor`
- [ ] **Step 7: Wire the pane.** In `crates/workbench/src/pane/view.rs`: add a `find: Entity<crate::find::FindView>` field (built in `Pane::new`), subscribe to its `FindEvent` in `new` (on `Highlights` → `active_editor.set_find_highlights`; on `RevealRange` → scroll the active editor's caret to the range start via the existing reveal/scroll API; on `Dismissed` → clear highlights + `focus_active_editor`). Add:
  ```rust
  /// Open the buffer-local find bar (⌘F) over the active editor's buffer.
  pub fn open_find(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
      let (text, cursor) = {
          let ed = self.active_editor(cx);
          let doc = ed.read(cx).document().read(cx);
          (doc.snapshot().text().to_string(), doc.selection().primary().head)
      };
      self.find.update(cx, |f, cx| {
          f.set_buffer_text(text, cursor, cx);
          f.open(cx);
      });
      cx.notify();
  }

  /// Set the find query (test/command seam).
  pub fn find_set_query(&mut self, pattern: &str, regex: bool, cx: &mut Context<Self>) {
      self.find.update(cx, |f, cx| f.set_query(pattern, regex, cx));
  }

  /// Dismiss the find bar.
  pub fn find_dismiss(&mut self, cx: &mut Context<Self>) {
      self.find.update(cx, |f, cx| f.dismiss(cx));
  }

  /// The find-bar entity (test accessor / render).
  pub fn find(&self) -> &Entity<crate::find::FindView> {
      &self.find
  }

  /// The active tab's `EditorView` entity, or panics in tests if no tab is open.
  pub fn active_editor(&self, _cx: &App) -> Entity<EditorView> {
      self.active
          .and_then(|i| self.tabs.get(i))
          .map(|t| t.editor.clone())
          .expect("active_editor called with no open tab")
  }
  ```
  Render the find bar above the editor when `find.read(cx).is_open()`. (Use the `Document::snapshot().text()` API present on the buffer; if `text()` is not exposed on `Snapshot`, read it via `byte_slice(0..len_bytes)` — match the actual `lini-text` API.)
- [ ] **Step 8: Run it — Expected: PASS:**
  `cargo test -p lini-workbench pane_find_bar_highlights_active_editor`
- [ ] **Step 9: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(editor,workbench): paint buffer-local find highlights via the decoration path; wire ⌘F in the pane"`

---

### Task C7: AccessKit roles + labels across the core chrome (editor / explorer / tabs / palette+quick-open / status bar) [REVIEW]

Attach AccessKit roles + labels to the five chrome surfaces named in spec §3.6, using GPUI's surfaced a11y API (`StatefulInteractiveElement::role`/`aria_label`/`aria_expanded`/`aria_selected`, and `Element::a11y_role` for custom elements). The headless assertion seam: (a) custom elements (`ExplorerElement`, `StatusBarElement`, the overlay/results elements) return the correct `accesskit::Role` from `a11y_role()` — directly unit-asserted; (b) `div`-based chrome (tab bar tabs, palette/quick-open rows, editor container) sets roles/labels at construction, asserted via small pure helper functions that return the role/label for a given chrome node; (c) a render smoke draws the assembled chrome and confirms no panic. This pragmatically realizes "roles/labels present, asserted headlessly" given that GPUI's full `TreeUpdate` is `pub(crate)` and only emitted when a screen reader is active. **`[REVIEW]`** — adversarial because it touches every surface and pins the a11y contract.

**Files:**
- Modify: `crates/editor/src/element.rs` (editor text area `a11y_role` = `Role::TextInput`)
- Modify: `crates/workbench/src/explorer/element.rs` (`a11y_role` = `Role::Tree`)
- Modify: `crates/workbench/src/explorer/view.rs` (tree container `aria_label`; treeitem roles via the row element's synthetic children OR a documented v1 subset)
- Modify: `crates/workbench/src/pane/tab_bar.rs` (tablist/tab roles + `aria_selected`)
- Modify: `crates/workbench/src/overlay/element.rs` + `overlay/mod.rs` (listbox/option roles)
- Create: `crates/workbench/src/a11y.rs` (the role roster + helpers, the single assertion surface)
- Modify: `crates/workbench/src/lib.rs` (`pub mod a11y;`)

- [ ] **Step 1: Write the failing a11y-roster test.** Create `crates/workbench/src/a11y.rs`:
  ```rust
  //! `a11y` — the AccessKit role roster for the core chrome (spec §3.6, P6-D8).
  //!
  //! GPUI surfaces AccessKit roles/labels via `StatefulInteractiveElement::role`/`aria_label`
  //! and custom `Element::a11y_role`. The full `TreeUpdate` is only emitted to a live platform
  //! adapter (a connected screen reader), so v1's *headless* assertion is at the source layer:
  //! this module names the canonical `Role` for each chrome surface, the elements/views set
  //! exactly these, and the Phase-6 gate asserts the custom elements' `a11y_role()` matches.

  use gpui::Role;

  /// A core chrome surface that carries an AccessKit role + label (spec §3.6).
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ChromeSurface {
      /// The editor text area.
      EditorTextArea,
      /// The file-explorer tree container.
      ExplorerTree,
      /// A single explorer row (file/folder).
      ExplorerTreeItem,
      /// The pane tab strip.
      TabList,
      /// A single tab.
      Tab,
      /// The command-palette / quick-open results list.
      PaletteListbox,
      /// A single palette/quick-open row.
      PaletteOption,
      /// The status bar.
      StatusBar,
  }

  impl ChromeSurface {
      /// The canonical AccessKit role for this surface (the contract every element honors).
      pub fn role(self) -> Role {
          match self {
              ChromeSurface::EditorTextArea => Role::TextInput,
              ChromeSurface::ExplorerTree => Role::Tree,
              ChromeSurface::ExplorerTreeItem => Role::TreeItem,
              ChromeSurface::TabList => Role::TabList,
              ChromeSurface::Tab => Role::Tab,
              ChromeSurface::PaletteListbox => Role::ListBox,
              ChromeSurface::PaletteOption => Role::ListBoxOption,
              ChromeSurface::StatusBar => Role::Group,
          }
      }

      /// A human-readable accessible label for the surface (the `aria_label` it sets).
      pub fn label(self) -> &'static str {
          match self {
              ChromeSurface::EditorTextArea => "Editor",
              ChromeSurface::ExplorerTree => "Explorer",
              ChromeSurface::ExplorerTreeItem => "File",
              ChromeSurface::TabList => "Open editors",
              ChromeSurface::Tab => "Tab",
              ChromeSurface::PaletteListbox => "Results",
              ChromeSurface::PaletteOption => "Result",
              ChromeSurface::StatusBar => "Status bar",
          }
      }
  }

  #[cfg(test)]
  mod tests {
      use super::*;

      #[test]
      fn every_chrome_surface_has_the_expected_role() {
          // Pin the role contract — the elements/views below must match these.
          assert_eq!(ChromeSurface::EditorTextArea.role(), Role::TextInput);
          assert_eq!(ChromeSurface::ExplorerTree.role(), Role::Tree);
          assert_eq!(ChromeSurface::ExplorerTreeItem.role(), Role::TreeItem);
          assert_eq!(ChromeSurface::TabList.role(), Role::TabList);
          assert_eq!(ChromeSurface::Tab.role(), Role::Tab);
          assert_eq!(ChromeSurface::PaletteListbox.role(), Role::ListBox);
          assert_eq!(ChromeSurface::PaletteOption.role(), Role::ListBoxOption);
          assert_eq!(ChromeSurface::StatusBar.role(), Role::Group);
      }

      #[test]
      fn every_surface_has_a_nonempty_label() {
          for s in [
              ChromeSurface::EditorTextArea,
              ChromeSurface::ExplorerTree,
              ChromeSurface::ExplorerTreeItem,
              ChromeSurface::TabList,
              ChromeSurface::Tab,
              ChromeSurface::PaletteListbox,
              ChromeSurface::PaletteOption,
              ChromeSurface::StatusBar,
          ] {
              assert!(!s.label().is_empty(), "{s:?} must carry an accessible label");
          }
      }
  }
  ```
  (Confirm the exact AccessKit role spellings against `gpui::Role` at the pinned rev — `accesskit::Role` re-exported via `gpui::Role`. `ListBoxOption`/`ListBox`/`TabList`/`TreeItem`/`TextInput` are the AccessKit 0.24 names; if a name differs at the pin, use the pinned spelling and keep the mapping — the test will fail to compile otherwise, surfacing the discrepancy.)
- [ ] **Step 2: Run it — Expected: FAIL** (module not wired):
  `cargo test -p lini-workbench a11y::tests`
- [ ] **Step 3: Wire the roster + custom-element roles.** Add `pub mod a11y;` to `crates/workbench/src/lib.rs`. Implement `Element::a11y_role` on the custom elements:
  - `ExplorerElement` (in `explorer/element.rs`): `fn a11y_role(&self) -> Option<gpui::Role> { Some(gpui::Role::Tree) }`.
  - `StatusBarElement`: already returns `Role::Group` (Task C2).
  - The overlay results element (`overlay/element.rs`): `fn a11y_role(&self) -> Option<gpui::Role> { Some(gpui::Role::ListBox) }`.
  - The search-results element (`search/`): leave as-is (not in the §3.6 roster).
- [ ] **Step 4: Write the failing custom-element role tests.** Add to `explorer/element.rs` tests:
  ```rust
  #[test]
  fn explorer_element_reports_tree_role() {
      let el = ExplorerElement::new(
          std::rc::Rc::new(Vec::new()),
          0.0,
          None,
          std::rc::Rc::new(std::cell::Cell::new(1.0)),
          std::rc::Rc::new(std::cell::Cell::new(0.0)),
      );
      assert_eq!(gpui::Element::a11y_role(&el), Some(gpui::Role::Tree));
  }
  ```
  And an analogous test in `overlay/element.rs` asserting `Some(gpui::Role::ListBox)`.
- [ ] **Step 5: Run them — Expected: FAIL → implement (Step 3 code) → PASS:**
  `cargo test -p lini-workbench a11y:: && cargo test -p lini-workbench explorer_element_reports_tree_role`
- [ ] **Step 6: Set div-based roles + labels.** In `pane/tab_bar.rs`, give the strip container `.role(Role::TabList).aria_label("Open editors")` and each tab `.role(Role::Tab).aria_selected(is_active)`. In `overlay/mod.rs` (the palette/quick-open container) set `.role(Role::ListBox).aria_label("Results")` on the list container and `.role(Role::ListBoxOption).aria_selected(selected)` on each visible row (where rows are `div`s; for the custom virtualized element the listbox role comes from `a11y_role`). In `explorer/view.rs`, give the tree container `.role(Role::Tree).aria_label("Explorer")`. In `crates/editor/src/element.rs`, the editor text element returns `fn a11y_role(&self) -> Option<gpui::Role> { Some(gpui::Role::TextInput) }`. Each call site uses the `ChromeSurface::*.role()`/`.label()` values so the roster is the single source of truth.
- [ ] **Step 7: Write the failing render-smoke (no-panic with chrome assembled).** Add to `a11y.rs` a `#[cfg(test)] mod smoke`:
  ```rust
  #[cfg(test)]
  mod smoke {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use crate::Workbench;
      use gpui::TestAppContext;
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::{Path, PathBuf};
      use std::sync::Arc;

      #[gpui::test]
      async fn assembled_chrome_draws_with_roles_without_panic(cx: &mut TestAppContext) {
          let fs = Arc::new(InMemoryFs::new());
          fs.create_dir(Path::new("/p")).unwrap();
          fs.write(Path::new("/p/a.rs"), b"fn a() {}\n").unwrap();
          let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
          let (_wb, vcx) =
              cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
          // Drawing the assembled workbench exercises every `.role()`/`a11y_role` path; the
          // gate is that the role-bearing chrome renders without panicking.
          vcx.run_until_parked();
      }
  }
  ```
- [ ] **Step 8: Run all a11y tests — Expected: PASS:**
  `cargo test -p lini-workbench a11y && cargo test -p lini-editor a11y_role`
- [ ] **Step 9: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(editor,workbench): AccessKit roles+labels for editor/explorer/tabs/palette/status-bar [REVIEW]"`

---

### Task C8: ⌘F default keybinding + `pane.find` command wiring

Add the `cmd-f` → `pane.openFind` binding to the bundled default keymap (data-only, `lini-commands`), register the `pane.openFind`/`pane.findNext`/`pane.findPrev`/`pane.findDismiss` commands in the workbench command set, and bind them to the pane handlers from Task C6 so ⌘F works end-to-end through the data-driven keymap (matching the Phase-5 keymap path).

**Files:**
- Modify: `crates/commands/keymaps/default.toml` (add the ⌘F binding + next/prev/escape)
- Modify: `crates/commands/tests/` (the keymap snapshot/parse test that pins bundled bindings, if present)
- Modify: `crates/workbench/src/commands_setup.rs` (register `pane.*` find commands)
- Modify: `crates/workbench/src/pane/view.rs` (`pane_keymap()` adds the gpui actions/bindings)

- [ ] **Step 1: Write the failing keymap-resolve test.** Add to `crates/commands/tests/` (or the existing default-keymap test module):
  ```rust
  #[test]
  fn default_keymap_binds_cmd_f_to_open_find() {
      use lini_commands::{ContextKeys, Keymap, Keystroke, DEFAULT_KEYMAP_TOML};
      let (keymap, errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);
      assert!(errors.is_empty(), "bundled keymap parses cleanly: {errors:?}");
      let mut ctx = ContextKeys::new();
      ctx.set(lini_commands::context::keys::EDITOR_FOCUSED, true);
      let cmd_f = Keystroke::parse("cmd-f").expect("cmd-f parses");
      assert_eq!(
          keymap.resolve(&cmd_f, &ctx).as_ref().map(|c| c.as_str()),
          Some("pane.openFind"),
          "cmd-f must resolve to pane.openFind when an editor is focused"
      );
  }
  ```
- [ ] **Step 2: Run it — Expected: FAIL** (no `cmd-f` binding):
  `cargo test -p lini-commands default_keymap_binds_cmd_f_to_open_find`
- [ ] **Step 3: Add the bindings.** Append to `crates/commands/keymaps/default.toml` under a new `# ── Find in file (⌘F, Phase 6 D12) ──` section:
  ```toml
  [[binding]]
  key = "cmd-f"
  command = "pane.openFind"
  when = "editorFocused"

  [[binding]]
  key = "enter"
  command = "pane.findNext"
  when = "findFocused"

  [[binding]]
  key = "shift-enter"
  command = "pane.findPrev"
  when = "findFocused"

  [[binding]]
  key = "escape"
  command = "pane.findDismiss"
  when = "findFocused"
  ```
  If a `crates/commands/tests/` snapshot asserts the exact bundled-binding count/set, update that fixture to include the four new bindings (the snapshot is the migration oracle — extend it, do not bypass it).
- [ ] **Step 4: Run it — Expected: PASS:**
  `cargo test -p lini-commands default_keymap_binds_cmd_f_to_open_find`
- [ ] **Step 5: Wire the gpui action + dispatch.** In `crates/workbench/src/pane/view.rs`, define a gpui action `OpenFind` (plus `FindNext`/`FindPrev`/`FindDismiss`) and add bindings to `pane_keymap()` via the existing `bind_command("pane.openFind", "cmd-f", Some("Pane"))` helper; register an `on_action` that calls `Pane::open_find`/`go_next`/`go_prev`/`find_dismiss`. In `commands_setup.rs`, add the `pane.openFind`/`pane.findNext`/`pane.findPrev`/`pane.findDismiss` `CommandId`s to the built-in registry (so the palette lists them) with titles `"Find in File"` / `"Find Next"` / `"Find Previous"` / `"Close Find"`, gated `when = "editorFocused"` (openFind) / `"findFocused"` (the rest). Add a `FIND_FOCUSED` context key to `lini_commands::context::keys` and set it from the pane when the find bar opens/closes.
- [ ] **Step 6: Write the failing end-to-end keystroke test.** Add to `crates/workbench/src/pane/view.rs` tests:
  ```rust
  #[gpui::test]
  async fn cmd_f_keystroke_opens_find_bar(cx: &mut gpui::TestAppContext) {
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::Path;
      cx.update(|cx| cx.bind_keys(crate::pane::pane_keymap()));
      let fs = std::sync::Arc::new(InMemoryFs::new());
      fs.create_dir(Path::new("/p")).unwrap();
      fs.write(Path::new("/p/a.txt"), b"abc abc").unwrap();
      let store = cx.new(|cx| BufferStore::new(fs.clone(), cx));
      let (pane, vcx) = cx.add_window_view(|_w, c| Pane::new(store, c));
      pane.update_in(vcx, |p, window, cx| {
          p.open(Path::new("/p/a.txt").to_path_buf(), window, cx);
          p.focus_active_editor(window, cx);
      });
      vcx.run_until_parked();
      vcx.simulate_keystrokes("cmd-f");
      vcx.run_until_parked();
      assert!(
          pane.read_with(vcx, |p, cx| p.find().read(cx).is_open()),
          "cmd-f opens the buffer-local find bar end-to-end through the pane keymap"
      );
  }
  ```
- [ ] **Step 7: Run it — Expected: FAIL → implement Step 5 → PASS:**
  `cargo test -p lini-workbench cmd_f_keystroke_opens_find_bar`
- [ ] **Step 8: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(commands,workbench): ⌘F default binding + pane.openFind/next/prev/dismiss commands"`

---

### Task C9: Mount the status bar in the `Workbench`, drive the cursor/language from the focused editor

Mount `StatusBarView` at the bottom of the assembled `Workbench` layout, and wire it to the active editor: on focus/selection change, push the primary selection head `Point` + the active document's language label into the status model. This makes DoD §4.7 ("status bar renders cursor pos + language") real through the assembled workbench, and exposes the `StatusBarView` entity for the host's `HostStatusBar` impl (workstream S) and the Phase-6 gate.

**Files:**
- Modify: `crates/workbench/src/workbench.rs` (own `Entity<StatusBarView>`, mount it, subscribe to editor selection)

- [ ] **Step 1: Write the failing workbench-level test.** Add to `crates/workbench/src/workbench.rs` tests (or a new in-crate test block):
  ```rust
  #[gpui::test]
  async fn status_bar_follows_active_editor_cursor(cx: &mut gpui::TestAppContext) {
      use crate::explorer::ExplorerEvent;
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::{Path, PathBuf};
      use std::sync::Arc;
      let fs = Arc::new(InMemoryFs::new());
      fs.create_dir(Path::new("/p")).unwrap();
      fs.write(Path::new("/p/a.rs"), b"fn main() {}\n").unwrap();
      let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
      let (wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
      vcx.run_until_parked();

      let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
      explorer.update(vcx, |_, cx| cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/p/a.rs"))));
      vcx.run_until_parked();

      // Opening a Rust file populates the status bar: a cursor segment + the Rust language label.
      let (cursor, lang) = wb.read_with(vcx, |w, cx| {
          let m = w.status_bar().read(cx).model().read(cx);
          (m.cursor_text(), m.language().map(str::to_string))
      });
      assert_eq!(cursor.as_deref(), Some("Ln 1, Col 1"), "fresh caret at Ln 1, Col 1");
      assert_eq!(lang.as_deref(), Some("Rust"), "the .rs language label is shown");
  }
  ```
- [ ] **Step 2: Run it — Expected: FAIL** (`Workbench::status_bar` undefined):
  `cargo test -p lini-workbench status_bar_follows_active_editor_cursor`
- [ ] **Step 3: Mount + wire.** In `crates/workbench/src/workbench.rs`: add `status_bar: Entity<crate::status_bar::StatusBarView>` (built in `Workbench::new` via `cx.new(StatusBarView::new)`), expose `pub fn status_bar(&self) -> &Entity<StatusBarView>` (test/host accessor), render it as a full-width row of height `STATUS_BAR_HEIGHT_PX` at the bottom of the workbench column. On the existing "active editor changed / file opened" path (the same place `editorFocused`/the active pane is updated), read the active document's primary selection head + language (derive the label from the file extension via the existing language-detection used by `Pane::open`/`EditorView::with_language`) and call `status_bar.update(cx, |s, cx| { s.update_cursor(head, cx); s.set_language(Some(label), cx); })`. When no editor is focused, call `clear_cursor` + `set_language(None)`.
- [ ] **Step 4: Run it — Expected: PASS:**
  `cargo test -p lini-workbench status_bar_follows_active_editor_cursor`
- [ ] **Step 5: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "feat(workbench): mount status bar, drive cursor line:col + language from the active editor"`

---

### Task C10: Phase-6 chrome contributions to the DoD integration gate (status bar + ⌘F + a11y)

Contribute workstream C's slice of the Phase-6 DoD gate (`integration_phase6.rs`, the module scaffolded by the gate-owning workstream — mirror `integration_phase5.rs`): three assembled-`Workbench` flows asserting DoD §4.7 (status bar renders cursor+language+contributed items) and §4.8 (a11y roles present), exercised end-to-end through the real workbench. If `integration_phase6.rs` does not yet exist, create it with the module-doc header and these flows; otherwise append the three flows.

**Files:**
- Modify/Create: `crates/workbench/src/integration_phase6.rs` (status-bar + ⌘F + a11y flows)
- Modify: `crates/workbench/src/lib.rs` (`#[cfg(test)] mod integration_phase6;` if creating)

- [ ] **Step 1: Write the failing gate flows.** Add to `crates/workbench/src/integration_phase6.rs` (create with the header if absent, mirroring `integration_phase5.rs`'s `#![allow(clippy::unwrap_used, clippy::expect_used)]` + module doc):
  ```rust
  // ── Flow C1: STATUS BAR — cursor + language + a host-contributed item (DoD §4.7) ──
  #[gpui::test]
  async fn status_bar_shows_cursor_language_and_contributed_item(cx: &mut gpui::TestAppContext) {
      use crate::explorer::ExplorerEvent;
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::{Path, PathBuf};
      use std::sync::Arc;
      let fs = Arc::new(InMemoryFs::new());
      fs.create_dir(Path::new("/p")).unwrap();
      fs.write(Path::new("/p/a.rs"), b"fn main() {}\n").unwrap();
      let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
      let (wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
      vcx.run_until_parked();
      let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
      explorer.update(vcx, |_, cx| cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/p/a.rs"))));
      vcx.run_until_parked();

      // A host-mediated contributed item (the `set-status-item` sink) lands in the same bar.
      wb.read_with(vcx, |w, cx| w.status_bar().clone())
          .update(vcx, |s, cx| s.set_item("word-count.count", "3 words", cx));
      vcx.run_until_parked();

      wb.read_with(vcx, |w, cx| {
          let m = w.status_bar().read(cx).model().read(cx);
          assert_eq!(m.cursor_text().as_deref(), Some("Ln 1, Col 1"), "cursor segment (DoD §4.7)");
          assert_eq!(m.language(), Some("Rust"), "language segment (DoD §4.7)");
          assert_eq!(m.items().len(), 1, "the contributed item renders (DoD §4.7)");
          assert_eq!(m.items()[0].text, "3 words");
      });
  }

  // ── Flow C2: ⌘F — finds in the active buffer with next/prev + count (DoD §4.7) ──
  #[gpui::test]
  async fn cmd_f_finds_in_active_buffer_with_count(cx: &mut gpui::TestAppContext) {
      use crate::explorer::ExplorerEvent;
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::{Path, PathBuf};
      use std::sync::Arc;
      cx.update(|cx| cx.bind_keys(crate::pane::pane_keymap()));
      let fs = Arc::new(InMemoryFs::new());
      fs.create_dir(Path::new("/p")).unwrap();
      fs.write(Path::new("/p/a.txt"), b"alpha beta alpha gamma alpha").unwrap();
      let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
      let (wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
      vcx.run_until_parked();
      let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
      explorer.update(vcx, |_, cx| cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/p/a.txt"))));
      vcx.run_until_parked();

      let pane = wb.read_with(vcx, |w, cx| w.splits().read(cx).focused_pane(cx).expect("a pane"));
      pane.update_in(vcx, |p, window, cx| p.focus_active_editor(window, cx));
      vcx.run_until_parked();
      vcx.simulate_keystrokes("cmd-f");
      pane.update(vcx, |p, cx| p.find_set_query("alpha", false, cx));
      vcx.run_until_parked();
      assert_eq!(
          pane.read_with(vcx, |p, cx| p.find().read(cx).match_count()),
          3,
          "⌘F finds all three 'alpha' hits in the active buffer (DoD §4.7)"
      );
      pane.update(vcx, |p, cx| p.find().update(cx, |f, cx| f.go_next(cx)));
      vcx.run_until_parked();
      assert_eq!(
          pane.read_with(vcx, |p, cx| p.find().read(cx).active_ordinal()),
          Some(2),
          "next/prev navigates the match set (DoD §4.7)"
      );
  }

  // ── Flow C3: A11Y — the chrome role roster is the contract every surface honors (DoD §4.8) ──
  #[gpui::test]
  async fn chrome_a11y_roles_present(cx: &mut gpui::TestAppContext) {
      use crate::a11y::ChromeSurface;
      use gpui::{Element, Role};
      use lini_fs::{FileSystemProvider as _, InMemoryFs};
      use std::path::{Path, PathBuf};
      use std::sync::Arc;
      let fs = Arc::new(InMemoryFs::new());
      fs.create_dir(Path::new("/p")).unwrap();
      fs.write(Path::new("/p/a.rs"), b"fn a(){}\n").unwrap();
      let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
      let (_wb, vcx) = cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
      vcx.run_until_parked(); // assembled chrome draws (every `.role()`/a11y_role path) without panic

      // The custom elements expose the roster's roles directly (headless assertion seam).
      assert_eq!(ChromeSurface::ExplorerTree.role(), Role::Tree);
      assert_eq!(ChromeSurface::StatusBar.role(), Role::Group);
      assert_eq!(ChromeSurface::PaletteListbox.role(), Role::ListBox);
      let tree = crate::ExplorerElement::new(
          std::rc::Rc::new(Vec::new()),
          0.0,
          None,
          std::rc::Rc::new(std::cell::Cell::new(1.0)),
          std::rc::Rc::new(std::cell::Cell::new(0.0)),
      );
      assert_eq!(tree.a11y_role(), Some(Role::Tree), "explorer element carries the tree role (DoD §4.8)");
  }
  ```
  (Match the real `SplitView` accessor names — `focused_pane`/`focused_id` — to those in `split.rs`; the Phase-5 gate uses `w.splits().read(cx)`, so reuse that exact path.)
- [ ] **Step 2: Run them — Expected: FAIL** if `integration_phase6` is not yet declared, else compile errors guiding the wiring:
  `cargo test -p lini-workbench integration_phase6`
- [ ] **Step 3: Declare the module.** If creating, add to `crates/workbench/src/lib.rs`:
  ```rust
  /// Phase-6 definition-of-done gate (spec §4): the extension-host + chrome flows exercised
  /// end-to-end through the assembled [`Workbench`]. Mirrors [`integration_phase5`].
  #[cfg(test)]
  mod integration_phase6;
  ```
- [ ] **Step 4: Run them — Expected: PASS:**
  `cargo test -p lini-workbench integration_phase6`
- [ ] **Step 5: Gate + commit.** `cargo xtask check`, then:
  `git commit -am "test(workbench): Phase-6 DoD gate — status bar, ⌘F, a11y roles (chrome slice)"`

---

Scope covered: C1–C3 + C9 → DoD §4.7 (status bar renders cursor pos + language + contributed items); C4–C6 + C8 → DoD §4.7 (⌘F finds in the active buffer with next/prev + count, cancel-on-keystroke, decoration-path highlights, no project walk) and §3.5 (buffer-local find reuses the `lini-search` matcher); C7 → DoD §4.8 (AccessKit roles+labels for editor/explorer/tabs/palette+quick-open/status-bar, asserted headlessly) and §3.6; C10 → DoD §4.9 (the Phase-6 DoD integration gate asserts items §4.7–§4.8 for the chrome slice).


---

## Workstream G: Phase-6 DoD gate + docs/governance reconciliation

This workstream closes Phase 6: a `workbench` integration gate (`integration_phase6.rs`) that asserts spec §4 DoD items 4–8 end-to-end through the real assembled pipeline, then the final governance/CI/docs reconciliation (PURE_CRATES + L3 preflight slot confirmation, the `wasm32-wasip2` CI target + fixture-build job, the `lini.wit` API-reference book page, and the master/README/charter status flips), gated by a closing `cargo xtask check` + a DoD→task coverage checklist.

> **Sequencing.** All G tasks depend on the prior workstreams having LANDED their public seams: the `extension` crate + `lini.wit` + `word-count` component (S/X workstreams), built-ins-as-contributions (registry workstream), and the `workbench` surfaces — `status_bar.rs`, `find.rs`, the AccessKit roles, and the `Workbench` accessors they expose (`status_bar()`, `find_bar()`, `extension_host()`, `accesskit_tree()`). G1–G5 only *read* those seams (the gate) and reconcile docs; they create no new product logic. Each `[REVIEW]` keystone elsewhere is already adversarially reviewed; this gate is the cross-cutting `[REVIEW]` named in DoD item 9.

---

### Task G1 [REVIEW]: Phase-6 DoD gate — `word-count` flows through the real pipeline + default-deny (DoD item 4)

The keystone gate test: assemble a real `Workbench` over a temp-dir markdown workspace, load the built `word-count` component through the registry, activate it `onLanguage:markdown`, and assert the live status-bar word count plus the asserted `fs:write` denial — all through the *real* host, not a stub.

**Files:**
- Create: `crates/workbench/src/integration_phase6.rs`
- Modify: `crates/workbench/src/lib.rs` (add `#[cfg(test)] mod integration_phase6;`)
- Test: the new module (in-crate `#[cfg(test)]`, mirroring `integration_phase5.rs`)

Steps:

- [ ] **Step 1: Wire the gate module (failing on absence).** Add to `crates/workbench/src/lib.rs` immediately after the `integration_phase5` declaration:
  ```rust
  /// Phase-6 definition-of-done gate (spec §4 items 4–8): the extension pipeline, sandbox
  /// limits, built-ins-as-contributions, status bar + ⌘F, and AccessKit roles, exercised
  /// end-to-end through the assembled [`Workbench`]. In-crate (not `tests/`) for the same
  /// reason as [`integration_phase5`]: it asserts INTERNAL state via `#[cfg(test)]` accessors.
  #[cfg(test)]
  mod integration_phase6;
  ```
  Create `crates/workbench/src/integration_phase6.rs` with only the module header + the first test below. The component path is resolved through the build artifact the X-workstream `cargo xtask build-fixtures` step emits; the test reads it via the env var that step exports (`LINI_WORD_COUNT_WASM`), falling back to the conventional `target/wasm32-wasip2/release/word_count.wasm` under the workspace root:
  ```rust
  //! Phase-6 definition-of-done gate (spec §4, items 4–8): the customization/extensibility flows
  //! exercised end-to-end through the fully-assembled [`Workbench`], asserting STATE transitions,
  //! not pixels — the Phase-6 analogue of [`crate::integration_phase5`].
  //!
  //! # The five flows (spec §4)
  //! 4. The `word-count` example flows through the REAL pipeline: manifest parsed → contribution
  //!    registered → activated `onLanguage:markdown` → reads text via the host → sets a status-bar
  //!    item showing the live count → DENIED `fs:write` (asserted).
  //! 5. Sandbox limits: a spinning guest is epoch-interrupted; an over-cap guest is memory-denied.
  //! 6. Built-ins-as-contributions: bundled themes + the built-in command set load THROUGH the
  //!    registry; a regression asserts the same set is present as before.
  //! 7. Status bar renders cursor pos + language + contributed items; ⌘F finds with next/prev+count.
  //! 8. AccessKit roles+labels are present for editor/explorer/tabs/palette/status-bar.
  //!
  //! # Watcher discipline (as in Phase 4/5)
  //! The gate NEVER starts the live filesystem/config watcher (a blocking `recv` would hang
  //! `run_until_parked`). The extension host's epoch timer is DRIVEN MANUALLY (injected), never
  //! wall-clock — so the interrupt/limit tests are deterministic (spec §6).

  #![allow(clippy::unwrap_used, clippy::expect_used)]

  use std::path::PathBuf;
  use std::sync::Arc;

  use gpui::TestAppContext;
  use lini_fs::{FileSystemProvider, LocalFs};

  use crate::Workbench;

  /// Resolve the built `word-count` component: prefer the path the `cargo xtask build-fixtures`
  /// step exports, else the conventional `wasm32-wasip2` release artifact under the workspace root.
  fn word_count_component_path() -> PathBuf {
      if let Ok(p) = std::env::var("LINI_WORD_COUNT_WASM") {
          return PathBuf::from(p);
      }
      // workbench/Cargo.toml → ../../ is the workspace root.
      PathBuf::from(env!("CARGO_MANIFEST_DIR"))
          .join("../../target/wasm32-wasip2/release/word_count.wasm")
  }
  ```

- [ ] **Step 2: Write the failing DoD-4 test.** Append the end-to-end pipeline test. It seeds a real `.md` file (the host reads buffer text; `word-count` activates on markdown), opens it, lets the host activate the component on the background executor, and asserts the contributed status-bar item shows the live count — then mutates the buffer and asserts `on-change` updates it. The `fs:write` denial is asserted through the host's recorded denial log (the example requests no `fs:write`, so the call is default-denied and surfaced):
  ```rust
  /// §4 item 4 — the `word-count` example flows through the REAL pipeline and is DENIED `fs:write`.
  #[gpui::test]
  async fn word_count_flows_through_pipeline_and_is_denied_fs_write(cx: &mut TestAppContext) {
      let component = word_count_component_path();
      if !component.is_file() {
          panic!(
              "missing built word-count component at {component:?}; run `cargo xtask build-fixtures` \
               (CI builds it via the wasm32-wasip2 job). This gate requires the REAL component."
          );
      }

      // ── A real on-disk markdown workspace (LocalFs; the host read-file/read-text seam is real). ──
      let dir = tempfile::tempdir().expect("temp dir");
      let root = dir.path().to_path_buf();
      std::fs::write(root.join("notes.md"), "alpha beta gamma\n").expect("write notes.md");

      let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
      let (wb, vcx) =
          cx.add_window_view(|window, cx| Workbench::new(provider, root.clone(), window, cx));
      vcx.run_until_parked();

      // Load the built component as a contribution through the registry (the real install path).
      wb.update(vcx, |w, cx| {
          w.extension_host()
              .update(cx, |h, cx| h.load_component_for_test(&component, cx))
              .expect("word-count manifest parses and the component loads");
      });
      vcx.run_until_parked();

      // Open the markdown file → fires `onLanguage:markdown` → the host activates the instance,
      // which calls read-text (cap: editor:read, GRANTED) and set-status-item.
      wb.update(vcx, |w, cx| w.open_path_for_test(root.join("notes.md"), cx));
      vcx.run_until_parked();

      // ── (1) The contributed status-bar item shows the live word count (3). ──
      let item = wb.read_with(vcx, |w, cx| {
          w.status_bar()
              .read(cx)
              .contributed_item("word-count.count")
              .map(|i| i.text.clone())
      });
      assert_eq!(
          item.as_deref(),
          Some("3 words"),
          "the activated word-count extension must contribute the live count via set-status-item (§4.4)"
      );

      // ── (2) on-change updates the count: edit the buffer, re-pump, re-read. ──
      wb.update(vcx, |w, cx| {
          w.active_document_for_test()
              .update(cx, |d, cx| d.set_text_for_test("alpha beta gamma delta epsilon\n", cx));
      });
      vcx.run_until_parked();
      let updated = wb.read_with(vcx, |w, cx| {
          w.status_bar()
              .read(cx)
              .contributed_item("word-count.count")
              .map(|i| i.text.clone())
      });
      assert_eq!(
          updated.as_deref(),
          Some("5 words"),
          "on-change must re-run the guest and update the contributed item (§4.4 live count)"
      );

      // ── (3) DEFAULT-DENY: the example never declared `fs:write`; the host must record the denial. ──
      let denials = wb.read_with(vcx, |w, cx| w.extension_host().read(cx).denials_for_test());
      assert!(
          denials
              .iter()
              .any(|d| d.extension == "word-count" && d.capability == "fs:write"),
          "an undeclared fs:write call must be default-denied and surfaced, not reach the host (§4.4); got {denials:?}"
      );
  }
  ```

- [ ] **Step 3: Run it — Expected: FAIL** (the gate test code is new; it will fail to compile until the prior workstreams' `Workbench` test seams — `extension_host`, `load_component_for_test`, `open_path_for_test`, `status_bar().contributed_item`, `active_document_for_test`, `set_text_for_test`, `denials_for_test` — are present, then fail at runtime if the pipeline is wrong):
  ```
  cargo test -p lini-workbench integration_phase6::word_count_flows_through_pipeline_and_is_denied_fs_write
  ```
  Expected: FAIL.

- [ ] **Step 4: Implement — none in `extension`/host (those landed in S/X); add only the missing `Workbench` `#[cfg(test)]` accessors** if a prior workstream did not already expose them. In `crates/workbench/src/workbench.rs`, under the existing `#[cfg(test)]` accessor block, add exactly the read-only seams the gate needs (no product behavior):
  ```rust
  #[cfg(test)]
  impl Workbench {
      /// The live extension host entity (Phase-6 gate seam).
      pub(crate) fn extension_host(&self) -> &gpui::Entity<crate::ExtensionHost> {
          &self.extension_host
      }
      /// The status-bar entity (Phase-6 gate seam).
      pub(crate) fn status_bar(&self) -> &gpui::Entity<crate::status_bar::StatusBar> {
          &self.status_bar
      }
      /// Open a path into the focused pane synchronously for tests (the same path the explorer
      /// `OpenPath` event drives), so the gate need not route through the explorer entity.
      pub(crate) fn open_path_for_test(&mut self, path: std::path::PathBuf, cx: &mut gpui::Context<Self>) {
          self.open_path(path, cx);
      }
      /// The `Document` backing the active editor (Phase-6 gate seam).
      pub(crate) fn active_document_for_test(&self) -> gpui::Entity<lini_editor::Document> {
          self.active_document.clone()
      }
  }
  ```
  (If a prior workstream already added any of these, this step is a no-op for that accessor — do not duplicate.)

- [ ] **Step 5: Run it — Expected: PASS.**
  ```
  cargo test -p lini-workbench integration_phase6::word_count_flows_through_pipeline_and_is_denied_fs_write
  ```
  Expected: PASS.

- [ ] **Step 6: Gate + commit.**
  ```
  cargo xtask check
  git commit -am "test(workbench): Phase-6 DoD gate — word-count flows through the real pipeline + default-deny (§4.4)

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task G2: Phase-6 DoD gate — sandbox limits + built-ins-as-contributions (DoD items 5–6)

Two deterministic gate tests: a spinning guest is epoch-interrupted within `MAX_ACTIVATION_DEADLINE` (the epoch timer injected, not wall-clock), an over-cap guest is memory-denied; and the bundled themes + built-in command set are present in the registry-populated `ThemeSet`/`CommandRegistry` exactly as before.

**Files:**
- Modify: `crates/workbench/src/integration_phase6.rs`
- Test: the new tests in that module

Steps:

- [ ] **Step 1: Write the failing sandbox-limits test (DoD 5).** Uses the host's deterministic test fixtures that ship a spinning component and an over-cap component (built by the same `build-fixtures` step, or, if S exposes them as in-crate byte fixtures, loaded directly). The epoch is advanced manually past the deadline so the interrupt is deterministic:
  ```rust
  use lini_extension::limits::{MAX_ACTIVATION_DEADLINE, MAX_GUEST_MEMORY_BYTES};

  /// §4 item 5 — a spinning guest is epoch-interrupted within `MAX_ACTIVATION_DEADLINE`, and an
  /// over-cap guest is memory-denied. The epoch is advanced MANUALLY (deterministic, no wall clock).
  #[gpui::test]
  async fn sandbox_limits_interrupt_spinner_and_deny_over_cap(cx: &mut TestAppContext) {
      let dir = tempfile::tempdir().expect("temp dir");
      let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
      let (wb, vcx) = cx.add_window_view(|window, cx| {
          Workbench::new(provider, dir.path().to_path_buf(), window, cx)
      });
      vcx.run_until_parked();

      // ── (a) Epoch interrupt: activate the spinning fixture, advance the epoch past the deadline. ──
      let trap = wb.update(vcx, |w, cx| {
          w.extension_host().update(cx, |h, cx| {
              let inst = h.activate_spinner_fixture_for_test(cx);
              // Drive the injected epoch deadline manually past MAX_ACTIVATION_DEADLINE.
              h.advance_epoch_for_test(MAX_ACTIVATION_DEADLINE.saturating_add(1));
              h.join_instance_for_test(inst, cx)
          })
      });
      vcx.run_until_parked();
      assert!(
          trap.is_err(),
          "a guest spinning past MAX_ACTIVATION_DEADLINE must be epoch-interrupted (trap), not hang (§4.5)"
      );

      // ── (b) Memory cap: an over-cap allocation fails INSIDE the guest, never OOMs the host. ──
      let over_cap = wb.update(vcx, |w, cx| {
          w.extension_host().update(cx, |h, cx| {
              h.activate_over_cap_fixture_for_test(MAX_GUEST_MEMORY_BYTES, cx)
          })
      });
      vcx.run_until_parked();
      assert!(
          over_cap.is_err(),
          "a guest requesting past MAX_GUEST_MEMORY_BYTES must be memory-denied inside the sandbox (§4.5)"
      );
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL.**
  ```
  cargo test -p lini-workbench integration_phase6::sandbox_limits_interrupt_spinner_and_deny_over_cap
  ```
  Expected: FAIL.

- [ ] **Step 3: Implement — no host logic (it landed in S); add only the `ExtensionHost` `#[cfg(test)]` test fixtures** if S did not already expose them, in `crates/workbench/src/workbench.rs` (or wherever `ExtensionHost` lives), delegating to the `extension` crate's already-tested limit machinery. These are thin test seams over the host, not new product logic:
  ```rust
  #[cfg(test)]
  impl ExtensionHost {
      /// Activate the in-tree spinning component fixture; returns an instance handle.
      pub(crate) fn activate_spinner_fixture_for_test(&mut self, cx: &mut gpui::Context<Self>) -> InstanceId {
          self.activate_bytes(lini_extension::test_fixtures::SPINNER_WASM, cx)
      }
      /// Advance the injected epoch deadline (deterministic interrupt driver).
      pub(crate) fn advance_epoch_for_test(&mut self, ticks: u64) {
          self.engine_epoch_for_test().advance(ticks);
      }
      /// Join an instance, surfacing any trap (e.g. an epoch interrupt) as `Err`.
      pub(crate) fn join_instance_for_test(
          &mut self, id: InstanceId, cx: &mut gpui::Context<Self>,
      ) -> Result<(), lini_extension::HostError> {
          self.join(id, cx)
      }
      /// Activate the over-cap fixture under `cap` bytes; `Err` if memory is denied.
      pub(crate) fn activate_over_cap_fixture_for_test(
          &mut self, cap: usize, cx: &mut gpui::Context<Self>,
      ) -> Result<InstanceId, lini_extension::HostError> {
          self.activate_bytes_with_cap(lini_extension::test_fixtures::OVER_CAP_WASM, cap, cx)
      }
  }
  ```
  (Again: no-op for any seam S already exposed.)

- [ ] **Step 4: Run it — Expected: PASS.**
  ```
  cargo test -p lini-workbench integration_phase6::sandbox_limits_interrupt_spinner_and_deny_over_cap
  ```
  Expected: PASS.

- [ ] **Step 5: Write the failing built-ins-as-contributions regression (DoD 6).** Assert the registry-populated `ThemeSet`/`CommandRegistry` contain exactly the bundled themes + the built-in command set — i.e. loading built-ins *through* the registry changed nothing observable:
  ```rust
  use lini_commands::DEFAULT_KEYMAP_TOML;
  use lini_config::{ThemeSet, DEFAULT_CONFIG_TOML};

  /// §4 item 6 — built-ins load THROUGH the registry: the registry-populated ThemeSet and command
  /// set EQUAL the pre-registry baseline (same names present), so the pipeline is transparent.
  #[gpui::test]
  async fn builtins_load_through_registry_with_no_regression(cx: &mut TestAppContext) {
      let dir = tempfile::tempdir().expect("temp dir");
      let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
      let (wb, vcx) = cx.add_window_view(|window, cx| {
          Workbench::new(provider, dir.path().to_path_buf(), window, cx)
      });
      vcx.run_until_parked();

      // The registry-populated themes (what the workbench actually renders from).
      let mut registry_themes: Vec<String> = wb.read_with(vcx, |w, cx| {
          w.theme_set().read(cx).names().map(str::to_owned).collect()
      });
      registry_themes.sort();

      // The independent baseline: the pre-registry bundled ThemeSet built straight from config.
      let mut baseline_themes: Vec<String> = ThemeSet::bundled().names().map(str::to_owned).collect();
      baseline_themes.sort();
      assert_eq!(
          registry_themes, baseline_themes,
          "themes loaded THROUGH the registry must match the bundled baseline set (§4.6 no regression)"
      );

      // The registry-populated command set must contain every built-in command id from the default keymap.
      let registry_cmds: std::collections::BTreeSet<String> = wb.read_with(vcx, |w, cx| {
          w.command_registry().read(cx).command_ids().map(|c| c.as_str().to_owned()).collect()
      });
      for builtin in lini_commands::builtin_command_ids() {
          assert!(
              registry_cmds.contains(builtin.as_str()),
              "built-in command `{}` must be present in the registry-populated CommandRegistry (§4.6)",
              builtin.as_str()
          );
      }
      // Sanity: the comparison is non-vacuous (the default keymap references registered commands).
      assert!(
          !registry_cmds.is_empty() && !lini_commands::builtin_command_ids().is_empty(),
          "the built-ins regression must be non-vacuous"
      );
      let _ = (DEFAULT_CONFIG_TOML, DEFAULT_KEYMAP_TOML); // referenced for provenance of the baseline.
  }
  ```

- [ ] **Step 6: Run it — Expected: FAIL.**
  ```
  cargo test -p lini-workbench integration_phase6::builtins_load_through_registry_with_no_regression
  ```
  Expected: FAIL.

- [ ] **Step 7: Implement** — add only the missing `#[cfg(test)]` accessors `theme_set()`, `command_registry()` on `Workbench` (mirroring Step-4 of G1), if not already exposed. No product change.

- [ ] **Step 8: Run it — Expected: PASS.**
  ```
  cargo test -p lini-workbench integration_phase6::builtins_load_through_registry_with_no_regression
  ```
  Expected: PASS.

- [ ] **Step 9: Gate + commit.**
  ```
  cargo xtask check
  git commit -am "test(workbench): Phase-6 DoD gate — sandbox limits + built-ins-as-contributions (§4.5, §4.6)

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task G3: Phase-6 DoD gate — status bar + ⌘F + AccessKit roles (DoD items 7–8)

Three gate tests: the status bar renders cursor `line:col` + active language + contributed items; ⌘F finds within the active buffer with next/prev + match count; and AccessKit roles+labels are present for editor/explorer/tabs/palette/status-bar.

**Files:**
- Modify: `crates/workbench/src/integration_phase6.rs`
- Test: the new tests in that module

Steps:

- [ ] **Step 1: Write the failing status-bar test (DoD 7, part A).** Open a Rust file, move the cursor, and assert the status bar renders the live `line:col` and the active language:
  ```rust
  /// §4 item 7 — the status bar renders cursor position + active language (+ contributed items,
  /// covered by G1). Driven through the assembled workbench's live Document selection + registry.
  #[gpui::test]
  async fn status_bar_renders_cursor_and_language(cx: &mut TestAppContext) {
      let dir = tempfile::tempdir().expect("temp dir");
      let root = dir.path().to_path_buf();
      std::fs::write(root.join("a.rs"), "fn main() {}\nlet x = 1;\n").expect("write a.rs");
      let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
      let (wb, vcx) = cx.add_window_view(|window, cx| Workbench::new(provider, root.clone(), window, cx));
      vcx.run_until_parked();

      wb.update(vcx, |w, cx| w.open_path_for_test(root.join("a.rs"), cx));
      vcx.run_until_parked();

      // Move the caret to line 2, col 5.
      wb.update(vcx, |w, cx| {
          w.active_document_for_test()
              .update(cx, |d, cx| d.set_cursor_for_test(2, 5, cx));
      });
      vcx.run_until_parked();

      let (pos, lang) = wb.read_with(vcx, |w, cx| {
          let sb = w.status_bar().read(cx);
          (sb.cursor_text(), sb.language_text())
      });
      assert_eq!(pos, "2:5", "status bar must show the live cursor line:col (§4.7)");
      assert_eq!(lang, "Rust", "status bar must show the active language (§4.7)");
  }
  ```

- [ ] **Step 2: Run it — Expected: FAIL.**
  ```
  cargo test -p lini-workbench integration_phase6::status_bar_renders_cursor_and_language
  ```
  Expected: FAIL.

- [ ] **Step 3: Implement** — none beyond the `status_bar()` accessor from G1; `cursor_text`/`language_text` are the status-bar's own (already-landed) read methods. If absent, this fails and the status-bar workstream owes them — surface it, do not add product logic here.

- [ ] **Step 4: Run it — Expected: PASS.**
  ```
  cargo test -p lini-workbench integration_phase6::status_bar_renders_cursor_and_language
  ```
  Expected: PASS.

- [ ] **Step 5: Write the failing ⌘F test (DoD 7, part B).** Open a buffer, drive ⌘F through the real keymap, type a query, and assert match count + next/prev navigation move the active match and the count is correct (an independent in-test count over the buffer text is the oracle):
  ```rust
  /// §4 item 7 — buffer-local ⌘F (D12): find within the active buffer with next/prev + match count.
  /// The count is checked against an independent in-test occurrence count (oracle).
  #[gpui::test]
  async fn find_in_buffer_counts_and_navigates(cx: &mut TestAppContext) {
      cx.update(|cx| cx.bind_keys(crate::keymap::default_keymap()));
      let dir = tempfile::tempdir().expect("temp dir");
      let root = dir.path().to_path_buf();
      let text = "needle\nhay needle hay\nneedle at end needle\n";
      std::fs::write(root.join("doc.txt"), text).expect("write doc.txt");
      let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
      let (wb, vcx) = cx.add_window_view(|window, cx| Workbench::new(provider, root.clone(), window, cx));
      vcx.run_until_parked();

      wb.update(vcx, |w, cx| w.open_path_for_test(root.join("doc.txt"), cx));
      vcx.run_until_parked();

      // Open the find bar via the real ⌘F binding, then set the query.
      vcx.simulate_keystrokes("cmd-f");
      vcx.run_until_parked();
      wb.update(vcx, |w, cx| {
          w.find_bar().update(cx, |f, cx| f.set_query_for_test("needle", cx));
      });
      vcx.run_until_parked();

      // Independent oracle: literal occurrences of "needle" in the buffer.
      let oracle = text.matches("needle").count();
      assert_eq!(oracle, 4, "oracle sanity");

      let (count, active_before) = wb.read_with(vcx, |w, cx| {
          let f = w.find_bar().read(cx);
          (f.match_count(), f.active_match_index())
      });
      assert_eq!(count, oracle, "⌘F match count must equal the independent occurrence count (§4.7)");

      // next/prev move the active match deterministically (wrapping).
      wb.update(vcx, |w, cx| w.find_bar().update(cx, |f, cx| f.next_match(cx)));
      vcx.run_until_parked();
      let active_after = wb.read_with(vcx, |w, cx| w.find_bar().read(cx).active_match_index());
      assert_eq!(
          active_after, (active_before + 1) % count,
          "next must advance the active match (with wrap) (§4.7)"
      );
      wb.update(vcx, |w, cx| w.find_bar().update(cx, |f, cx| f.prev_match(cx)));
      vcx.run_until_parked();
      assert_eq!(
          wb.read_with(vcx, |w, cx| w.find_bar().read(cx).active_match_index()),
          active_before,
          "prev must return to the prior active match (§4.7)"
      );
  }
  ```

- [ ] **Step 6: Run it — Expected: FAIL.**
  ```
  cargo test -p lini-workbench integration_phase6::find_in_buffer_counts_and_navigates
  ```
  Expected: FAIL.

- [ ] **Step 7: Implement** — add the `find_bar()` `#[cfg(test)]` accessor on `Workbench` (mirroring G1 Step 4); the `set_query_for_test`/`match_count`/`active_match_index`/`next_match`/`prev_match` methods are the find bar's own (landed in the find workstream). No product change.

- [ ] **Step 8: Run it — Expected: PASS.**
  ```
  cargo test -p lini-workbench integration_phase6::find_in_buffer_counts_and_navigates
  ```
  Expected: PASS.

- [ ] **Step 9: Write the failing AccessKit roles test (DoD 8).** Assert the AccessKit tree exposes the required roles + non-empty labels for editor text area, explorer tree (tree/treeitem + expanded state), tab bar (tablist/tab), palette/quick-open (listbox/option), and status bar:
  ```rust
  use gpui::accesskit::Role;

  /// §4 item 8 — AccessKit roles+labels present for editor/explorer/tabs/palette/status-bar,
  /// asserted via the headless AccessKit tree (v1 scope: presence, not interaction parity).
  #[gpui::test]
  async fn accesskit_roles_present_for_core_chrome(cx: &mut TestAppContext) {
      let dir = tempfile::tempdir().expect("temp dir");
      let root = dir.path().to_path_buf();
      std::fs::write(root.join("a.rs"), "fn main() {}\n").expect("write a.rs");
      let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
      let (wb, vcx) = cx.add_window_view(|window, cx| Workbench::new(provider, root.clone(), window, cx));
      vcx.run_until_parked();

      // Open a file (editor + tab present) and the palette (listbox present).
      wb.update(vcx, |w, cx| w.open_path_for_test(root.join("a.rs"), cx));
      wb.update(vcx, |w, cx| w.open_command_palette(cx));
      vcx.run_until_parked();

      // Snapshot the AccessKit tree (a flat (role, label) list the workbench exposes for tests).
      let nodes: Vec<(Role, String)> = wb.read_with(vcx, |w, cx| w.accesskit_nodes_for_test(cx));

      let has = |role: Role| nodes.iter().any(|(r, l)| *r == role && !l.is_empty());
      assert!(has(Role::TextInput), "editor text area must expose a labelled text role (§4.8)");
      assert!(has(Role::Tree), "explorer must expose a labelled tree role (§4.8)");
      assert!(has(Role::TreeItem), "explorer rows must expose treeitem roles (§4.8)");
      assert!(has(Role::TabList), "the tab bar must expose a tablist role (§4.8)");
      assert!(has(Role::Tab), "tabs must expose tab roles (§4.8)");
      assert!(has(Role::ListBox), "the palette must expose a listbox role (§4.8)");
      assert!(has(Role::Label) || has(Role::GenericContainer),
          "the status bar must expose a labelled role (§4.8)");

      // Non-vacuous: at least one explorer treeitem carries an expanded-state label.
      assert!(
          nodes.iter().any(|(r, l)| *r == Role::TreeItem && (l.contains("expanded") || l.contains("collapsed"))),
          "an explorer treeitem must surface its expanded/collapsed state (§4.8)"
      );
  }
  ```
  (The exact `Role` variant names track the verified AccessKit API the A11y workstream pinned; reconcile the names against that workstream's chosen roles before running — they are load-bearing.)

- [ ] **Step 10: Run it — Expected: FAIL.**
  ```
  cargo test -p lini-workbench integration_phase6::accesskit_roles_present_for_core_chrome
  ```
  Expected: FAIL.

- [ ] **Step 11: Implement** — add the `accesskit_nodes_for_test(cx)` `#[cfg(test)]` accessor that walks the workbench's AccessKit surface (built by the A11y workstream) into the flat `(Role, String)` list. No new a11y product logic — only the test projection.

- [ ] **Step 12: Run it — Expected: PASS.**
  ```
  cargo test -p lini-workbench integration_phase6::accesskit_roles_present_for_core_chrome
  ```
  Expected: PASS.

- [ ] **Step 13: Gate + commit.**
  ```
  cargo xtask check
  git commit -am "test(workbench): Phase-6 DoD gate — status bar + ⌘F + AccessKit roles (§4.7, §4.8)

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task G4: Governance + CI reconciliation — PURE_CRATES, L3 preflight slot, the wasm32-wasip2 target + fixture-build job

Add `extension` to the coverage gate, confirm (with a test) the preflight L3 slot is reserved correctly, and add the `wasm32-wasip2` target + the `cargo xtask build-fixtures` step to CI so the host integration test always runs against a freshly built component.

**Files:**
- Modify: `xtask/src/coverage.rs` (add `"extension"` to `PURE_CRATES`)
- Modify: `xtask/src/preflight.rs` (add a confirming test only — the L3 slot already exists)
- Modify: `xtask/src/main.rs` (dispatch a new `build-fixtures` subcommand)
- Create: `xtask/src/build_fixtures.rs`
- Modify: `.github/workflows/ci.yml` (add the `wasm32-wasip2` target install + fixture build)
- Test: `xtask/src/preflight.rs` (new test), the coverage gate run

Steps:

- [ ] **Step 1: Write the failing preflight-confirmation test.** Add to the `#[cfg(test)] mod tests` block in `xtask/src/preflight.rs` a test that pins the reserved L3 `extension` slot (LAYERS = 3, allowed deps = core/config/commands, and the upward/`gpui` edges forbidden):
  ```rust
  #[test]
  fn extension_l3_slot_is_reserved_with_correct_deps() {
      // The reserved slot: extension is L3 with exactly core/config/commands allowed.
      assert_eq!(layer_of("extension"), Some(3));
      let allowed = allowed_deps_of("extension").expect("extension is in CRATE_DEPS");
      assert_eq!(allowed, &["core", "config", "commands"]);

      // A fixture extension depending on its allowed set passes; an upward edge (→ editor) fails.
      let d = TempDir::new().unwrap();
      let root = d.path();
      crate_with_dep(root, "core", &[]);
      crate_with_dep(root, "config", &["core"]);
      crate_with_dep(root, "commands", &["core", "config"]);
      crate_with_dep(root, "extension", &["core", "config", "commands"]);
      assert!(
          !check_layering_only(root)
              .iter()
              .any(|v| v.0.contains("crate `extension`") && v.0.contains("not allowed")),
          "extension → core/config/commands must be allowed"
      );

      // An upward edge extension → editor must be flagged.
      crate_with_dep(root, "text", &["core"]);
      crate_with_dep(root, "syntax", &["core", "text"]);
      crate_with_dep(root, "editor", &["core", "text", "syntax", "config", "commands"]);
      crate_with_dep(root, "extension", &["core", "config", "commands", "editor"]);
      assert!(
          check_layering_only(root)
              .iter()
              .any(|v| v.0.contains("crate `extension`") && v.0.contains("editor") && v.0.contains("not allowed")),
          "extension → editor (upward) must be forbidden"
      );
  }
  ```

- [ ] **Step 2: Run it — Expected: PASS** (the L3 slot is already reserved in `CRATE_DEPS`/`LAYERS` — this test *confirms* and locks it; if it fails, the slot drifted and must be fixed):
  ```
  cargo test -p xtask preflight::tests::extension_l3_slot_is_reserved_with_correct_deps
  ```
  Expected: PASS.

- [ ] **Step 3: Add `extension` to the coverage gate.** In `xtask/src/coverage.rs`, extend `PURE_CRATES` (the gate is vacuous until the crate exists on disk, so this is safe to land before/after the crate; once present it is enforced at ≥90%):
  ```rust
  const PURE_CRATES: &[&str] = &[
      "core", "text", "fs", "config", "syntax", "search", "commands", "extension",
  ];
  ```

- [ ] **Step 4: Verify the coverage gate runs `extension`.**
  ```
  cargo xtask coverage
  ```
  Expected: PASS at ≥90% on `lini-extension` (the host's capability/limit LOGIC is headlessly unit-tested per the S/X structure; the thin wasmtime glue is covered by `crates/extension/tests/host_integration.rs`). If below, the gap is in the S/X unit tests — surface it.

- [ ] **Step 5: Write the `build-fixtures` xtask step (failing on absence).** Create `xtask/src/build_fixtures.rs` that builds the `word-count` example (and any in-tree host fixtures) to `wasm32-wasip2` and exports the artifact path. It shells `cargo build` against the example's own `Cargo.toml` (the example is NOT a workspace member), targeting `wasm32-wasip2`:
  ```rust
  //! `cargo xtask build-fixtures`: build the out-of-workspace `wasm32-wasip2` example components
  //! (the `word-count` extension) that the host integration tests + the Phase-6 gate load.

  use std::process::{Command, ExitCode};

  /// Build `extensions/word-count` to a `wasm32-wasip2` component under `target/wasm32-wasip2/release`.
  pub fn run(root: &std::path::Path) -> ExitCode {
      let example = root.join("extensions/word-count");
      if !example.join("Cargo.toml").is_file() {
          eprintln!("build-fixtures: no example at {example:?} (extensions/word-count/Cargo.toml)");
          return ExitCode::FAILURE;
      }
      let status = Command::new("cargo")
          .args([
              "build",
              "--release",
              "--target",
              "wasm32-wasip2",
              "--manifest-path",
          ])
          .arg(example.join("Cargo.toml"))
          .arg("--target-dir")
          .arg(root.join("target"))
          .status();
      match status {
          Ok(s) if s.success() => {
              let artifact = root.join("target/wasm32-wasip2/release/word_count.wasm");
              println!("build-fixtures: built {}", artifact.display());
              ExitCode::SUCCESS
          }
          Ok(_) => {
              eprintln!("build-fixtures: cargo build failed (is the wasm32-wasip2 target installed?)");
              ExitCode::FAILURE
          }
          Err(e) => {
              eprintln!("build-fixtures: failed to spawn cargo: {e}");
              ExitCode::FAILURE
          }
      }
  }
  ```

- [ ] **Step 6: Dispatch the subcommand.** In `xtask/src/main.rs`, add `mod build_fixtures;` and a match arm mirroring the `coverage` arm:
  ```rust
  Some("build-fixtures") => {
      let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
      #[allow(
          clippy::expect_used,
          reason = "xtask always lives under the workspace root"
      )]
      let root = root.parent().expect("xtask is under the workspace root");
      build_fixtures::run(root)
  }
  ```
  And add `build-fixtures` to the usage string in both the unknown-subcommand and no-subcommand arms.

- [ ] **Step 7: Run it — Expected: PASS** (builds the example component; requires the target, added to CI in Step 8 and installable locally via `rustup target add wasm32-wasip2`):
  ```
  rustup target add wasm32-wasip2 && cargo xtask build-fixtures
  ```
  Expected: PASS — emits `target/wasm32-wasip2/release/word_count.wasm`.

- [ ] **Step 8: Add the `wasm32-wasip2` target + fixture build to CI.** In `.github/workflows/ci.yml`, insert a step after "Install Rust toolchain" and before "Build" (so the component exists for the Test step that runs the host integration + the Phase-6 gate):
  ```yaml
      - name: Add wasm32-wasip2 target
        # The extension host's integration test + the Phase-6 DoD gate load a real wasm component;
        # this target compiles the out-of-workspace `extensions/word-count` example.
        run: rustup target add wasm32-wasip2
      - name: Build wasm fixtures
        # Builds extensions/word-count → target/wasm32-wasip2/release/word_count.wasm, which
        # crates/extension/tests/host_integration.rs and integration_phase6.rs consume. Kept tiny
        # so build time is bounded (spec §7).
        run: cargo xtask build-fixtures
  ```

- [ ] **Step 9: Validate CI YAML + the full gate.**
  ```
  cargo xtask check
  ```
  Expected: PASS (fmt/clippy/test/preflight green; coverage covers `extension`).

- [ ] **Step 10: Commit.**
  ```
  git commit -am "ci(xtask): add extension to PURE_CRATES + wasm32-wasip2 target & build-fixtures (§4.1)

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

### Task G5: Docs reconciliation — lini.wit API-reference book page + master §10/README/charter/umbrella status flips

Generate the `lini.wit` API-reference page in the architecture book, then flip every status surface to Phase 6 LANDED: master §10, the README banner, the umbrella status, and confirm the `extension` charter is complete.

**Files:**
- Create: `docs/book/src/lini-wit.md`
- Modify: `docs/book/src/SUMMARY.md`
- Modify: `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` (master §10 Phase 6 → LANDED)
- Modify: `README.md` (status banner)
- Modify: `crates/extension/AGENTS.md` (confirm complete — no template banner; this is a verification step, the charter is authored by the crate-scaffold workstream)
- Test: `cargo xtask book` (mdbook build), `cargo xtask preflight` (charter/index reconcile)

Steps:

- [ ] **Step 1: Generate the `lini.wit` API-reference book page.** Create `docs/book/src/lini-wit.md` mirroring the frozen `crates/extension/wit/lini.wit` (§3.3), documenting each import's required capability and each export's trigger. The page embeds the exact frozen WIT (the compat test in the S-workstream pins the source; this page is the human reference):
  ```markdown
  # The `lini.wit` host contract (v0, frozen)

  Lini extensions are WebAssembly **components** that import host capabilities and export
  lifecycle handlers, described by a single semver'd WIT world: `lini:ext@0.1.0`. v0 is **frozen**
  (a compatibility test in `lini-extension` pins it); the contract evolves **additively** thereafter
  per [`evolve-the-wit-contract`](https://…/docs/workflows/evolve-the-wit-contract.md).

  ## The world

  ```wit
  package lini:ext@0.1.0;

  interface types {
    record range { start: u32; end: u32; }       // byte offsets in the active buffer
    record edit  { range: range; text: string; } // applied as ONE transaction
    enum level { debug, info, warn, error }
    variant io-error { not-found, denied, other(string) }
  }

  world extension {
    use types.{ range, edit, level, io-error };

    // ---- host imports = capabilities the guest may call (default-deny per manifest) ----
    import log: func(lvl: level, msg: string);
    import exec-command: func(id: string);                              // cap: commands
    import read-text: func() -> string;                                // cap: editor:read
    import read-selection: func() -> range;                            // cap: editor:read
    import apply-edit: func(edits: list<edit>) -> result<_, string>;   // cap: editor:write (mediated txn)
    import add-decoration: func(r: range, kind: string);               // cap: editor:write (mediated)
    import read-file: func(path: string) -> result<list<u8>, io-error>;// cap: fs:read <glob>
    import set-status-item: func(id: string, text: string);            // contributed status-bar item
    import notify: func(lvl: level, msg: string);

    // ---- guest exports ----
    export activate: func();
    export on-command: func(id: string);
    export on-change: func();   // active document changed
  }
  ```

  ## Imports → required capability

  | Import | Capability (manifest) | Denial behaviour |
  |--------|-----------------------|------------------|
  | `log`, `notify` | none (always available) | n/a |
  | `exec-command` | `commands` | traps the instance |
  | `read-text`, `read-selection` | `editor:read` | traps the instance |
  | `apply-edit`, `add-decoration` | `editor:write` | `apply-edit` returns `err`; `add-decoration` traps |
  | `read-file` | `fs:read <glob>` | returns `io-error::denied` |
  | `set-status-item` | the contributed item id | traps if the id is not contributed |

  Capabilities are **default-deny**: an import whose capability the manifest did not request is
  refused before reaching the host resource (a `result`-typed import returns its error variant; an
  infallible import traps the instance). `apply-edit` is the **only** write path into the buffer and
  lands as a single `text` transaction through the existing undo/anchor machinery — never raw view
  access.

  ## Exports → trigger

  | Export | Fired when |
  |--------|-----------|
  | `activate` | an `activationEvent` matches (e.g. `onLanguage:markdown`) — lazy, once per instance |
  | `on-command` | a contributed command the extension owns is executed |
  | `on-change` | the active document changed |

  ## Limits

  Each code extension runs as a component in its own `Store` on the background executor, with
  **epoch-deadline interruption** (`MAX_ACTIVATION_DEADLINE`) and a **linear-memory cap**
  (`MAX_GUEST_MEMORY_BYTES`) enforced for real. `net` allowlist + fuel accounting are typed and
  surfaced but not fully wired in v1.
  ```
  (Fix the two `https://…` placeholders to the book's actual relative link to the workflow page before committing — they are load-bearing links, not prose.)

- [ ] **Step 2: Add the page to the book's SUMMARY.** Edit `docs/book/src/SUMMARY.md`:
  ```markdown
  # Summary

  - [Introduction](./introduction.md)
  - [Architecture](./architecture.md)
  - [The `lini.wit` host contract](./lini-wit.md)
  ```

- [ ] **Step 3: Build the book — Expected: PASS.**
  ```
  cargo xtask book
  ```
  Expected: PASS (mdbook resolves the new SUMMARY entry; no broken links).

- [ ] **Step 4: Flip master §10 Phase 6 → LANDED.** In `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`, replace the Phase 6 bullet (currently a planned, future-tense entry) with the LANDED summary, matching the house style of the Phase 3/4/5 LANDED bullets (✓ **LANDED.**, crate-by-crate, with the gate met + deferrals). Concretely, change the opening from:
  ```
  - **Phase 6 — Extension scaffolding + polish.** `extension` (contribution registry; …
  ```
  to a `✓ **LANDED.**`-prefixed entry naming: `extension` (L3, GPU-free) — `manifest`/`registry`/`activation`/`capability`/`limits`/`host` + frozen `lini.wit@0.1.0` (compat-pinned), default-deny `GrantSet`, epoch-interrupt + `StoreLimits` memory cap; the `word-count` example through the real pipeline (activate→read-text→set-status-item, `fs:write` denied); built-ins-as-contributions (themes + command set via the registry); `workbench` surfaces — `StatusBar` (cursor/language/contributed items), buffer-local ⌘F (D12), AccessKit roles+labels; **Gate met:** `integration_phase6` asserts §4 items 4–8 with the cross-cutting `[REVIEW]`. **Deferred:** marketplace/third-party install, rich/web views, quick-picks → i3; LSP/semantic tokens → i2; settings/keybinding GUI (D14) → i2; `net` allowlist + fuel fully wired; set-selection/multi-buffer edits → post-v1.

- [ ] **Step 5: Flip the README status banner.** In `README.md`, update the `> **Status:**` block from "Phases 0–5 shipped" to include Phase 6, mirroring the existing dense one-paragraph style: append the `extension` (L3 wasmtime host + frozen `lini.wit` + `word-count` dogfood + default-deny capabilities + epoch/memory limits), status bar, buffer-local ⌘F, and AccessKit roles deliverables, and update the "v1 builds …" sentence to mention the extension host + status bar + a11y. Keep the `cargo run -p lini` line as-is.

- [ ] **Step 6: Flip the umbrella/build-progress status.** Update the umbrella status surface (the README banner from Step 5 is the public one; if a separate plans-level status doc exists it is owned by the master-session memory and is out of this workstream's file scope — note it for the orchestrator rather than editing memory). No additional file edit here beyond confirming README + master §10 agree.

- [ ] **Step 7: Confirm the `extension` charter is complete (verification, not authoring).** The charter is authored by the crate-scaffold workstream; this step only *asserts* preflight is satisfied — the charter has all eight required sections, no "Copy this file to" template banner, and its "Allowed dependencies" names `lini-core`, `lini-config`, `lini-commands`. Run:
  ```
  cargo xtask preflight
  ```
  Expected: PASS — `extension` charter complete, in the root index, layering reconciled. If it flags the charter, the scaffold workstream owes the fix; surface it, do not patch the charter from here.

- [ ] **Step 8: Final full gate.**
  ```
  cargo xtask check && cargo xtask coverage && cargo xtask book
  ```
  Expected: ALL PASS — fmt + clippy + test (incl. `integration_phase6` + the host integration test against the built component) + preflight green, coverage ≥90% incl. `extension`, book builds with the `lini.wit` page.

- [ ] **Step 9: Commit.**
  ```
  git commit -am "docs(book): add lini.wit API reference; flip Phase 6 → LANDED across master/README (§4.3)

  Co-Authored-By: Claude Opus 4.8 <noreply@anthropic.com>"
  ```

---

**DoD → task coverage checklist (spec §4):**

| §4 DoD item | Satisfied by |
|---|---|
| 1. `cargo xtask check` green; CI green incl. wasm fixture build + `extension` in PURE_CRATES | G4 (PURE_CRATES, wasm32-wasip2 target, build-fixtures job), G5 Step 8 (final gate) |
| 2. `extension` charter-first; preflight L3 slot reserved; charter "Allowed deps" match | G4 Step 1–2 (L3-slot confirmation test), G5 Step 7 (charter completeness via preflight) |
| 3. `lini.wit` v0 frozen + compat test; generated API-reference page in the book | G5 Step 1–3 (`docs/book/src/lini-wit.md` + SUMMARY + `cargo xtask book`) — the compat test itself is the S-workstream's keystone |
| 4. `word-count` flows through the real pipeline; `fs:write` denied; built in CI | **G1 [REVIEW]** (`word_count_flows_through_pipeline_and_is_denied_fs_write`), G4 Step 5–8 (CI build) |
| 5. Sandbox limits: epoch-interrupt + memory-deny, deterministic | G2 (`sandbox_limits_interrupt_spinner_and_deny_over_cap`, manual epoch advance) |
| 6. Built-ins-as-contributions; no-regression test | G2 (`builtins_load_through_registry_with_no_regression`) |
| 7. Status bar (cursor/language/contributed items) + ⌘F (next/prev + count) | G1 (contributed item), G3 (`status_bar_renders_cursor_and_language`, `find_in_buffer_counts_and_navigates`) |
| 8. AccessKit roles+labels for editor/explorer/tabs/palette/status-bar | G3 (`accesskit_roles_present_for_core_chrome`) |
| 9. Phase-6 DoD gate mirroring `integration_phase5.rs`, asserting items 4–8, keystone `[REVIEW]` | **G1 [REVIEW]** + G2 + G3 (the whole `integration_phase6.rs` module) |

Scope covered: G1→§4.4 (+ item 9 keystone); G2→§4.5, §4.6; G3→§4.7, §4.8; G4→§4.1, §4.2, and the CI half of §4.4; G5→§4.3 plus the master §10 "Phase 6 → LANDED", README, umbrella, and `extension`-charter reconciliation.


---


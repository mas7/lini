//! Workbench-level actions and the data-driven `default_keymap()`.
//!
//! # The model (Task 17)
//!
//! Keystroke DISPATCH still flows through gpui key-contexts: each surface
//! (`Editor`, `Explorer`, `Pane`, `Splits`, `Workbench`) keeps its `actions!`
//! structs and its `on_action` listeners unchanged. What moved to data is the
//! BINDING SOURCE: [`default_keymap`] no longer hardcodes the chord→action list.
//! Instead it COMPILES the bundled, layered keymap TOML
//! ([`lini_commands::DEFAULT_KEYMAP_TOML`]) into the `Vec<gpui::KeyBinding>` the
//! binary passes to `cx.bind_keys(...)`.
//!
//! Each parsed [`lini_commands::Binding`] is mapped:
//!
//! - `command: CommandId` → a concrete gpui `Action` via a registration table
//!   split across the surfaces ([`lini_editor::bind_command`], the explorer / pane /
//!   splits `bind_command`s, and [`bind_workbench_command`] here). An id no surface
//!   owns is skipped and logged.
//! - `when: WhenClause` → the gpui key-context via [`when_to_context`]
//!   (`editorFocused`→`"Editor"`, `explorerFocused`→`"Explorer"`,
//!   `paneFocused`→`"Pane"`, `splitsFocused`→`"Splits"`, `True`/empty→global `None`).
//!   A `when` shape this mapper can't translate is skipped and logged.
//!
//! The bundled keymap uses only single-key `when`s, so the mapping is 1:1 and the
//! migration snapshot (`default_keymap_composition`) asserts nothing is dropped.
//!
//! `default_keymap()` is structured so a user layer can be appended later (Task 20
//! wires the on-disk user file) without touching the call site in the binary.

use gpui::KeyBinding;
use lini_commands::{Keymap, WhenClause, DEFAULT_KEYMAP_TOML};

// ── Actions ────────────────────────────────────────────────────────────────────
//
// Declared in a private module so the `actions!`-generated unit structs do NOT
// appear on the crate's public surface (no `missing_docs` allow needed).

mod actions {
    gpui::actions!(
        workbench,
        [
            ToggleSidebar,
            SaveFile,
            ToggleQuickOpen,
            ToggleCommandPalette,
            FocusSearch
        ]
    );
}

pub(crate) use actions::{
    FocusSearch, SaveFile, ToggleCommandPalette, ToggleQuickOpen, ToggleSidebar,
};

// ── when → gpui key-context ──────────────────────────────────────────────────────

/// Map a binding's [`WhenClause`] to the gpui key-context string that scopes its
/// `KeyBinding`.
///
/// The bundled keymap uses only single-key `when`s (one focus key per surface) plus
/// the always-applicable global guard, so this mapping is total over the data:
///
/// - [`WhenClause::True`] → `Ok(None)` (global, no key-context).
/// - `editorFocused` → `"Editor"`, `explorerFocused` → `"Explorer"`,
///   `paneFocused` → `"Pane"`, `splitsFocused` → `"Splits"`.
///
/// Any other shape (a compound `&&`/`||`, a negation, an unknown key) yields
/// `Err(())` so the caller can skip + log that binding rather than silently
/// binding it globally.
fn when_to_context(when: &WhenClause) -> Result<Option<&'static str>, ()> {
    match when {
        WhenClause::True => Ok(None),
        WhenClause::Key(k) => match k.as_str() {
            "editorFocused" => Ok(Some("Editor")),
            "explorerFocused" => Ok(Some("Explorer")),
            "paneFocused" => Ok(Some("Pane")),
            "splitsFocused" => Ok(Some("Splits")),
            "findFocused" => Ok(Some("Find")),
            _ => Err(()),
        },
        _ => Err(()),
    }
}

// ── Registration table (workbench surface) ───────────────────────────────────────

/// Compile one data-driven binding for a `workbench.*` command into a gpui [`KeyBinding`].
///
/// Returns `None` for any id this surface does not own, so [`default_keymap`] can fall
/// through to the other surfaces' registration helpers. The `actions!` structs stay
/// private to this module.
///
/// `workbench.commandPalette` and `workbench.focusSearch` are defined here now; their
/// handlers are wired in [`crate::Workbench`] (the command palette's behaviour is
/// completed in Task 18).
pub(crate) fn bind_workbench_command(
    command: &str,
    keystroke: &str,
    context: Option<&str>,
) -> Option<KeyBinding> {
    Some(match command {
        "workbench.saveFile" => KeyBinding::new(keystroke, actions::SaveFile, context),
        "workbench.toggleSidebar" => KeyBinding::new(keystroke, actions::ToggleSidebar, context),
        "workbench.quickOpen" => KeyBinding::new(keystroke, actions::ToggleQuickOpen, context),
        "workbench.commandPalette" => {
            KeyBinding::new(keystroke, actions::ToggleCommandPalette, context)
        }
        "workbench.focusSearch" => KeyBinding::new(keystroke, actions::FocusSearch, context),
        _ => return None,
    })
}

/// Compile a single `(command, keystroke, context)` triple into a gpui [`KeyBinding`]
/// by trying every surface's registration helper in turn.
///
/// Returns `None` (the caller skips + logs) when no surface owns `command`.
fn compile_binding(command: &str, keystroke: &str, context: Option<&str>) -> Option<KeyBinding> {
    lini_editor::bind_command(command, keystroke, context)
        .or_else(|| crate::explorer::bind_explorer_command(command, keystroke, context))
        .or_else(|| crate::pane::bind_pane_command(command, keystroke, context))
        .or_else(|| crate::split::bind_command(command, keystroke, context))
        .or_else(|| bind_workbench_command(command, keystroke, context))
}

// ── default_keymap ─────────────────────────────────────────────────────────────

/// The ordered keymap layers, lowest priority first.
///
/// Layer 0 is always the bundled default. When a user-keymap TOML string is provided its
/// content is appended as layer 1 (last-layer-wins semantics). This is the single seam
/// that injects user overrides without touching any other call site.
fn keymap_layers(user_keymap_toml: Option<&str>) -> Vec<&str> {
    let mut layers: Vec<&str> = vec![DEFAULT_KEYMAP_TOML];
    if let Some(user) = user_keymap_toml {
        layers.push(user);
    }
    layers
}

/// Compile the composed keymap from the bundled default plus an optional user layer.
///
/// Loads the layered keymap TOML (bundled default + optional user override), parses it
/// with [`Keymap::parse_layered`] (last-layer-wins), and compiles each
/// [`lini_commands::Binding`] into a gpui [`KeyBinding`]:
///
/// - the `command` is resolved to a concrete `Action` via the per-surface registration
///   table ([`compile_binding`]); an unregistered id is skipped + logged;
/// - the `when` is mapped to a gpui key-context via [`when_to_context`]; an untranslatable
///   `when` is skipped + logged.
///
/// When `user_keymap_toml` is `Some`, any binding in the user layer whose `(key, when)`
/// pair matches a bundled binding overrides it (last-layer-wins).  A user binding for a
/// new `(key, when)` pair is simply added.  Malformed user-layer entries degrade
/// per-binding — the bundled bindings are always compiled first.
///
/// Returns the `Vec<KeyBinding>` the binary passes to `cx.bind_keys(...)`.
/// Parse-time [`lini_commands::KeymapError`]s are non-fatal (the keymap degrades gracefully)
/// and are logged.
///
/// # Note
///
/// [`default_keymap`] is a convenience alias for `default_keymap_with_user(None)`.
pub fn default_keymap_with_user(user_keymap_toml: Option<&str>) -> Vec<KeyBinding> {
    let layers = keymap_layers(user_keymap_toml);
    let (keymap, errors) = Keymap::parse_layered(&layers);
    for err in &errors {
        lini_editor::diag::error("keymap parse", err);
    }

    let mut bindings = Vec::new();
    for binding in keymap.bindings() {
        let context = match when_to_context(&binding.when) {
            Ok(ctx) => ctx,
            Err(()) => {
                let msg = format!(
                    "skipping binding for {:?} — unmappable `when` {:?}",
                    binding.command.as_str(),
                    binding.when
                );
                lini_editor::diag::error("keymap", &msg);
                continue;
            }
        };
        let keystroke = binding.key.to_string();
        match compile_binding(binding.command.as_str(), &keystroke, context) {
            Some(kb) => bindings.push(kb),
            None => {
                let msg = format!(
                    "skipping unregistered command {:?} (key {keystroke:?})",
                    binding.command.as_str()
                );
                lini_editor::diag::error("keymap", &msg);
            }
        }
    }
    bindings
}

/// Compile the full application keymap from the bundled default only.
///
/// A convenience alias for `default_keymap_with_user(None)`.  The binary calls this at
/// startup when no user keymap has been loaded yet; `reconcile_config` calls
/// `default_keymap_with_user(Some(…))` when a user layer is configured.
pub fn default_keymap() -> Vec<KeyBinding> {
    default_keymap_with_user(None)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::collections::HashSet;

    /// The identity tuple that compares one gpui `KeyBinding` member-for-member:
    /// `(canonical keystroke string, gpui key-context | "", action name)`.
    ///
    /// - The keystroke is gpui's own `unparse()` so modifier order and source format
    ///   never affect equality (the data path renders via `Keystroke::to_string()`, the
    ///   oracle uses raw literals — both normalize through gpui here).
    /// - The context uses the predicate's `Display` (`"Editor"`, `"Explorer"`, …);
    ///   a global binding (no predicate) is the empty string.
    /// - The action identity is the gpui action `name()` (e.g. `"editor::MoveLeft"`).
    fn binding_key(kb: &KeyBinding) -> (String, String, &'static str) {
        let keystroke = kb
            .keystrokes()
            .iter()
            .map(|k| k.unparse())
            .collect::<Vec<_>>()
            .join(" ");
        let context = kb.predicate().map(|p| p.to_string()).unwrap_or_default();
        let action = kb.action().name();
        (keystroke, context, action)
    }

    fn binding_set(bindings: &[KeyBinding]) -> HashSet<(String, String, &'static str)> {
        bindings.iter().map(binding_key).collect()
    }

    /// The union of the five RETIRED hardcoded keymaps — the migration oracle. The
    /// data-driven `default_keymap()` must reproduce this set exactly, PLUS the two new
    /// overlay bindings introduced in Phase 5.
    ///
    /// # Workbench context: `Some("Workbench")` → global (`None`)
    ///
    /// The retired workbench keymap scoped `cmd-s` / `cmd-b` / `cmd-p` to the `"Workbench"`
    /// key-context. The data-driven bundled TOML (Task 11, already reviewed) intentionally
    /// gives them NO `when`, which `when_to_context` maps to the GLOBAL context (`None`).
    /// This is a faithful, intentional migration: `"Workbench"` is the OUTERMOST view's
    /// key-context, so a binding scoped to it is active for any focus inside the workbench —
    /// exactly the same reachability as a global binding. The migration preserves the
    /// `(keystroke, action)` identity of every workbench binding; only the redundant
    /// context scoping is dropped. The oracle therefore builds the workbench bindings with
    /// the AS-MIGRATED global context so the snapshot's member-for-member equality holds.
    fn retired_hardcoded_union() -> Vec<KeyBinding> {
        let mut v = lini_editor::default_keymap();
        v.extend(crate::explorer::explorer_keymap());
        v.extend(crate::pane::pane_keymap());
        v.extend(crate::split::splits_keymap());
        // Workbench-owned (pre-Phase-5): cmd-s SaveFile, cmd-b ToggleSidebar, cmd-p ToggleQuickOpen.
        // Migrated to the global context (see the doc comment above).
        v.extend([
            KeyBinding::new("cmd-s", actions::SaveFile, None),
            KeyBinding::new("cmd-b", actions::ToggleSidebar, None),
            KeyBinding::new("cmd-p", actions::ToggleQuickOpen, None),
        ]);
        v
    }

    /// MIGRATION SNAPSHOT (Task 17, `[REVIEW]`). The data-driven `default_keymap()` must
    /// produce a binding set that is EQUAL, member-for-member, to the union of the five
    /// retired hardcoded keymaps — every `(keystroke, key-context, action)` preserved with
    /// NOTHING dropped — PLUS exactly the two NEW overlay bindings:
    ///   `cmd-k` → workbench.commandPalette, `cmd-shift-f` → workbench.focusSearch.
    /// (`cmd-p` → quickOpen already existed via Task 16.) Phase 6 (C8) then appended the four
    /// ⌘F find bindings to `pane_keymap()` (oracle → 43); Phase-1 clipboard then added the
    /// four ⌘X/⌘C/⌘V/⌘A editor bindings (oracle → 47); Phase-1 word motion then added the four
    /// shift-alt-left/right + ctrl-left/right editor bindings (oracle → 51); Phase-1 delete-word
    /// then added alt-backspace/alt-delete/ctrl-backspace (oracle → 54); Phase-1 indent then added
    /// the tab/shift-tab editor bindings (oracle → 56); Phase-1 move-line then added the
    /// alt-up/alt-down editor bindings (oracle → 58); Phase-1 duplicate-line then added the
    /// shift-alt-up/shift-alt-down editor bindings (oracle → 60); Phase-1 delete-line then added
    /// the cmd-shift-k editor binding (oracle → 61); Phase-1 join-lines then added the ctrl-shift-j
    /// editor binding (oracle → 62); Phase-1 transpose then added the ctrl-t editor binding
    /// (oracle → 63); Phase-1 open-line then added the cmd-enter / cmd-shift-enter editor bindings
    /// (oracle → 65); Phase-1 toggle-comment then added the cmd-/ toggleLineComment and shift-alt-a
    /// toggleBlockComment editor bindings, so the oracle now totals 67.
    #[test]
    fn default_keymap_composition() {
        let data_driven = default_keymap();
        let data_set = binding_set(&data_driven);

        // Set has no duplicate tuples (every binding is distinct by identity).
        assert_eq!(
            data_set.len(),
            data_driven.len(),
            "data-driven keymap must have no duplicate (keystroke, context, action) tuples"
        );

        // The retired union plus the two new overlay bindings (global, matching the bundled
        // TOML which gives them no `when`).
        let mut expected = retired_hardcoded_union();
        expected.push(KeyBinding::new(
            "cmd-k",
            actions::ToggleCommandPalette,
            None,
        ));
        expected.push(KeyBinding::new("cmd-shift-f", actions::FocusSearch, None));
        // Six multi-cursor / smart-select bindings (Phase 1, Workstream F). These are NOT in any
        // retired hardcoded keymap, so we cannot pull them from `retired_hardcoded_union()`.
        // Build them through `lini_editor::bind_command` — the same table the data-driven path
        // uses — so the oracle stays in sync with the registration table automatically.
        #[allow(clippy::unwrap_used)]
        {
            expected.push(
                lini_editor::bind_command("editor.addCursorAbove", "cmd-alt-up", Some("Editor"))
                    .unwrap(),
            );
            expected.push(
                lini_editor::bind_command("editor.addCursorBelow", "cmd-alt-down", Some("Editor"))
                    .unwrap(),
            );
            expected.push(
                lini_editor::bind_command(
                    "editor.addSelectionToNextMatch",
                    "cmd-d",
                    Some("Editor"),
                )
                .unwrap(),
            );
            expected.push(
                lini_editor::bind_command("editor.selectAllMatches", "cmd-shift-l", Some("Editor"))
                    .unwrap(),
            );
            expected.push(
                lini_editor::bind_command(
                    "editor.expandSelection",
                    "ctrl-shift-cmd-right",
                    Some("Editor"),
                )
                .unwrap(),
            );
            expected.push(
                lini_editor::bind_command(
                    "editor.shrinkSelection",
                    "ctrl-shift-cmd-left",
                    Some("Editor"),
                )
                .unwrap(),
            );
        }
        let expected_set = binding_set(&expected);

        // Total binding count is exactly 62 (37 retired + 2 overlays + 4 ⌘F find bindings
        // + 4 ⌘X/⌘C/⌘V/⌘A clipboard bindings + 4 word-motion bindings + 3 delete-word bindings
        // + 2 tab/shift-tab indent bindings + 2 alt-up/alt-down move-line bindings
        // + 2 shift-alt-up/shift-alt-down duplicate-line bindings
        // + 1 cmd-shift-k delete-line binding + 1 ctrl-shift-j join-lines binding
        // + 1 ctrl-t transpose binding
        // + 2 cmd-enter/cmd-shift-enter open-line bindings
        // + 2 cmd-//shift-alt-a toggle-comment bindings
        // + 6 multi-cursor/smart-select bindings (oracle → 73).
        const EXPECTED_BINDING_COUNT: usize = 73;
        assert_eq!(
            expected_set.len(),
            EXPECTED_BINDING_COUNT,
            "the migration oracle must define exactly {EXPECTED_BINDING_COUNT} distinct bindings"
        );

        // Nothing dropped: the data-driven set must contain every retired binding.
        let missing: Vec<_> = expected_set.difference(&data_set).collect();
        assert!(
            missing.is_empty(),
            "data-driven keymap DROPPED bindings present in the oracle: {missing:?}"
        );

        // Nothing extra: the data-driven set must add nothing beyond the oracle.
        let extra: Vec<_> = data_set.difference(&expected_set).collect();
        assert!(
            extra.is_empty(),
            "data-driven keymap added bindings NOT in the oracle: {extra:?}"
        );

        // Member-for-member equality, and the exact 39 count on the live keymap.
        assert_eq!(
            data_set, expected_set,
            "data-driven keymap must equal the retired union + 2 new overlay bindings"
        );
        assert_eq!(
            data_driven.len(),
            EXPECTED_BINDING_COUNT,
            "data-driven default_keymap() must contain exactly {EXPECTED_BINDING_COUNT} bindings"
        );
    }

    /// Stronger "nothing dropped" guard, independent of the context-scoping migration:
    /// the `(keystroke, action)` identity of EVERY retired hardcoded binding survives into
    /// the data-driven keymap. Even if a future change to `when_to_context` altered a
    /// surface's context, this proves no command's chord→action TARGET was lost.
    #[test]
    fn every_retired_keystroke_action_pair_survives() {
        let pair = |kb: &KeyBinding| -> (String, &'static str) {
            let (ks, _ctx, action) = binding_key(kb);
            (ks, action)
        };
        let data_pairs: HashSet<(String, &'static str)> =
            default_keymap().iter().map(pair).collect();

        // The retired union uses the pre-migration `Some("Workbench")` context here too, but we
        // ignore context entirely — only (keystroke, action) is compared.
        let mut oracle = lini_editor::default_keymap();
        oracle.extend(crate::explorer::explorer_keymap());
        oracle.extend(crate::pane::pane_keymap());
        oracle.extend(crate::split::splits_keymap());
        oracle.extend([
            KeyBinding::new("cmd-s", actions::SaveFile, Some("Workbench")),
            KeyBinding::new("cmd-b", actions::ToggleSidebar, Some("Workbench")),
            KeyBinding::new("cmd-p", actions::ToggleQuickOpen, Some("Workbench")),
        ]);

        for kb in &oracle {
            let p = pair(kb);
            assert!(
                data_pairs.contains(&p),
                "retired (keystroke, action) pair {p:?} is missing from the data-driven keymap"
            );
        }
    }

    /// Every binding in the bundled keymap is REGISTERED: `default_keymap()` compiles
    /// the full bundled set with no command silently skipped. The bundled TOML has 47
    /// bindings; if any id were missing from the registration table the produced count
    /// would fall short — this guards the registration table's coverage directly.
    #[test]
    fn every_bundled_binding_is_registered() {
        let (keymap, errors) = Keymap::parse_layered(&keymap_layers(None));
        assert!(
            errors.is_empty(),
            "bundled keymap must parse cleanly: {errors:?}"
        );
        let bundled_count = keymap.bindings().count();
        let compiled = default_keymap();
        assert_eq!(
            compiled.len(),
            bundled_count,
            "every bundled binding must map to a registered action + a mappable context \
             (compiled {} of {bundled_count})",
            compiled.len()
        );
    }

    /// The two new overlay bindings resolve to their concrete actions in the live keymap.
    /// They are GLOBAL (empty key-context), matching the bundled TOML which gives them no `when`.
    #[test]
    fn new_overlay_bindings_present() {
        let set = binding_set(&default_keymap());
        assert!(
            set.contains(&(
                "cmd-k".to_string(),
                String::new(),
                "workbench::ToggleCommandPalette"
            )),
            "cmd-k → ToggleCommandPalette must be present (global)"
        );
        assert!(
            set.contains(&(
                "cmd-shift-f".to_string(),
                String::new(),
                "workbench::FocusSearch"
            )),
            "cmd-shift-f → FocusSearch must be present (global)"
        );
    }

    /// `when_to_context` maps each surface focus key to its gpui key-context, and the
    /// global guard to `None`.
    #[test]
    fn when_to_context_maps_each_surface() {
        assert_eq!(when_to_context(&WhenClause::True), Ok(None));
        assert_eq!(
            when_to_context(&WhenClause::Key("editorFocused".into())),
            Ok(Some("Editor"))
        );
        assert_eq!(
            when_to_context(&WhenClause::Key("explorerFocused".into())),
            Ok(Some("Explorer"))
        );
        assert_eq!(
            when_to_context(&WhenClause::Key("paneFocused".into())),
            Ok(Some("Pane"))
        );
        assert_eq!(
            when_to_context(&WhenClause::Key("splitsFocused".into())),
            Ok(Some("Splits"))
        );
        // An unknown key or compound shape is rejected (skip + log).
        assert_eq!(when_to_context(&WhenClause::Key("nope".into())), Err(()));
        assert_eq!(
            when_to_context(&WhenClause::Not(Box::new(WhenClause::True))),
            Err(())
        );
    }

    // ── default_keymap_with_user ────────────────────────────────────────────────

    /// `default_keymap_with_user(None)` must produce the same set as `default_keymap()`.
    #[test]
    fn default_keymap_with_user_none_equals_default_keymap() {
        let baseline = binding_set(&default_keymap());
        let with_user = binding_set(&default_keymap_with_user(None));
        assert_eq!(
            baseline, with_user,
            "default_keymap_with_user(None) must equal default_keymap()"
        );
    }

    /// A user layer that rebinds an existing key to a DIFFERENT command overrides it
    /// (last-layer-wins at gpui dispatch time), while all other bundled bindings survive.
    ///
    /// We rebind `cmd-s` (currently `workbench.saveFile`) to `workbench.toggleSidebar`.
    /// After layering, the user binding for `cmd-s` appears LAST in the compiled
    /// `Vec<KeyBinding>`.  gpui dispatches the last matching binding for a keystroke, so
    /// the user command wins at dispatch time.  The bundled `cmd-s → SaveFile` entry
    /// remains in the vector (it is not removed) but is shadowed by the later user entry.
    ///
    /// The test verifies:
    /// 1. The user's `cmd-s → ToggleSidebar` entry is present in the compiled set.
    /// 2. The user binding is the LAST `cmd-s` entry (the one gpui dispatches).
    /// 3. All bundled bindings for keys OTHER than `cmd-s` survive unchanged.
    #[test]
    fn user_layer_rebind_overrides_bundled_binding() {
        // Rebind cmd-s from saveFile → toggleSidebar at the global (no `when`) scope.
        let user_toml = r#"
[[binding]]
key = "cmd-s"
command = "workbench.toggleSidebar"
"#;
        let with_user = default_keymap_with_user(Some(user_toml));
        let with_user_set = binding_set(&with_user);

        // The user's cmd-s → ToggleSidebar entry must be present.
        assert!(
            with_user_set.contains(&(
                "cmd-s".to_string(),
                String::new(),
                "workbench::ToggleSidebar"
            )),
            "cmd-s → ToggleSidebar (user override) must appear in the compiled keymap"
        );

        // The LAST cmd-s binding (the one gpui dispatches) must be ToggleSidebar.
        // gpui dispatches the last binding that matches a keystroke; our compile loop
        // appends the bundled layer first, the user layer second — so the user binding
        // is last and wins.
        let last_cmd_s = with_user.iter().rfind(|kb| {
            let (ks, ctx, _action) = binding_key(kb);
            ks == "cmd-s" && ctx.is_empty()
        });
        assert!(
            last_cmd_s.is_some(),
            "at least one cmd-s (global) binding must exist after user rebind"
        );
        let (_, _, last_action) = binding_key(last_cmd_s.unwrap());
        assert_eq!(
            last_action, "workbench::ToggleSidebar",
            "the LAST cmd-s binding (the one gpui dispatches) must be ToggleSidebar"
        );

        // All bundled bindings for keys OTHER than the overridden (cmd-s, global) pair survive.
        let baseline = default_keymap();
        for kb in &baseline {
            let (ks, ctx, action) = binding_key(kb);
            if ks == "cmd-s" && ctx.is_empty() {
                // The overridden key — both the old and new entry coexist; skip the strict check.
                continue;
            }
            assert!(
                with_user_set.contains(&(ks.clone(), ctx.clone(), action)),
                "bundled binding ({ks:?}, {ctx:?}, {action:?}) must survive the user rebind"
            );
        }
    }

    /// A user layer that adds a NEW (key, when) pair not in the bundled keymap appends it.
    #[test]
    fn user_layer_adds_new_binding() {
        // cmd-shift-z is not bound in the bundled keymap.
        let user_toml = r#"
[[binding]]
key = "cmd-shift-z"
command = "workbench.saveFile"
"#;
        let with_user = default_keymap_with_user(Some(user_toml));
        let with_user_set = binding_set(&with_user);

        assert!(
            with_user_set.contains(&(
                "cmd-shift-z".to_string(),
                String::new(),
                "workbench::SaveFile"
            )),
            "new user binding cmd-shift-z → SaveFile must appear in the compiled keymap"
        );

        // All bundled bindings still present.
        let baseline_set = binding_set(&default_keymap());
        for entry in &baseline_set {
            assert!(
                with_user_set.contains(entry),
                "bundled binding {entry:?} must survive a user add"
            );
        }
    }
}

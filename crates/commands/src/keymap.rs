//! [`Keymap`] — a data-driven, layered TOML keymap with a total, `when`-filtered resolver (D5/D6).
//!
//! ## Layering & override semantics
//!
//! [`Keymap::parse_layered`] takes an ordered slice of TOML layer strings (`layers[0]` = bundled
//! default, later entries = user/workspace overrides) and merges them into one keymap. Each layer is
//! a TOML document with zero or more `[[binding]]` tables:
//!
//! ```toml
//! [[binding]]
//! key = "cmd-s"
//! command = "workbench.saveFile"
//! when = "editorFocused"   # optional; absent ⇒ always applicable
//! ```
//!
//! Bindings are appended in layer order, so for a resolution conflict the **last** matching binding
//! wins ([`Keymap::resolve`] scans back-to-front). Two bindings on the SAME `(key, when)` from
//! different layers thus collapse to the later one; bindings with the SAME key but DISTINCT `when`
//! coexist and each resolves under its own context.
//!
//! ## Friendly, non-fatal parsing
//!
//! Mirroring `lini-config`'s degrading loader: a malformed layer (bad TOML), a malformed
//! `[[binding]]` (bad `key`, bad `when`, missing field) is **skipped** and recorded as a
//! [`KeymapError`] in the returned `Vec`; it NEVER aborts the whole keymap. The result is always a
//! usable [`Keymap`].

use serde::Deserialize;

pub use crate::binding::KeymapError;
use crate::{Binding, CommandId, ContextKeys, Keystroke, WhenClause};

/// The bundled default keymap (build-time-valid). Enumerates every binding migrated from the
/// hardcoded Phase-4 keymaps plus the new Phase-5 overlay bindings. Task 17 loads this as the first
/// (lowest-priority) layer; user/workspace TOML layers override it.
pub const DEFAULT_KEYMAP_TOML: &str = include_str!("../keymaps/default.toml");

/// A serde view of a single `[[binding]]` TOML table. All fields optional so a missing `key` or
/// `command` degrades to a recorded [`KeymapError::MissingField`] rather than a hard deserialize
/// failure of the whole layer.
#[derive(Debug, Default, Deserialize)]
struct RawBinding {
    /// The gpui-style keystroke string.
    key: Option<String>,
    /// The dot-scoped command id.
    command: Option<String>,
    /// The optional `when`-clause expression (absent ⇒ always applicable).
    when: Option<String>,
}

/// A serde view of a whole keymap layer: a TOML document with a `binding` array-of-tables.
#[derive(Debug, Default, Deserialize)]
struct RawLayer {
    /// The `[[binding]]` entries, in declaration order.
    #[serde(default)]
    binding: Vec<RawBinding>,
}

/// A parsed, layered keymap: an ordered list of [`Binding`]s.
///
/// Bindings are stored in **layer-then-declaration** order. [`Keymap::resolve`] scans them
/// **back-to-front** so the last matching binding (the most-specific override layer) wins (D6).
#[derive(Debug, Default, Clone)]
pub struct Keymap {
    /// All bindings across all layers, in append order (earlier layers first).
    bindings: Vec<Binding>,
}

impl Keymap {
    /// Parse and merge an ordered slice of TOML keymap layers.
    ///
    /// `layers[0]` is the lowest-priority (bundled default) layer; later entries override it. Returns
    /// the merged [`Keymap`] **and** the list of non-fatal [`KeymapError`]s encountered (a malformed
    /// layer or binding is skipped and recorded, never fatal). The keymap is always usable.
    pub fn parse_layered(layers: &[&str]) -> (Self, Vec<KeymapError>) {
        let mut bindings = Vec::new();
        let mut errors = Vec::new();

        for (layer_idx, src) in layers.iter().enumerate() {
            let raw: RawLayer = match toml::from_str(src) {
                Ok(layer) => layer,
                Err(e) => {
                    // Malformed layer: skip it entirely, keep the lower layers, record the error.
                    errors.push(KeymapError::LayerParse {
                        layer: layer_idx,
                        message: e.message().to_string(),
                    });
                    continue;
                }
            };

            for (binding_idx, raw_binding) in raw.binding.into_iter().enumerate() {
                match Self::build_binding(layer_idx, binding_idx, raw_binding) {
                    Ok(binding) => bindings.push(binding),
                    Err(e) => errors.push(e),
                }
            }
        }

        (Self { bindings }, errors)
    }

    /// Build one [`Binding`] from a [`RawBinding`], validating its fields. Returns a
    /// [`KeymapError`] (to be recorded and skipped) on any malformed field.
    fn build_binding(layer: usize, index: usize, raw: RawBinding) -> Result<Binding, KeymapError> {
        let key_str = raw.key.ok_or(KeymapError::MissingField {
            layer,
            index,
            field: "key",
        })?;
        let command_str = raw.command.ok_or(KeymapError::MissingField {
            layer,
            index,
            field: "command",
        })?;

        let key = Keystroke::parse(&key_str)?;
        let command = CommandId::from(command_str);
        let when = match raw.when {
            None => WhenClause::True,
            Some(expr) => WhenClause::parse(&expr)
                .map_err(|source| KeymapError::InvalidWhen { expr, source })?,
        };

        Ok(Binding { key, command, when })
    }

    /// Resolve a keystroke + context to the winning [`CommandId`], or `None` when nothing matches.
    ///
    /// Among all bindings whose `key` equals `keystroke` AND whose `when` holds under `ctx`, the
    /// **last-declared** one wins (later layers override earlier — D6, last-layer-wins). This method
    /// is **total**: it never panics and returns `None` when no binding matches or no guard holds.
    pub fn resolve(&self, keystroke: &Keystroke, ctx: &ContextKeys) -> Option<CommandId> {
        self.bindings
            .iter()
            .rev()
            .find(|b| &b.key == keystroke && b.when.eval(ctx))
            .map(|b| b.command.clone())
    }

    /// The number of bindings in this keymap (across all layers).
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// `true` when this keymap has no bindings.
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    /// Iterate over all bindings in append (layer-then-declaration) order.
    ///
    /// Exposed so callers (and the migration snapshot test in Task 17) can enumerate the merged
    /// binding set.
    pub fn bindings(&self) -> impl Iterator<Item = &Binding> {
        self.bindings.iter()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;

    use super::*;
    use crate::{context::keys, WhenParseError};

    // ── Helpers ───────────────────────────────────────────────────────────────

    fn ks(s: &str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    fn editor_ctx() -> ContextKeys {
        let mut ctx = ContextKeys::new();
        ctx.set(keys::EDITOR_FOCUSED, true);
        ctx
    }

    fn explorer_ctx() -> ContextKeys {
        let mut ctx = ContextKeys::new();
        ctx.set(keys::EXPLORER_FOCUSED, true);
        ctx
    }

    // ── Unit: basic parse + resolve ───────────────────────────────────────────

    #[test]
    fn parses_single_layer_no_errors() {
        let layer = r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert!(errors.is_empty(), "no errors expected: {errors:?}");
        assert_eq!(keymap.len(), 1);
        let cmd = keymap.resolve(&ks("cmd-s"), &ContextKeys::new());
        assert_eq!(cmd.as_ref().map(|c| c.as_str()), Some("workbench.saveFile"));
    }

    #[test]
    fn resolve_returns_none_when_no_key_matches() {
        let layer = r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"
        "#;
        let (keymap, _) = Keymap::parse_layered(&[layer]);
        assert!(keymap.resolve(&ks("cmd-x"), &ContextKeys::new()).is_none());
    }

    #[test]
    fn resolve_respects_when_guard() {
        let layer = r#"
            [[binding]]
            key = "up"
            command = "editor.moveUp"
            when = "editorFocused"
        "#;
        let (keymap, _) = Keymap::parse_layered(&[layer]);
        // Guard holds.
        assert_eq!(
            keymap
                .resolve(&ks("up"), &editor_ctx())
                .map(|c| c.as_str().to_string()),
            Some("editor.moveUp".to_string())
        );
        // Guard does not hold → no match.
        assert!(keymap.resolve(&ks("up"), &ContextKeys::new()).is_none());
    }

    #[test]
    fn empty_when_is_always_applicable() {
        // An explicit empty `when` parses to WhenClause::True.
        let layer = r#"
            [[binding]]
            key = "cmd-k"
            command = "workbench.commandPalette"
            when = ""
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert!(errors.is_empty());
        assert_eq!(
            keymap
                .resolve(&ks("cmd-k"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.commandPalette".to_string())
        );
    }

    // ── Unit: layering / override semantics ───────────────────────────────────

    #[test]
    fn user_layer_overrides_default_on_same_key_and_when() {
        let default = r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"
        "#;
        let user = r#"
            [[binding]]
            key = "cmd-s"
            command = "user.customSave"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[default, user]);
        assert!(errors.is_empty());
        // Last layer wins.
        assert_eq!(
            keymap
                .resolve(&ks("cmd-s"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("user.customSave".to_string())
        );
    }

    #[test]
    fn distinct_when_on_same_key_coexist() {
        // Same key "enter" with two different `when` guards from one layer — both resolvable.
        let layer = r#"
            [[binding]]
            key = "enter"
            command = "editor.insertNewline"
            when = "editorFocused"

            [[binding]]
            key = "enter"
            command = "explorer.openSelected"
            when = "explorerFocused"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert!(errors.is_empty());

        assert_eq!(
            keymap
                .resolve(&ks("enter"), &editor_ctx())
                .map(|c| c.as_str().to_string()),
            Some("editor.insertNewline".to_string())
        );
        assert_eq!(
            keymap
                .resolve(&ks("enter"), &explorer_ctx())
                .map(|c| c.as_str().to_string()),
            Some("explorer.openSelected".to_string())
        );
    }

    #[test]
    fn override_only_affects_matching_when() {
        // Default has two distinct-when bindings on "enter"; user overrides only the editor one.
        let default = r#"
            [[binding]]
            key = "enter"
            command = "editor.insertNewline"
            when = "editorFocused"

            [[binding]]
            key = "enter"
            command = "explorer.openSelected"
            when = "explorerFocused"
        "#;
        let user = r#"
            [[binding]]
            key = "enter"
            command = "user.editorEnter"
            when = "editorFocused"
        "#;
        let (keymap, _) = Keymap::parse_layered(&[default, user]);
        // Editor enter overridden.
        assert_eq!(
            keymap
                .resolve(&ks("enter"), &editor_ctx())
                .map(|c| c.as_str().to_string()),
            Some("user.editorEnter".to_string())
        );
        // Explorer enter untouched.
        assert_eq!(
            keymap
                .resolve(&ks("enter"), &explorer_ctx())
                .map(|c| c.as_str().to_string()),
            Some("explorer.openSelected".to_string())
        );
    }

    #[test]
    fn modifier_order_insensitive_resolution() {
        let layer = r#"
            [[binding]]
            key = "cmd-shift-p"
            command = "workbench.quickOpen"
        "#;
        let (keymap, _) = Keymap::parse_layered(&[layer]);
        // The user presses the same chord written in a different modifier order.
        assert_eq!(
            keymap
                .resolve(&ks("shift-cmd-p"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.quickOpen".to_string())
        );
    }

    // ── Unit: friendly degradation ────────────────────────────────────────────

    #[test]
    fn malformed_layer_is_skipped_and_recorded() {
        let good = r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"
        "#;
        let bad = "this is not valid toml ===";
        let (keymap, errors) = Keymap::parse_layered(&[good, bad]);
        // The good layer still parsed.
        assert_eq!(keymap.len(), 1);
        assert!(keymap.resolve(&ks("cmd-s"), &ContextKeys::new()).is_some());
        // Exactly one LayerParse error for layer index 1.
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            &errors[0],
            KeymapError::LayerParse { layer, .. } if *layer == 1
        ));
    }

    #[test]
    fn malformed_binding_is_skipped_rest_still_parse() {
        // A bad key string in the middle: it is skipped, the others parse.
        let layer = r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"

            [[binding]]
            key = "hyper-x"
            command = "bogus.command"

            [[binding]]
            key = "cmd-b"
            command = "workbench.toggleSidebar"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert_eq!(keymap.len(), 2, "two good bindings survive");
        assert!(keymap.resolve(&ks("cmd-s"), &ContextKeys::new()).is_some());
        assert!(keymap.resolve(&ks("cmd-b"), &ContextKeys::new()).is_some());
        assert_eq!(errors.len(), 1);
        assert!(matches!(&errors[0], KeymapError::InvalidKeystroke { .. }));
    }

    #[test]
    fn missing_key_field_is_recorded() {
        let layer = r#"
            [[binding]]
            command = "workbench.saveFile"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert_eq!(keymap.len(), 0);
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            &errors[0],
            KeymapError::MissingField { field, .. } if *field == "key"
        ));
    }

    #[test]
    fn missing_command_field_is_recorded() {
        let layer = r#"
            [[binding]]
            key = "cmd-s"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert_eq!(keymap.len(), 0);
        assert_eq!(errors.len(), 1);
        assert!(matches!(
            &errors[0],
            KeymapError::MissingField { field, .. } if *field == "command"
        ));
    }

    #[test]
    fn malformed_when_is_recorded() {
        let layer = r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"
            when = "a &&"
        "#;
        let (keymap, errors) = Keymap::parse_layered(&[layer]);
        assert_eq!(keymap.len(), 0);
        assert_eq!(errors.len(), 1);
        assert!(matches!(&errors[0], KeymapError::InvalidWhen { .. }));
    }

    #[test]
    fn too_deep_when_degrades_not_crashes() {
        // A hostile workspace `.lini/` keymap whose `when` nests past the parser's
        // bound must DEGRADE (binding recorded-and-skipped) — never overflow the
        // stack. The too-deep `when` flows through the same InvalidWhen path as any
        // other malformed guard, and the rest of the keymap stays usable.
        let bomb = "!".repeat(100_000);
        let layer = format!(
            r#"
            [[binding]]
            key = "cmd-s"
            command = "workbench.saveFile"

            [[binding]]
            key = "cmd-k"
            command = "workbench.bomb"
            when = "{bomb}"
        "#
        );
        let (keymap, errors) = Keymap::parse_layered(&[&layer]);

        // The bad binding is skipped; the good one survives.
        assert_eq!(keymap.len(), 1);
        assert_eq!(errors.len(), 1);
        assert!(
            matches!(
                &errors[0],
                KeymapError::InvalidWhen {
                    source: WhenParseError::TooDeep { .. },
                    ..
                }
            ),
            "expected InvalidWhen(TooDeep), got {:?}",
            errors[0]
        );

        // Resolve still works for the surviving binding.
        assert_eq!(
            keymap
                .resolve(&ks("cmd-s"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.saveFile".to_string())
        );
        // The skipped binding never resolves.
        assert!(keymap.resolve(&ks("cmd-k"), &ContextKeys::new()).is_none());
    }

    #[test]
    fn empty_layers_produce_empty_keymap() {
        let (keymap, errors) = Keymap::parse_layered(&[]);
        assert!(keymap.is_empty());
        assert!(errors.is_empty());
        assert!(keymap.resolve(&ks("cmd-s"), &ContextKeys::new()).is_none());
    }

    #[test]
    fn empty_toml_layer_is_valid_and_empty() {
        let (keymap, errors) = Keymap::parse_layered(&[""]);
        assert!(keymap.is_empty());
        assert!(errors.is_empty());
    }

    // ── Golden: the bundled default.toml parses with ZERO errors ──────────────

    #[test]
    fn bundled_default_keymap_parses_with_zero_errors() {
        let (keymap, errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);
        assert!(
            errors.is_empty(),
            "bundled default keymap must parse with zero errors, got: {errors:?}"
        );
        assert!(
            !keymap.is_empty(),
            "bundled default keymap must contain bindings"
        );
    }

    #[test]
    fn default_keymap_binds_cmd_f_to_open_find() {
        let (keymap, errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);
        assert!(
            errors.is_empty(),
            "bundled keymap parses cleanly: {errors:?}"
        );
        let mut ctx = ContextKeys::new();
        ctx.set(keys::EDITOR_FOCUSED, true);
        let cmd_f = Keystroke::parse("cmd-f").expect("cmd-f parses");
        assert_eq!(
            keymap.resolve(&cmd_f, &ctx).as_ref().map(|c| c.as_str()),
            Some("pane.openFind"),
            "cmd-f must resolve to pane.openFind when an editor is focused"
        );
    }

    #[test]
    fn bundled_default_keymap_resolves_known_bindings() {
        let (keymap, _) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);

        // A workbench binding (no when).
        assert_eq!(
            keymap
                .resolve(&ks("cmd-s"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.saveFile".to_string())
        );
        // The new Phase-5 bindings.
        assert_eq!(
            keymap
                .resolve(&ks("cmd-p"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.quickOpen".to_string())
        );
        assert_eq!(
            keymap
                .resolve(&ks("cmd-k"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.commandPalette".to_string())
        );
        assert_eq!(
            keymap
                .resolve(&ks("cmd-shift-f"), &ContextKeys::new())
                .map(|c| c.as_str().to_string()),
            Some("workbench.focusSearch".to_string())
        );

        // An editor binding only resolves under editorFocused.
        assert_eq!(
            keymap
                .resolve(&ks("left"), &editor_ctx())
                .map(|c| c.as_str().to_string()),
            Some("editor.moveLeft".to_string())
        );
        // The same key under the explorer context resolves to the explorer command.
        assert_eq!(
            keymap
                .resolve(&ks("left"), &explorer_ctx())
                .map(|c| c.as_str().to_string()),
            Some("explorer.collapseRow".to_string())
        );
    }

    #[test]
    fn bundled_default_every_binding_has_parseable_key_and_when() {
        // The golden test: parse_layered already validates each binding; assert there were no
        // recorded errors AND re-validate each surviving binding's key + when round-trips.
        let (keymap, errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);
        assert!(errors.is_empty(), "errors: {errors:?}");
        for binding in keymap.bindings() {
            // The key re-renders and re-parses to itself.
            let reparsed = Keystroke::parse(&binding.key.to_string()).unwrap();
            assert_eq!(binding.key, reparsed);
            // The when clause evaluates totally (no panic) under an empty context.
            let _ = binding.when.eval(&ContextKeys::new());
        }
    }

    // ── Proptest: resolve is total + last-layer-wins ──────────────────────────

    proptest! {
        /// `resolve` never panics for arbitrary keystroke strings and context bits.
        #[test]
        fn resolve_is_total(
            key in r"(cmd-|ctrl-|alt-|shift-|)[a-z0-9]{1,3}",
            editor in any::<bool>(),
            explorer in any::<bool>(),
        ) {
            let (keymap, _) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML]);
            let mut ctx = ContextKeys::new();
            ctx.set(keys::EDITOR_FOCUSED, editor);
            ctx.set(keys::EXPLORER_FOCUSED, explorer);
            if let Ok(stroke) = Keystroke::parse(&key) {
                // Just call resolve — a panic fails the test.
                let _ = keymap.resolve(&stroke, &ctx);
            }
        }

        /// For a same-(key, no-when) binding in two layers, the LAST layer's command always wins.
        #[test]
        fn last_layer_always_wins(
            first in "[a-z]{3,8}",
            second in "[a-z]{3,8}",
        ) {
            prop_assume!(first != second);
            let layer0 = format!(
                "[[binding]]\nkey = \"cmd-s\"\ncommand = \"{first}\"\n"
            );
            let layer1 = format!(
                "[[binding]]\nkey = \"cmd-s\"\ncommand = \"{second}\"\n"
            );
            let (keymap, errors) = Keymap::parse_layered(&[&layer0, &layer1]);
            prop_assert!(errors.is_empty());
            let resolved = keymap
                .resolve(&ks("cmd-s"), &ContextKeys::new())
                .map(|c| c.as_str().to_string());
            prop_assert_eq!(resolved, Some(second));
        }

        /// With a `when`-guarded binding in the LAST layer, the last layer wins ONLY when
        /// its `when` is satisfied; otherwise an earlier unconditional binding wins.
        #[test]
        fn when_filtered_last_layer_wins(
            base in "[a-z]{3,8}",
            guarded in "[a-z]{3,8}",
        ) {
            prop_assume!(base != guarded);
            let layer0 = format!("[[binding]]\nkey = \"cmd-s\"\ncommand = \"{base}\"\n");
            let layer1 = format!(
                "[[binding]]\nkey = \"cmd-s\"\ncommand = \"{guarded}\"\nwhen = \"editorFocused\"\n"
            );
            let (keymap, errors) = Keymap::parse_layered(&[&layer0, &layer1]);
            prop_assert!(errors.is_empty());

            // when satisfied → last (guarded) layer wins.
            let mut on = ContextKeys::new();
            on.set(keys::EDITOR_FOCUSED, true);
            prop_assert_eq!(
                keymap.resolve(&ks("cmd-s"), &on).map(|c| c.as_str().to_string()),
                Some(guarded.clone())
            );
            // when NOT satisfied → falls back to the unconditional base layer.
            prop_assert_eq!(
                keymap.resolve(&ks("cmd-s"), &ContextKeys::new()).map(|c| c.as_str().to_string()),
                Some(base)
            );
        }

        /// A malformed binding is always skipped without dropping the good ones around it.
        #[test]
        fn malformed_binding_never_drops_good_ones(
            n_good in 1usize..=5,
        ) {
            let mut toml = String::new();
            for i in 0..n_good {
                toml.push_str(&format!(
                    "[[binding]]\nkey = \"cmd-{i}\"\ncommand = \"cmd.good{i}\"\n\n"
                ));
            }
            // Inject one malformed binding (unknown modifier).
            toml.push_str("[[binding]]\nkey = \"hyper-q\"\ncommand = \"cmd.bad\"\n");

            let (keymap, errors) = Keymap::parse_layered(&[&toml]);
            prop_assert_eq!(keymap.len(), n_good);
            prop_assert_eq!(errors.len(), 1);
        }
    }
}

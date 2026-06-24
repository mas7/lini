//! The `manifest.json` schema (serde) with friendly, non-fatal validation.
//!
//! Parsing degrades per-field (mirroring [`lini_config::Config`]): a malformed entry is dropped and
//! a [`crate::ManifestWarning`] is emitted; the rest of the manifest still parses. Only JSON that is
//! not parseable at all is a fatal [`crate::ManifestError`].
//!
//! The manifest is **attacker-controllable** (a third-party `manifest.json`): [`Manifest::parse`]
//! never panics and never `unwrap`s — malformed input degrades to defaults plus a warning.
//!
//! ## Capability decoupling
//!
//! The `capabilities` field is recorded **raw** (a `Vec<String>` of requested capability strings).
//! The manifest only records *what* the extension *requests*; the typed `Capability` enum + grant
//! check live in [`crate::capability`] (a later workstream task) and interpret these strings.
//! Likewise `activationEvents` is recorded raw; [`crate::activation`] gives them meaning.

use serde::Deserialize;

use crate::activation::ActivationEvent;
use crate::capability::{Capability, GrantSet};
use crate::error::{ManifestError, ManifestWarning};

/// A parsed, validated extension manifest.
///
/// Produced by [`Manifest::parse`]. Field-level problems never fail the parse: a wrong-typed or
/// unrecognised field degrades to its default and pushes a [`ManifestWarning`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    /// The extension id (directory-stable, e.g. `"word-count"`). Empty if missing/mistyped.
    pub id: String,
    /// The semver version string (validated lexically, not parsed into a semver type in v1).
    pub version: String,
    /// The activation events that lazily instantiate this extension's code, recorded **raw**
    /// (e.g. `"onLanguage:markdown"`); [`crate::activation`] interprets them in a later task.
    pub activation_events: Vec<String>,
    /// The capability strings the extension **requests**, recorded **raw** (e.g. `"editor:read"`).
    /// [`crate::capability`] turns these into a typed grant set in a later task (default-deny).
    pub capabilities: Vec<String>,
    /// What the extension contributes to the registry.
    pub contributes: Contributions,
}

/// The typed `contributes` block. Every list defaults to empty; a manifest may contribute nothing.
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

/// A contributed scope's resolved style: its `#rrggbb` foreground plus font modifiers. Mirrors the
/// `{ fg, bold, italic, underline }` table form `lini_config`'s theme parser round-trips, so a
/// theme rebuilt from these contributions equals the bundled one byte-for-byte.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThemeScopeStyle {
    /// Foreground color as `#rrggbb`.
    pub color: String,
    /// Bold weight.
    #[serde(default)]
    pub bold: bool,
    /// Italic slant.
    #[serde(default)]
    pub italic: bool,
    /// Underline decoration.
    #[serde(default)]
    pub underline: bool,
}

/// A contributed theme (loaded as data; no code).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ThemeContribution {
    /// The theme name (registry key).
    pub name: String,
    /// The theme file path, relative to the extension root (external file-based extensions; empty
    /// for built-ins, which carry their style data inline in [`scopes`](Self::scopes) instead).
    #[serde(default)]
    pub path: String,
    /// The resolved scope → style map. Built-ins fill this directly (from
    /// `lini_config::Theme::scope_styles`); external file-based themes leave it empty until the
    /// referenced [`path`](Self::path) is loaded (deferred — v1 wires only the built-in themes).
    /// Each entry carries the full style (color + bold/italic/underline) so a theme rebuilt from
    /// these contributions equals the bundled one byte-for-byte.
    #[serde(default)]
    pub scopes: std::collections::BTreeMap<String, ThemeScopeStyle>,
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

/// The recognized top-level manifest keys; anything else warns ([`ManifestWarning::UnknownKey`])
/// and is ignored.
const KNOWN_TOP_KEYS: &[&str] = &[
    "id",
    "version",
    "activationEvents",
    "capabilities",
    "contributes",
];

/// The recognized `contributes.*` keys.
const KNOWN_CONTRIB_KEYS: &[&str] = &[
    "commands",
    "keybindings",
    "themes",
    "languages",
    "settings",
    "statusBarItems",
];

impl Manifest {
    /// Parse + validate a `manifest.json`, returning the manifest plus any non-fatal warnings.
    ///
    /// Only JSON that does not parse at all (or is not a top-level object) is a fatal
    /// [`ManifestError::Json`]. Every field-level problem — an unknown key, a wrong-typed value, a
    /// missing required field, a malformed contribution entry — degrades to a default and pushes a
    /// [`ManifestWarning`] (mirroring `lini_config`'s `Config::from_merged`). Never panics.
    pub fn parse(src: &str) -> Result<(Manifest, Vec<ManifestWarning>), ManifestError> {
        let root: serde_json::Value =
            serde_json::from_str(src).map_err(|e| ManifestError::Json {
                message: e.to_string(),
            })?;
        let obj = root.as_object().ok_or_else(|| ManifestError::Json {
            message: "top-level manifest value is not an object".to_string(),
        })?;

        let mut warns = Vec::new();
        for key in obj.keys() {
            if !KNOWN_TOP_KEYS.contains(&key.as_str()) {
                warns.push(ManifestWarning::UnknownKey { key: key.clone() });
            }
        }

        let id = required_string(obj, "id", &mut warns);
        let version = required_string(obj, "version", &mut warns);
        let activation_events = string_array(obj, "activationEvents", &mut warns);
        let capabilities = string_array(obj, "capabilities", &mut warns);
        let contributes = parse_contributes(obj, &mut warns);

        Ok((
            Manifest {
                id,
                version,
                activation_events,
                capabilities,
                contributes,
            },
            warns,
        ))
    }

    /// The default-deny [`GrantSet`] derived from this manifest's requested capabilities.
    ///
    /// The raw `capabilities` strings are parsed via [`Capability::parse_all`] (junk degraded away),
    /// then handed to [`GrantSet::from_manifest`] keyed on this manifest's [`id`](Self::id).
    pub fn grant_set(&self) -> GrantSet {
        GrantSet::from_manifest(&self.id, &Capability::parse_all(&self.capabilities))
    }

    /// Whether this manifest declares an `onLanguage:<lang>` activation event for `lang`.
    ///
    /// The raw `activation_events` are parsed via [`ActivationEvent::parse_all`] (junk degraded
    /// away); true iff any parsed event is [`ActivationEvent::OnLanguage`] for exactly `lang`.
    pub fn activates_on_language(&self, lang: &str) -> bool {
        ActivationEvent::parse_all(&self.activation_events)
            .iter()
            .any(|e| matches!(e, ActivationEvent::OnLanguage(l) if l == lang))
    }
}

/// Read a required string field, degrading to `""` with a [`ManifestWarning`] when it is missing
/// ([`MissingField`](ManifestWarning::MissingField)) or the wrong type
/// ([`TypeMismatch`](ManifestWarning::TypeMismatch)).
fn required_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    warns: &mut Vec<ManifestWarning>,
) -> String {
    match obj.get(key) {
        None => {
            warns.push(ManifestWarning::MissingField {
                key: key.to_string(),
            });
            String::new()
        }
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(_) => {
            warns.push(ManifestWarning::TypeMismatch {
                key: key.to_string(),
                expected: "string".to_string(),
            });
            String::new()
        }
    }
}

/// Read an optional array-of-strings field, degrading to `[]` and warning per the failure shape:
/// a non-array value is a [`TypeMismatch`](ManifestWarning::TypeMismatch); an absent field is
/// simply empty (these lists are optional, so no `MissingField`); a non-string element is dropped
/// with a per-element [`TypeMismatch`](ManifestWarning::TypeMismatch).
fn string_array(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    warns: &mut Vec<ManifestWarning>,
) -> Vec<String> {
    match obj.get(key) {
        None => Vec::new(),
        Some(serde_json::Value::Array(arr)) => {
            let mut out = Vec::new();
            for (i, v) in arr.iter().enumerate() {
                match v.as_str() {
                    Some(s) => out.push(s.to_string()),
                    None => warns.push(ManifestWarning::TypeMismatch {
                        key: format!("{key}[{i}]"),
                        expected: "string".to_string(),
                    }),
                }
            }
            out
        }
        Some(_) => {
            warns.push(ManifestWarning::TypeMismatch {
                key: key.to_string(),
                expected: "array of strings".to_string(),
            });
            Vec::new()
        }
    }
}

/// Parse the `contributes` block, warning on unknown sub-keys and degrading each malformed entry.
fn parse_contributes(
    obj: &serde_json::Map<String, serde_json::Value>,
    warns: &mut Vec<ManifestWarning>,
) -> Contributions {
    let c = match obj.get("contributes") {
        None => return Contributions::default(),
        Some(serde_json::Value::Object(c)) => c,
        Some(_) => {
            warns.push(ManifestWarning::TypeMismatch {
                key: "contributes".to_string(),
                expected: "object".to_string(),
            });
            return Contributions::default();
        }
    };
    for key in c.keys() {
        if !KNOWN_CONTRIB_KEYS.contains(&key.as_str()) {
            warns.push(ManifestWarning::UnknownKey {
                key: format!("contributes.{key}"),
            });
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
/// itself (per-field degrade, like `Config::from_merged`). A non-array value, or an entry that
/// fails to deserialize, is dropped with a [`TypeMismatch`](ManifestWarning::TypeMismatch).
fn parse_list<T: for<'de> Deserialize<'de>>(
    c: &serde_json::Map<String, serde_json::Value>,
    kind: &str,
    warns: &mut Vec<ManifestWarning>,
) -> Vec<T> {
    let arr = match c.get(kind) {
        None => return Vec::new(),
        Some(serde_json::Value::Array(arr)) => arr,
        Some(_) => {
            warns.push(ManifestWarning::TypeMismatch {
                key: format!("contributes.{kind}"),
                expected: "array".to_string(),
            });
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for (i, entry) in arr.iter().enumerate() {
        match serde_json::from_value::<T>(entry.clone()) {
            Ok(v) => out.push(v),
            Err(_) => warns.push(ManifestWarning::TypeMismatch {
                key: format!("contributes.{kind}[{i}]"),
                expected: kind.to_string(),
            }),
        }
    }
    out
}

/// Proptest harness: `Manifest::parse` must never panic on attacker-controlled input.
///
/// Two coverage axes:
/// 1. Arbitrary UTF-8 strings — exercises the JSON parse boundary; most return `ManifestError::Json`,
///    but none may abort.
/// 2. Structured arbitrary `serde_json::Value` — objects with random keys/values, deliberately
///    including known manifest fields with wrong types — exercises all three degrade paths
///    (`UnknownKey`, `TypeMismatch`, `MissingField`) under fuzzing.
#[cfg(test)]
mod prop {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use proptest::prelude::*;

    /// Known manifest top-level field names, included at wrong types to drive `TypeMismatch` paths.
    const KNOWN_TOP: &[&str] = &[
        "id",
        "version",
        "activationEvents",
        "capabilities",
        "contributes",
    ];
    /// Known `contributes.*` field names used to drive the contribution-list degrade paths.
    const KNOWN_CONTRIB: &[&str] = &[
        "commands",
        "keybindings",
        "themes",
        "languages",
        "settings",
        "statusBarItems",
    ];

    /// Leaf `serde_json::Value` strategy (scalars + empty collections).
    fn arb_leaf() -> impl Strategy<Value = serde_json::Value> {
        prop_oneof![
            Just(serde_json::Value::Null),
            any::<bool>().prop_map(serde_json::Value::Bool),
            (i64::MIN..=i64::MAX).prop_map(|n| serde_json::json!(n)),
            // Short printable strings are enough; we don't need to exercise Unicode edge cases here
            // (axis 1 covers raw bytes; here we want type-mismatch coverage).
            "[a-zA-Z0-9_.:-]{0,20}".prop_map(serde_json::Value::String),
            Just(serde_json::Value::Array(vec![])),
            Just(serde_json::Value::Object(serde_json::Map::new())),
        ]
    }

    /// Recursive `serde_json::Value` strategy (depth ≤ 4, branching ≤ 8 children per node).
    fn arb_json_value() -> impl Strategy<Value = serde_json::Value> {
        let leaf = arb_leaf();
        leaf.prop_recursive(
            4,  // max depth
            64, // max total nodes
            8,  // max children per collection
            |inner| {
                prop_oneof![
                    // Random array of arbitrary values.
                    proptest::collection::vec(inner.clone(), 0..8)
                        .prop_map(serde_json::Value::Array),
                    // Random object: mix of random keys + a few known manifest field names at wrong types.
                    proptest::collection::btree_map(
                        prop_oneof![
                            // Occasionally use a real manifest field name with a wrong type.
                            proptest::sample::select(KNOWN_TOP).prop_map(|s| s.to_string()),
                            proptest::sample::select(KNOWN_CONTRIB).prop_map(|s| s.to_string()),
                            // Random keys too.
                            "[a-zA-Z_]{1,12}".prop_map(|s| s.to_string()),
                        ],
                        inner,
                        0..8,
                    )
                    .prop_map(|m| { serde_json::Value::Object(m.into_iter().collect()) }),
                ]
            },
        )
    }

    /// A top-level object strategy: always an `Object` (valid JSON, tests degrade paths, not
    /// the fatal Json boundary). Includes known fields with deliberately wrong types.
    fn arb_manifest_object() -> impl Strategy<Value = serde_json::Value> {
        // Build a base object with a random subset of known fields at wrong types, plus random
        // unknown keys and a fully-random `contributes` subtree.
        (
            arb_json_value(), // id — wrong type
            arb_json_value(), // version — wrong type
            arb_json_value(), // activationEvents — wrong type (expected array of strings)
            arb_json_value(), // capabilities — wrong type (expected array of strings)
            arb_json_value(), // contributes — wrong type (expected object)
            // Extra random key/value pair to drive UnknownKey warnings.
            "[a-zA-Z_]{1,10}".prop_map(|s| s.to_string()),
            arb_json_value(),
        )
            .prop_map(|(id, ver, ae, cap, contrib, extra_key, extra_val)| {
                let mut obj = serde_json::Map::new();
                obj.insert("id".to_string(), id);
                obj.insert("version".to_string(), ver);
                obj.insert("activationEvents".to_string(), ae);
                obj.insert("capabilities".to_string(), cap);
                obj.insert("contributes".to_string(), contrib);
                obj.insert(extra_key, extra_val);
                serde_json::Value::Object(obj)
            })
    }

    proptest! {
        // ------------------------------------------------------------------
        // Axis 1: arbitrary UTF-8 strings
        // Most will be rejected as non-JSON (ManifestError::Json), but the parser must never panic.
        // The "\PC*" strategy generates arbitrary Unicode (including surrogates/nulls/control chars).
        // ------------------------------------------------------------------

        /// Arbitrary UTF-8 bytes never cause a panic; they either parse or return ManifestError.
        #[test]
        fn parse_never_panics_arbitrary_string(s in "\\PC{0,400}") {
            // The only assertion is "did not panic": returning Ok or Err is both fine.
            let _ = Manifest::parse(&s);
        }

        /// Shorter adversarial strings including JSON fragments and control characters.
        #[test]
        fn parse_never_panics_short_ascii(s in ".{0,80}") {
            let _ = Manifest::parse(&s);
        }

        // ------------------------------------------------------------------
        // Axis 2: structured arbitrary JSON objects
        // These are valid JSON (serde_json serialises the Value), so they reach the field-parsing
        // code. Known fields with wrong types → TypeMismatch; extra keys → UnknownKey; missing
        // required fields → MissingField. None may panic.
        // ------------------------------------------------------------------

        /// Structured JSON with known fields at wrong types: parse returns Ok, warnings are sane.
        #[test]
        fn parse_never_panics_structured_json(val in arb_manifest_object()) {
            let src = serde_json::to_string(&val)
                .expect("strategy-generated Value must serialise");
            let result = Manifest::parse(&src);

            // parse must return (it must not abort/panic — the proptest runner catches panics).
            match result {
                Ok((manifest, warnings)) => {
                    // All warnings must be one of the three well-formed variants.
                    for w in &warnings {
                        match w {
                            ManifestWarning::UnknownKey { key } => {
                                prop_assert!(!key.is_empty(), "UnknownKey must have a non-empty key");
                            }
                            ManifestWarning::TypeMismatch { key, expected } => {
                                prop_assert!(!key.is_empty(), "TypeMismatch key must be non-empty");
                                prop_assert!(!expected.is_empty(), "TypeMismatch expected must be non-empty");
                            }
                            ManifestWarning::MissingField { key } => {
                                prop_assert!(!key.is_empty(), "MissingField key must be non-empty");
                            }
                        }
                    }
                    // Reading required fields must not panic (they return plain values).
                    let _id: &str = &manifest.id;
                    let _ver: &str = &manifest.version;
                    let _ae: &[String] = &manifest.activation_events;
                    let _cap: &[String] = &manifest.capabilities;
                    let _ = &manifest.contributes;
                }
                Err(ManifestError::Json { .. }) => {
                    // A structured serde_json::Value round-tripping through to_string should never
                    // produce a non-JSON string, but even if it did, a fatal Json error is acceptable.
                }
            }
        }

        /// Fully-random JSON values (not just objects) also never panic.
        ///
        /// Arrays and scalars hit the "top-level value is not an object" fatal path;
        /// objects hit the full degrade machinery. Neither may panic.
        #[test]
        fn parse_never_panics_any_json_value(val in arb_json_value()) {
            let src = serde_json::to_string(&val)
                .expect("strategy-generated Value must serialise");
            let _ = Manifest::parse(&src);
        }
    }
}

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
        assert_eq!(m.activation_events, vec!["onLanguage:markdown".to_string()]);
        assert_eq!(m.capabilities, vec!["editor:read".to_string()]);
        assert_eq!(m.contributes.status_bar_items.len(), 1);
        assert_eq!(m.contributes.status_bar_items[0].id, "word-count.count");
        assert_eq!(
            m.contributes.status_bar_items[0].alignment,
            Alignment::Right
        );
        assert_eq!(m.contributes.commands.len(), 1);
        assert_eq!(m.contributes.commands[0].id, "word-count.refresh");
        assert_eq!(m.contributes.commands[0].title, "Word Count: Refresh");
        assert_eq!(m.contributes.commands[0].when, None);
        assert!(warns.is_empty(), "clean manifest warns nothing: {warns:?}");
    }

    #[test]
    fn grant_set_derives_from_requested_capabilities() {
        let (m, _) = Manifest::parse(WORD_COUNT).unwrap();
        let grants = m.grant_set();
        assert_eq!(grants.extension_id(), "word-count");
        assert!(grants.allows(&crate::Capability::EditorRead));
        assert!(!grants.allows(&crate::Capability::FsWrite));
    }

    #[test]
    fn activates_on_language_matches_only_the_declared_language() {
        let (m, _) = Manifest::parse(WORD_COUNT).unwrap();
        assert!(m.activates_on_language("markdown"));
        assert!(!m.activates_on_language("rust"));
        // A manifest with no activation events matches nothing.
        let (empty, _) = Manifest::parse(r#"{ "id": "x", "version": "1.0.0" }"#).unwrap();
        assert!(!empty.activates_on_language("markdown"));
    }

    #[test]
    fn malformed_json_is_fatal_not_a_panic() {
        let err = Manifest::parse("{ not json").unwrap_err();
        assert!(matches!(err, ManifestError::Json { .. }));
    }

    #[test]
    fn non_object_top_level_is_fatal() {
        // A syntactically-valid JSON array is still not a manifest object → fatal, not a panic.
        let err = Manifest::parse("[1, 2, 3]").unwrap_err();
        assert!(matches!(err, ManifestError::Json { .. }));
    }

    #[test]
    fn unknown_top_level_key_warns_but_rest_parses() {
        let src = r#"{ "id": "x", "version": "1.0.0", "bogusTopKey": 7,
                       "contributes": { "commands": [{ "id": "x.a", "title": "A" }] } }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.id, "x");
        assert_eq!(m.contributes.commands.len(), 1, "known keys still parse");
        assert!(
            warns
                .iter()
                .any(|w| matches!(w, ManifestWarning::UnknownKey { key } if key == "bogusTopKey")),
            "expected UnknownKey(bogusTopKey), got {warns:?}"
        );
    }

    #[test]
    fn unknown_contributes_key_warns_with_dotted_path() {
        let src = r#"{ "id": "x", "version": "1.0.0",
            "contributes": { "webviews": [], "commands": [{ "id": "x.a", "title": "A" }] } }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.contributes.commands.len(), 1);
        assert!(
            warns.iter().any(
                |w| matches!(w, ManifestWarning::UnknownKey { key } if key == "contributes.webviews")
            ),
            "expected UnknownKey(contributes.webviews), got {warns:?}"
        );
    }

    #[test]
    fn wrong_typed_field_warns_type_mismatch_and_defaults() {
        // `version` is a number, not a string → TypeMismatch + default (empty string).
        let src = r#"{ "id": "x", "version": 7 }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.version, "", "wrong-typed field degrades to default");
        assert!(
            warns.iter().any(|w| matches!(
                w,
                ManifestWarning::TypeMismatch { key, expected }
                    if key == "version" && expected == "string"
            )),
            "expected TypeMismatch(version, string), got {warns:?}"
        );
    }

    #[test]
    fn wrong_typed_array_field_warns_and_defaults_empty() {
        // `capabilities` is a string, not an array → TypeMismatch + empty.
        let src = r#"{ "id": "x", "version": "1.0.0", "capabilities": "editor:read" }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert!(m.capabilities.is_empty(), "non-array degrades to empty");
        assert!(
            warns.iter().any(|w| matches!(
                w,
                ManifestWarning::TypeMismatch { key, expected }
                    if key == "capabilities" && expected == "array of strings"
            )),
            "expected TypeMismatch(capabilities, array of strings), got {warns:?}"
        );
    }

    #[test]
    fn malformed_contribution_entry_degrades_and_warns() {
        // A status-bar item missing its required `id` is dropped + warned; the valid one survives.
        let src = r#"{ "id": "x", "version": "1.0.0",
            "contributes": { "statusBarItems": [
              { "alignment": "left" },
              { "id": "x.ok", "alignment": "right" } ] } }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.contributes.status_bar_items.len(), 1, "valid item kept");
        assert_eq!(m.contributes.status_bar_items[0].id, "x.ok");
        assert_eq!(
            m.contributes.status_bar_items[0].alignment,
            Alignment::Right
        );
        assert!(
            warns.iter().any(|w| matches!(
                w,
                ManifestWarning::TypeMismatch { key, .. } if key == "contributes.statusBarItems[0]"
            )),
            "expected TypeMismatch on the bad entry, got {warns:?}"
        );
    }

    #[test]
    fn missing_required_field_warns_missing() {
        // No `id` at all → MissingField; the rest still parses.
        let src = r#"{ "version": "1.0.0" }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.id, "");
        assert_eq!(m.version, "1.0.0");
        assert!(
            warns
                .iter()
                .any(|w| matches!(w, ManifestWarning::MissingField { key } if key == "id")),
            "expected MissingField(id), got {warns:?}"
        );
    }

    #[test]
    fn manifest_with_no_contributions_is_valid_and_empty() {
        let src = r#"{ "id": "x", "version": "1.0.0" }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.id, "x");
        assert_eq!(m.version, "1.0.0");
        assert_eq!(m.contributes, Contributions::default());
        assert!(m.contributes.commands.is_empty());
        assert!(m.contributes.status_bar_items.is_empty());
        assert!(m.activation_events.is_empty());
        assert!(m.capabilities.is_empty());
        // Only the two MissingField defaults would warn if id/version were absent; here both are
        // present, so the only warnings (if any) are none.
        assert!(
            warns.is_empty(),
            "complete-but-empty manifest is clean: {warns:?}"
        );
    }

    #[test]
    fn full_contributes_parses_every_kind() {
        let src = r#"{
            "id": "full", "version": "2.0.0",
            "contributes": {
              "commands":     [{ "id": "c.a", "title": "A", "when": "editorFocus" }],
              "keybindings":  [{ "key": "cmd-f", "command": "c.a" }],
              "themes":       [{ "name": "Night", "path": "themes/night.json" }],
              "languages":    [{ "id": "toml", "extensions": ["toml"] }],
              "settings":     [{ "key": "full.tabSize", "default": 4 }],
              "statusBarItems":[{ "id": "full.bar", "alignment": "left" }]
            }
          }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert!(warns.is_empty(), "{warns:?}");
        let c = &m.contributes;
        assert_eq!(c.commands[0].when.as_deref(), Some("editorFocus"));
        assert_eq!(c.keybindings[0].key, "cmd-f");
        assert_eq!(c.keybindings[0].command, "c.a");
        assert_eq!(c.themes[0].name, "Night");
        assert_eq!(c.themes[0].path, "themes/night.json");
        assert_eq!(c.languages[0].id, "toml");
        assert_eq!(c.languages[0].extensions, vec!["toml".to_string()]);
        assert_eq!(c.settings[0].key, "full.tabSize");
        assert_eq!(c.settings[0].default, serde_json::json!(4));
        assert_eq!(c.status_bar_items[0].alignment, Alignment::Left);
    }

    #[test]
    fn contributes_not_an_object_degrades_to_default_and_warns() {
        let src = r#"{ "id": "x", "version": "1.0.0", "contributes": "nope" }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.contributes, Contributions::default());
        assert!(
            warns.iter().any(|w| matches!(
                w,
                ManifestWarning::TypeMismatch { key, expected }
                    if key == "contributes" && expected == "object"
            )),
            "expected TypeMismatch(contributes, object), got {warns:?}"
        );
    }

    #[test]
    fn contribution_list_not_an_array_degrades_and_warns() {
        // `contributes.commands` is an object, not an array → whole list degrades to empty + warns.
        let src = r#"{ "id": "x", "version": "1.0.0",
            "contributes": { "commands": { "id": "x.a", "title": "A" } } }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert!(
            m.contributes.commands.is_empty(),
            "non-array list degrades to empty"
        );
        assert!(
            warns.iter().any(|w| matches!(
                w,
                ManifestWarning::TypeMismatch { key, expected }
                    if key == "contributes.commands" && expected == "array"
            )),
            "expected TypeMismatch(contributes.commands, array), got {warns:?}"
        );
    }

    #[test]
    fn non_string_activation_entry_is_dropped_with_warning() {
        let src = r#"{ "id": "x", "version": "1.0.0",
            "activationEvents": ["onLanguage:rust", 42] }"#;
        let (m, warns) = Manifest::parse(src).unwrap();
        assert_eq!(m.activation_events, vec!["onLanguage:rust".to_string()]);
        assert!(
            warns.iter().any(|w| matches!(
                w,
                ManifestWarning::TypeMismatch { key, .. } if key == "activationEvents[1]"
            )),
            "expected per-element TypeMismatch, got {warns:?}"
        );
    }
}

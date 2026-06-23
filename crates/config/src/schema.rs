//! The typed config schema and its friendly, per-key deserialization from a merged TOML table.

use crate::error::ConfigWarning;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The default active-theme name when none is configured.
pub const DEFAULT_ACTIVE_THEME: &str = "dark";

/// The typed, validated configuration produced by layering and deserializing the TOML.
///
/// Construct it via [`crate::Config::load`] (or [`crate::Config::load_from_dirs`]) rather than
/// directly, so friendly validation runs. The accessors expose the general-settings table, the
/// active-theme name, and the keymap selector that the `commands`/`workbench` crates consume; this
/// crate does **not** interpret the settings values or parse keymaps — that is downstream work.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    active_theme: String,
    settings: toml::Table,
    keymap: KeymapSelector,
}

/// How the keymap layer is selected: either an inline `[keymap]` table embedded in config, a path to
/// an external keymap file, or nothing (use the built-in default). The `commands` crate consumes this
/// — this crate neither reads the path nor parses the table.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum KeymapSelector {
    /// No keymap configured — downstream uses the built-in default keymap.
    #[default]
    Default,
    /// A path (relative to the config dir) to an external keymap TOML file.
    Path(std::path::PathBuf),
    /// An inline keymap table to be parsed by the `commands` crate.
    Inline(toml::Table),
}

impl Default for Config {
    fn default() -> Self {
        Self {
            active_theme: DEFAULT_ACTIVE_THEME.to_string(),
            settings: toml::Table::new(),
            keymap: KeymapSelector::Default,
        }
    }
}

impl Config {
    /// The name of the theme the user has selected (defaults to [`DEFAULT_ACTIVE_THEME`]). Resolving
    /// it to a concrete `Theme` is the next task's job; this is just the selector.
    pub fn active_theme(&self) -> &str {
        &self.active_theme
    }

    /// The general-settings table (the `[settings]` section), passed through verbatim for downstream
    /// crates to read their own typed keys from. Empty when unconfigured.
    pub fn settings(&self) -> &toml::Table {
        &self.settings
    }

    /// The keymap selector the `commands` crate consumes to build the keymap layer.
    pub fn keymap(&self) -> &KeymapSelector {
        &self.keymap
    }

    /// Build a `Config` from an already-merged TOML table with friendly validation: unknown top-level
    /// keys are dropped with a warning, a known key of the wrong type degrades to its default with a
    /// warning, and the result is **always** a usable `Config`. Never panics.
    pub(crate) fn from_merged(table: toml::Table, warnings: &mut Vec<ConfigWarning>) -> Self {
        let mut config = Config::default();

        for (key, value) in &table {
            match key.as_str() {
                "active_theme" => match value.as_str() {
                    Some(name) => config.active_theme = name.to_string(),
                    None => warnings.push(ConfigWarning::TypeMismatch {
                        key: "active_theme".to_string(),
                        message: "expected a string".to_string(),
                    }),
                },
                "settings" => match value.as_table() {
                    Some(t) => config.settings = t.clone(),
                    None => warnings.push(ConfigWarning::TypeMismatch {
                        key: "settings".to_string(),
                        message: "expected a table".to_string(),
                    }),
                },
                "keymap" => match Self::parse_keymap(value) {
                    Ok(selector) => config.keymap = selector,
                    Err(message) => warnings.push(ConfigWarning::TypeMismatch {
                        key: "keymap".to_string(),
                        message,
                    }),
                },
                // Any other top-level key is unrecognized: warn, but keep the known keys.
                _ => warnings.push(ConfigWarning::UnknownKey { key: key.clone() }),
            }
        }

        config
    }

    /// Interpret a `keymap` value: a string is a path, a table is inline. Anything else is a type
    /// error returned to the caller as a degrade-to-default message.
    fn parse_keymap(value: &toml::Value) -> Result<KeymapSelector, String> {
        match value {
            toml::Value::String(s) => Ok(KeymapSelector::Path(std::path::PathBuf::from(s))),
            toml::Value::Table(t) => Ok(KeymapSelector::Inline(t.clone())),
            _ => Err("expected a path string or an inline table".to_string()),
        }
    }
}

/// A strongly-typed view of the general-settings section, available to callers that prefer a checked
/// struct over the raw `toml::Table`. Unknown keys inside `[settings]` are captured in `extra` (not an
/// error) so forward-compatible keys round-trip. This is provided for downstream typed access; the
/// canonical accessor remains [`Config::settings`].
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct GeneralSettings {
    /// The editor font family, if set.
    #[serde(default)]
    pub font_family: Option<String>,
    /// The editor font size in points, if set.
    #[serde(default)]
    pub font_size: Option<u32>,
    /// Whether to show line numbers, if set.
    #[serde(default)]
    pub line_numbers: Option<bool>,
    /// Any settings keys not yet typed here, captured verbatim for forward compatibility.
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn table(src: &str) -> toml::Table {
        src.parse().unwrap()
    }

    #[test]
    fn default_config_uses_dark_theme() {
        let c = Config::default();
        assert_eq!(c.active_theme(), "dark");
        assert!(c.settings().is_empty());
        assert_eq!(c.keymap(), &KeymapSelector::Default);
    }

    #[test]
    fn fully_specified_table_round_trips_to_typed_config() {
        let mut warnings = Vec::new();
        let c = Config::from_merged(
            table("active_theme = \"light\"\n[settings]\nfont_size = 14\n"),
            &mut warnings,
        );
        assert_eq!(c.active_theme(), "light");
        assert_eq!(c.settings()["font_size"].as_integer(), Some(14));
        assert!(warnings.is_empty(), "a valid table yields no warnings");
    }

    #[test]
    fn unknown_top_level_key_warns_but_keeps_known_keys() {
        let mut warnings = Vec::new();
        let c = Config::from_merged(
            table("active_theme = \"light\"\nbogus = 1\n"),
            &mut warnings,
        );
        // Known key still applied...
        assert_eq!(c.active_theme(), "light");
        // ...and exactly one unknown-key warning was raised.
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::UnknownKey { key } if key == "bogus"
        ));
    }

    #[test]
    fn type_mismatch_on_known_key_degrades_to_default_and_warns() {
        let mut warnings = Vec::new();
        // active_theme should be a string; here it is an integer.
        let c = Config::from_merged(table("active_theme = 42\n"), &mut warnings);
        assert_eq!(c.active_theme(), "dark", "degraded to default");
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::TypeMismatch { key, .. } if key == "active_theme"
        ));
    }

    #[test]
    fn settings_wrong_type_degrades_to_empty_and_warns() {
        let mut warnings = Vec::new();
        let c = Config::from_merged(table("settings = 5\n"), &mut warnings);
        assert!(c.settings().is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::TypeMismatch { key, .. } if key == "settings"
        ));
    }

    #[test]
    fn keymap_string_is_a_path() {
        let mut warnings = Vec::new();
        let c = Config::from_merged(table("keymap = \"keys.toml\"\n"), &mut warnings);
        assert_eq!(
            c.keymap(),
            &KeymapSelector::Path(std::path::PathBuf::from("keys.toml"))
        );
        assert!(warnings.is_empty());
    }

    #[test]
    fn keymap_table_is_inline() {
        let mut warnings = Vec::new();
        let c = Config::from_merged(table("[keymap]\nbindings = []\n"), &mut warnings);
        assert!(matches!(c.keymap(), KeymapSelector::Inline(_)));
        assert!(warnings.is_empty());
    }

    #[test]
    fn keymap_wrong_type_degrades_and_warns() {
        let mut warnings = Vec::new();
        let c = Config::from_merged(table("keymap = 7\n"), &mut warnings);
        assert_eq!(c.keymap(), &KeymapSelector::Default);
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::TypeMismatch { key, .. } if key == "keymap"
        ));
    }

    #[test]
    fn general_settings_captures_unknown_keys_in_extra() {
        let raw = table("font_size = 16\ncustom = true\n");
        let parsed: GeneralSettings = raw.try_into().unwrap();
        assert_eq!(parsed.font_size, Some(16));
        assert!(parsed.extra.contains_key("custom"));
    }
}

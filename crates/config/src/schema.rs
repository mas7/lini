//! The typed config schema and its friendly, per-key deserialization from a merged TOML table.

use crate::error::ConfigWarning;
use crate::theme::Theme;
use crate::themes::ThemeSet;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The default active-theme name when none is configured.
pub const DEFAULT_ACTIVE_THEME: &str = "dark";

/// The typed, validated configuration produced by layering and deserializing the TOML.
///
/// Construct it via [`crate::Config::load`] (or [`crate::Config::load_from_dirs`]) rather than
/// directly, so friendly validation runs. The accessors expose the general-settings table, the
/// active-theme name (and the resolved active [`Theme`]), the full theme set, and the keymap
/// selector that the `commands`/`workbench` crates consume.
#[derive(Debug, Clone)]
pub struct Config {
    active_theme: String,
    settings: toml::Table,
    keymap: KeymapSelector,
    theme_set: ThemeSet,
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
            theme_set: ThemeSet::bundled(),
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

    /// Resolve the user keymap layer to an optional TOML string for downstream layering.
    ///
    /// - [`KeymapSelector::Default`] — no user layer; returns `Ok(None)`.
    /// - [`KeymapSelector::Inline(table)`] — serializes the table back to a TOML string and
    ///   returns `Ok(Some(...))`. The table must contain a `[[binding]]` array to be meaningful,
    ///   but validation is left to the downstream [`lini_commands::Keymap::parse_layered`] caller —
    ///   a structurally invalid inline table degrades gracefully there rather than being rejected
    ///   here.  A serialization failure returns `Err(ConfigWarning::KeymapSerialize { .. })`.
    /// - [`KeymapSelector::Path(p)`] — reads the file at `p` via [`std::fs::read_to_string`],
    ///   **only after** confirming the path is confined to `config_dir` (see below).
    ///   Returns `Ok(Some(contents))` on success, or `Ok(None)` when the path is rejected by the
    ///   confinement check, or `Err(ConfigWarning::KeymapRead { .. })` on I/O failure.
    ///
    /// # Keymap-path confinement (trust boundary)
    ///
    /// A `keymap = "..."` path is treated as **untrusted input**: the merged config can carry a
    /// workspace-layer `[keymap]` from a `.lini/config.toml` committed to a repository the user
    /// merely opened. To stop a hostile workspace pointing the keymap at an arbitrary file
    /// (`/etc/...`, a secret outside the project), the `Path` arm is confined to `config_dir` —
    /// the trusted directory the selector was loaded from. A relative path is joined onto that
    /// dir; an absolute path or any `..` traversal that escapes it is rejected (`Ok(None)`).
    ///
    /// Callers pass the **workspace config dir** as `config_dir` so the workspace layer is held to
    /// its own directory. A user-supplied path (the user's own `~/Library/Application Support/lini`
    /// or `~/.config/lini`) is already inside the user's trust domain; if a deployment wants to
    /// honor user-layer absolute paths it passes the user config dir instead. Passing `None`
    /// rejects every `Path` (no trusted root → nothing is read).
    ///
    /// Note: a symlink *inside* `config_dir` that points to a target outside it is still followed —
    /// confinement is checked against the lexical joined path, not the canonicalized one.  True
    /// hermetic confinement (e.g. preventing symlink escapes) would require `canonicalize`, which
    /// is intentionally omitted here; the fs follow-and-trust seam treats symlinks as intentional.
    ///
    /// # Errors
    ///
    /// Returns a typed [`ConfigWarning`] on I/O or serialization failure so callers can surface it
    /// via their diagnostic facade — this library crate never writes to stderr.
    pub fn user_keymap_toml(
        &self,
        config_dir: Option<&std::path::Path>,
    ) -> Result<Option<String>, ConfigWarning> {
        match &self.keymap {
            KeymapSelector::Default => Ok(None),
            KeymapSelector::Inline(table) => match toml::to_string(table) {
                Ok(s) => Ok(Some(s)),
                Err(e) => Err(ConfigWarning::KeymapSerialize {
                    message: e.to_string(),
                }),
            },
            KeymapSelector::Path(path) => {
                // Confine the keymap path to the trusted config directory: reject an absolute
                // escape or any `..` traversal that would leave it. No trusted dir → reject.
                // The resolved (dir-joined) path is what we read, so a relative path is read
                // relative to the trusted dir rather than the process CWD.
                let resolved = config_dir.and_then(|dir| {
                    let joined = if path.is_absolute() {
                        path.clone()
                    } else {
                        dir.join(path)
                    };
                    let confined = joined.starts_with(dir)
                        && !joined
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir));
                    confined.then_some(joined)
                });
                let Some(resolved) = resolved else {
                    // Path escapes the trusted config dir — silently reject (confinement, not an
                    // error worth surfacing as a warning since this is expected for hostile input).
                    return Ok(None);
                };
                match std::fs::read_to_string(&resolved) {
                    Ok(s) => Ok(Some(s)),
                    Err(e) => Err(ConfigWarning::KeymapRead {
                        path: resolved,
                        message: e.to_string(),
                    }),
                }
            }
        }
    }

    /// All themes in the set (bundled + any user-/workspace-supplied ones), keyed by name.
    pub fn themes(&self) -> &std::collections::BTreeMap<String, Theme> {
        self.theme_set.themes()
    }

    /// The resolved active theme. Looks up [`Config::active_theme`] in the theme set and returns
    /// it. If the named theme is not present the bundled dark theme is returned; in that case the
    /// caller should also inspect warnings (a [`crate::ConfigWarning::MissingTheme`] will have been
    /// recorded at load time).
    pub fn theme(&self) -> &Theme {
        // Resolve without producing a new warning — the warning is already captured at load time in
        // `Config::load`. We just perform the lookup here.
        self.theme_set
            .themes()
            .get(self.active_theme.as_str())
            .unwrap_or_else(|| {
                // The bundled dark theme is always present; if somehow it is gone we return the
                // first theme in the set (which is also guaranteed non-empty). In practice this
                // branch is unreachable: the dark fallback is hard-coded in `ThemeSet::bundled`.
                self.theme_set.themes().values().next().unwrap_or_else(|| {
                    // Statically unreachable — ThemeSet::bundled always inserts at least the
                    // dark theme. We use panic! here rather than returning an Option because
                    // this branch is a logic-invariant violation, not a user-input path.
                    panic!("ThemeSet is empty — this is a bug in ThemeSet::bundled")
                })
            })
    }

    /// Replace the theme set (used by the loader after parsing user-supplied themes). Not part of
    /// the public API — callers use `Config::load` / `Config::load_from_dirs`.
    pub(crate) fn set_theme_set(&mut self, set: ThemeSet) {
        self.theme_set = set;
    }

    /// Replace this config's theme set with one built from the contribution registry, returning
    /// `self` for chaining. Used by the binary so `themes()` reflects the registry, not just the
    /// bundled set. The active-theme name is re-validated lazily by `theme()` (dark fallback).
    pub fn with_theme_set(mut self, set: ThemeSet) -> Self {
        self.set_theme_set(set);
        self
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
                // `themes` is parsed separately by `load_user_themes` after this pass; skip it
                // here so it does not generate a spurious `UnknownKey` warning.
                "themes" => {}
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

    // ── user_keymap_toml ────────────────────────────────────────────────────────

    #[test]
    fn user_keymap_toml_default_is_none() {
        let c = Config::default();
        assert!(
            c.user_keymap_toml(None).unwrap().is_none(),
            "Default selector must yield Ok(None)"
        );
    }

    #[test]
    fn user_keymap_toml_inline_round_trips() {
        let mut warnings = Vec::new();
        // Use a simple inline table — parse_layered validates the [[binding]] shape downstream.
        let c = Config::from_merged(table("[keymap]\nfoo = \"bar\"\n"), &mut warnings);
        assert!(matches!(c.keymap(), KeymapSelector::Inline(_)));
        // Inline serialization ignores config_dir entirely (no path is read).
        let toml_str = c
            .user_keymap_toml(None)
            .expect("Inline must be Ok")
            .expect("Inline must yield Some");
        // The serialized string must be valid TOML (round-trips back without error).
        let reparsed: toml::Table = toml_str
            .parse()
            .expect("serialized inline must be valid TOML");
        assert_eq!(reparsed.get("foo").and_then(|v| v.as_str()), Some("bar"));
    }

    #[test]
    fn user_keymap_toml_path_missing_returns_keymap_read_warning() {
        let mut warnings = Vec::new();
        // A relative, in-dir path that does not exist on disk: confinement passes but the
        // read fails → Err(ConfigWarning::KeymapRead), never a panic.
        let c = Config::from_merged(table("keymap = \"keymap.toml\"\n"), &mut warnings);
        assert!(matches!(c.keymap(), KeymapSelector::Path(_)));
        let result = c.user_keymap_toml(Some(std::path::Path::new("/home/u/.config/lini")));
        assert!(
            matches!(result, Err(ConfigWarning::KeymapRead { .. })),
            "missing path must yield Err(ConfigWarning::KeymapRead), got {result:?}"
        );
    }

    // ── keymap-path confinement ──────────────────────────────────────────────────

    fn config_with_keymap_path(keymap_path: &str) -> Config {
        let mut warnings = Vec::new();
        Config::from_merged(table(&format!("keymap = {keymap_path:?}\n")), &mut warnings)
    }

    #[test]
    fn keymap_path_outside_config_dir_is_ignored() {
        // A workspace-layer absolute path escaping the trusted config dir must be rejected
        // before any read is attempted — silently returns Ok(None).
        let c = config_with_keymap_path("/etc/evil.toml");
        let dir = std::path::Path::new("/home/u/.config/lini");
        assert!(
            c.user_keymap_toml(Some(dir)).unwrap().is_none(),
            "out-of-dir absolute path must not be read"
        );
    }

    #[test]
    fn keymap_path_with_parent_traversal_is_ignored() {
        // A relative `..` escape must be rejected even though it would join under the dir —
        // silently returns Ok(None).
        let c = config_with_keymap_path("../../../etc/passwd");
        let dir = std::path::Path::new("/home/u/.config/lini");
        assert!(
            c.user_keymap_toml(Some(dir)).unwrap().is_none(),
            "`..` traversal out of the config dir must not be read"
        );
    }

    #[test]
    fn keymap_path_with_no_config_dir_is_ignored() {
        // No trusted root at all → a Path selector reads nothing — returns Ok(None).
        let c = config_with_keymap_path("keys.toml");
        assert!(
            c.user_keymap_toml(None).unwrap().is_none(),
            "without a config dir there is no trusted root, so reject"
        );
    }

    #[test]
    fn keymap_path_inside_config_dir_is_read() {
        // A relative path that resolves inside the trusted dir is accepted and read.
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        std::fs::write(dir.join("keys.toml"), "[[binding]]\n").expect("write keymap");
        let c = config_with_keymap_path("keys.toml");
        let out = c
            .user_keymap_toml(Some(dir))
            .expect("in-dir path must be Ok");
        assert_eq!(
            out.as_deref(),
            Some("[[binding]]\n"),
            "in-dir relative path must be read"
        );
    }

    #[test]
    fn user_keymap_toml_path_not_found_returns_warning() {
        // A path that is within the trust boundary but does not exist → ConfigWarning::KeymapRead,
        // not stderr output and not a panic.
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        // Point at a nonexistent file inside the trusted dir.
        let c = config_with_keymap_path("no_such_keymap_E2.toml");
        let result = c.user_keymap_toml(Some(dir));
        assert!(
            matches!(result, Err(ConfigWarning::KeymapRead { .. })),
            "missing file must be Err(ConfigWarning::KeymapRead), got {result:?}"
        );
    }

    #[test]
    fn general_settings_captures_unknown_keys_in_extra() {
        let raw = table("font_size = 16\ncustom = true\n");
        let parsed: GeneralSettings = raw.try_into().unwrap();
        assert_eq!(parsed.font_size, Some(16));
        assert!(parsed.extra.contains_key("custom"));
    }

    // ---- theme accessors on Config ----

    #[test]
    fn default_config_themes_contains_dark_and_light() {
        let c = Config::default();
        assert!(
            c.themes().contains_key("dark"),
            "default config must expose the bundled dark theme"
        );
        assert!(
            c.themes().contains_key("light"),
            "default config must expose the bundled light theme"
        );
    }

    #[test]
    fn theme_returns_dark_when_active_theme_is_dark() {
        let c = Config::default(); // active_theme defaults to "dark"
        let dark_style_count = crate::default_dark_theme().style_count();
        assert_eq!(
            c.theme().style_count(),
            dark_style_count,
            "active theme 'dark' must resolve to the bundled dark theme"
        );
    }

    #[test]
    fn themes_key_in_merged_table_does_not_warn() {
        let mut warnings = Vec::new();
        // A `[themes]` section must be recognized and not produce an UnknownKey warning.
        let c = Config::from_merged(
            table("active_theme = \"dark\"\n[themes.custom]\nkeyword = \"#ff0000\"\n"),
            &mut warnings,
        );
        assert_eq!(c.active_theme(), "dark");
        assert!(
            warnings.is_empty(),
            "the [themes] key must not emit UnknownKey; warnings: {warnings:?}"
        );
    }
}

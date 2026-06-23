//! The layered loader: parse each layer, deep-merge `defaults → user → workspace`, then deserialize
//! into the typed [`Config`] with friendly, non-fatal validation.

use crate::error::{ConfigError, ConfigWarning};
use crate::merge::merge;
use crate::schema::Config;
use crate::themes::{load_user_themes, ThemeSet};
use std::path::Path;

/// The config file name read inside each config directory by [`Config::load_from_dirs`].
pub const CONFIG_FILE_NAME: &str = "config.toml";

impl Config {
    /// Layer three TOML strings — `defaults`, optional `user`, optional `workspace` — and deserialize
    /// the result into a typed `Config`, returning it alongside any non-fatal [`ConfigWarning`]s.
    ///
    /// The layers are deep-merged left-to-right (via [`crate::merge`]) so **workspace overrides user
    /// overrides defaults** on every leaf. Friendly validation, per D7: a layer whose TOML fails to
    /// parse is **skipped** (the lower already-merged layers are kept) and one
    /// [`ConfigWarning::LayerParse`] is pushed; unknown keys and type-mismatches degrade gracefully
    /// (see [`Config::from_merged`](crate::Config)). This is **pure and headless** — it does no I/O
    /// and never panics; callers that need to read files use [`Config::load_from_dirs`].
    ///
    /// `defaults` is the bundled, build-time-valid default config; if it somehow fails to parse it is
    /// treated as an absent layer (warned), so the result is still a usable `Config` from its typed
    /// defaults.
    pub fn load(
        defaults: &str,
        user: Option<&str>,
        workspace: Option<&str>,
    ) -> (Config, Vec<ConfigWarning>) {
        let mut warnings = Vec::new();
        let mut merged = toml::Table::new();

        for (layer_name, src) in [
            ("defaults", Some(defaults)),
            ("user", user),
            ("workspace", workspace),
        ] {
            let Some(src) = src else { continue };
            match src.parse::<toml::Table>() {
                Ok(layer) => merge(&mut merged, layer),
                // Malformed layer: skip it (keep the lower merged layers) and warn — never abort.
                Err(e) => warnings.push(ConfigWarning::LayerParse {
                    layer: layer_name,
                    message: e.message().to_string(),
                }),
            }
        }

        let mut config = Config::from_merged(merged.clone(), &mut warnings);

        // Build the theme set: start from the bundled defaults, then layer in any user-supplied
        // `[themes.<name>]` entries from the merged config.
        let mut theme_set = ThemeSet::bundled();
        load_user_themes(&merged, &mut theme_set, &mut warnings);

        // If the active-theme name is not in the set, emit a MissingTheme warning now (at load
        // time) so the caller sees it alongside the rest of the load warnings. `Config::theme()`
        // will silently fall back to the bundled dark theme at call time.
        if !theme_set.themes().contains_key(config.active_theme()) {
            warnings.push(ConfigWarning::MissingTheme {
                name: config.active_theme().to_string(),
            });
        }

        config.set_theme_set(theme_set);
        (config, warnings)
    }

    /// The `std::fs`-reading wrapper around [`Config::load`]. Reads `config.toml` from the optional
    /// `user_dir` and `workspace_dir` and feeds their contents (plus the bundled `defaults`) to the
    /// pure core.
    ///
    /// A **missing** file is simply an absent layer — not an error. A file that exists but cannot be
    /// read (permissions, etc.) is a fatal [`ConfigError::Io`]. This crate reads its own bootstrap
    /// config files directly with `std::fs`: the config directories live **outside** the workspace
    /// provider's root, and `lini-config` is L1 → core and cannot depend on `lini-fs`.
    pub fn load_from_dirs(
        defaults: &str,
        user_dir: Option<&Path>,
        workspace_dir: Option<&Path>,
    ) -> Result<(Config, Vec<ConfigWarning>), ConfigError> {
        let user = read_layer(user_dir)?;
        let workspace = read_layer(workspace_dir)?;
        Ok(Config::load(
            defaults,
            user.as_deref(),
            workspace.as_deref(),
        ))
    }
}

/// Read `<dir>/config.toml` if `dir` is `Some` and the file exists. `Ok(None)` means "absent layer";
/// `Err` means the file exists but could not be read.
fn read_layer(dir: Option<&Path>) -> Result<Option<String>, ConfigError> {
    let Some(dir) = dir else { return Ok(None) };
    let path = dir.join(CONFIG_FILE_NAME);
    match std::fs::read_to_string(&path) {
        Ok(contents) => Ok(Some(contents)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ConfigError::Io { path, source }),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::schema::KeymapSelector;

    #[test]
    fn workspace_overrides_user_overrides_defaults() {
        let defaults = "active_theme = \"dark\"\n[settings]\nfont_size = 12\n";
        let user = "active_theme = \"light\"\n[settings]\nfont_size = 13\n";
        let workspace = "[settings]\nfont_size = 14\n";

        let (config, warnings) = Config::load(defaults, Some(user), Some(workspace));
        // active_theme: workspace is silent → user's "light" wins over default "dark".
        assert_eq!(config.active_theme(), "light");
        // font_size: workspace wins.
        assert_eq!(config.settings()["font_size"].as_integer(), Some(14));
        assert!(warnings.is_empty());
    }

    #[test]
    fn missing_layers_fall_back_to_defaults() {
        let defaults = "active_theme = \"dark\"\n";
        let (config, warnings) = Config::load(defaults, None, None);
        assert_eq!(config.active_theme(), "dark");
        assert!(warnings.is_empty());
    }

    #[test]
    fn malformed_user_layer_degrades_to_defaults_with_one_warning() {
        let defaults = "active_theme = \"dark\"\n";
        let user = "this is not valid toml ===";
        let (config, warnings) = Config::load(defaults, Some(user), None);
        // The lower (defaults) layer survives...
        assert_eq!(config.active_theme(), "dark");
        // ...and exactly one layer-parse warning was raised, never a panic.
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::LayerParse { layer, .. } if *layer == "user"
        ));
    }

    #[test]
    fn malformed_workspace_layer_keeps_user_value() {
        let defaults = "active_theme = \"dark\"\n";
        let user = "active_theme = \"light\"\n";
        let workspace = "== broken ==";
        let (config, warnings) = Config::load(defaults, Some(user), Some(workspace));
        // The workspace layer is skipped → the user value (one layer down) is kept.
        assert_eq!(config.active_theme(), "light");
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::LayerParse { layer, .. } if *layer == "workspace"
        ));
    }

    #[test]
    fn unknown_key_in_a_layer_warns_but_keeps_known_keys_through_load() {
        let defaults = "active_theme = \"dark\"\n";
        // The user layer adds a bogus top-level key alongside a valid one.
        let user = "active_theme = \"light\"\nbogus_setting = true\n";
        let (config, warnings) = Config::load(defaults, Some(user), None);
        assert_eq!(config.active_theme(), "light", "known key still applied");
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::UnknownKey { key } if key == "bogus_setting"
        ));
    }

    #[test]
    fn type_mismatch_in_a_layer_degrades_through_load() {
        let defaults = "active_theme = \"dark\"\n";
        // The workspace layer overrides active_theme with a non-string → degrade to default.
        let workspace = "active_theme = 99\n";
        let (config, warnings) = Config::load(defaults, None, Some(workspace));
        assert_eq!(config.active_theme(), "dark");
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            &warnings[0],
            ConfigWarning::TypeMismatch { key, .. } if key == "active_theme"
        ));
    }

    #[test]
    fn keymap_path_flows_through_layers() {
        let defaults = "keymap = \"default.toml\"\n";
        let workspace = "keymap = \"ws.toml\"\n";
        let (config, _) = Config::load(defaults, None, Some(workspace));
        assert_eq!(
            config.keymap(),
            &KeymapSelector::Path(std::path::PathBuf::from("ws.toml"))
        );
    }

    // ---- load_from_dirs: the std::fs wrapper ----

    #[test]
    fn load_from_dirs_with_no_dirs_is_defaults_only() {
        let defaults = "active_theme = \"dark\"\n";
        let (config, warnings) = Config::load_from_dirs(defaults, None, None).unwrap();
        assert_eq!(config.active_theme(), "dark");
        assert!(warnings.is_empty());
    }

    #[test]
    fn load_from_dirs_reads_existing_workspace_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(CONFIG_FILE_NAME),
            "active_theme = \"light\"\n",
        )
        .unwrap();

        let (config, warnings) =
            Config::load_from_dirs("active_theme = \"dark\"\n", None, Some(dir.path())).unwrap();
        assert_eq!(config.active_theme(), "light");
        assert!(warnings.is_empty());
    }

    #[test]
    fn load_from_dirs_missing_file_is_absent_layer_not_error() {
        // A directory that exists but has no config.toml: absent layer, no error.
        let dir = tempfile::tempdir().unwrap();
        let result = Config::load_from_dirs("active_theme = \"dark\"\n", Some(dir.path()), None);
        assert!(result.is_ok());
        assert_eq!(result.unwrap().0.active_theme(), "dark");
    }

    #[test]
    fn load_from_dirs_nonexistent_dir_is_absent_layer() {
        let dir = Path::new("/this/path/does/not/exist/lini");
        let result = Config::load_from_dirs("active_theme = \"dark\"\n", Some(dir), None);
        assert!(result.is_ok(), "a nonexistent dir is just an absent layer");
    }

    // ---- multi-theme + active-theme selection via Config::load ----

    #[test]
    fn load_resolves_active_theme_to_dark_by_default() {
        let defaults = "active_theme = \"dark\"\n";
        let (config, warnings) = Config::load(defaults, None, None);
        assert!(warnings.is_empty());
        let dark_count = crate::default_dark_theme().style_count();
        assert_eq!(
            config.theme().style_count(),
            dark_count,
            "active 'dark' must resolve to the bundled dark theme"
        );
    }

    #[test]
    fn load_resolves_active_theme_to_light_when_set() {
        let defaults = "active_theme = \"light\"\n";
        let (config, warnings) = Config::load(defaults, None, None);
        assert!(warnings.is_empty());
        let light_count = crate::default_light_theme().style_count();
        assert_eq!(
            config.theme().style_count(),
            light_count,
            "active 'light' must resolve to the bundled light theme"
        );
    }

    #[test]
    fn load_missing_active_theme_falls_back_to_dark_and_warns_once() {
        let defaults = "active_theme = \"phantom\"\n";
        let (config, warnings) = Config::load(defaults, None, None);
        assert_eq!(
            warnings.len(),
            1,
            "exactly one MissingTheme warning expected; got: {warnings:?}"
        );
        assert!(
            matches!(&warnings[0], crate::ConfigWarning::MissingTheme { name } if name == "phantom"),
            "expected MissingTheme for 'phantom'"
        );
        // theme() still returns the bundled dark theme.
        let dark_count = crate::default_dark_theme().style_count();
        assert_eq!(
            config.theme().style_count(),
            dark_count,
            "fallback must be the bundled dark theme"
        );
    }

    #[test]
    fn load_exposes_both_bundled_themes_via_themes() {
        let defaults = "active_theme = \"dark\"\n";
        let (config, warnings) = Config::load(defaults, None, None);
        assert!(warnings.is_empty());
        assert!(config.themes().contains_key("dark"));
        assert!(config.themes().contains_key("light"));
    }

    #[test]
    fn load_from_dirs_unreadable_config_is_fatal_io_error() {
        // A present-but-unreadable `config.toml` (here: non-UTF-8 bytes, which the layer read
        // rejects) is a fatal `ConfigError::Io` — not a silently-skipped layer. Deterministic and
        // cross-platform (no permission-bit reliance).
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CONFIG_FILE_NAME), [0xff, 0xfe, 0x00, 0xff]).unwrap();

        let result = Config::load_from_dirs("active_theme = \"dark\"\n", Some(dir.path()), None);
        assert!(
            matches!(result, Err(ConfigError::Io { .. })),
            "an unreadable config.toml must surface ConfigError::Io, got {result:?}"
        );
    }
}

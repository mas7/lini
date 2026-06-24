//! Config errors (the I/O surface) and non-fatal warnings (the friendly-validation surface).

/// A fatal error from the `std::fs`-reading wrapper [`crate::Config::load_from_dirs`].
///
/// The pure [`crate::Config::load`] core never fails — a missing or malformed layer simply degrades
/// to a [`ConfigWarning`]. The only hard error is an unexpected I/O failure when *reading* a config
/// file that exists but cannot be read (permissions, etc.); a file that is merely absent is **not**
/// an error (it is an absent layer).
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A config file exists but could not be read.
    #[error("failed to read config file {path:?}: {source}")]
    Io {
        /// The file that could not be read.
        path: std::path::PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// The hot-reload [`crate::ConfigWatcher`] could not be set up over a config location (e.g. the
    /// path does not exist, or `notify` failed to initialize). Surfacing this as a typed error —
    /// never a panic — lets the caller fall back to a no-watch boot.
    #[error("failed to watch config location {path:?}: {message}")]
    Watch {
        /// The config location that could not be watched.
        path: std::path::PathBuf,
        /// The `notify` setup error message.
        message: String,
    },
}

/// A non-fatal validation finding from loading config. The load always still returns a usable
/// [`crate::Config`]; warnings tell the caller what was ignored or degraded so it can surface them
/// (the binary prints them to stderr — never aborts boot).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigWarning {
    /// A whole layer's TOML failed to parse; the layer was skipped and the lower already-merged
    /// layers were kept.
    #[error("{layer} config could not be parsed and was ignored: {message}")]
    LayerParse {
        /// Which layer was skipped (`"user"` / `"workspace"`).
        layer: &'static str,
        /// The TOML parser's message.
        message: String,
    },
    /// An unknown key was present in the merged config; it was ignored but the known keys still
    /// applied.
    #[error("unknown config key {key:?} was ignored")]
    UnknownKey {
        /// The dotted path of the unrecognized key.
        key: String,
    },
    /// A known key held a value of the wrong type; that key degraded to its default.
    #[error("config key {key:?} had an invalid value and fell back to its default: {message}")]
    TypeMismatch {
        /// The dotted path of the mistyped key.
        key: String,
        /// A short explanation of the expected vs. found type.
        message: String,
    },
    /// The active-theme name does not match any known or user-defined theme; the bundled dark theme
    /// is used as a fallback.
    #[error("theme {name:?} is not defined; falling back to the bundled dark theme")]
    MissingTheme {
        /// The theme name that could not be resolved.
        name: String,
    },
    /// A user- or workspace-supplied `[themes.<name>]` entry failed to parse; it was skipped.
    #[error("user theme {name:?} could not be parsed and was ignored: {message}")]
    UserThemeParse {
        /// The theme-name entry that failed.
        name: String,
        /// The parse error message.
        message: String,
    },
    /// An inline keymap table could not be serialized back to TOML.
    #[error("inline keymap could not be serialized: {message}")]
    KeymapSerialize {
        /// The serialization error message.
        message: String,
    },
    /// The user keymap file at `path` could not be read (permissions, deleted after config was
    /// loaded, etc.).
    #[error("user keymap file {path:?} could not be read: {message}")]
    KeymapRead {
        /// The path that was attempted.
        path: std::path::PathBuf,
        /// The I/O error message.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_render_friendly_messages() {
        let w = ConfigWarning::LayerParse {
            layer: "user",
            message: "expected `=`".to_string(),
        };
        assert!(w.to_string().contains("user"));

        let w = ConfigWarning::UnknownKey {
            key: "settings.bogus".to_string(),
        };
        assert!(w.to_string().contains("settings.bogus"));

        let w = ConfigWarning::TypeMismatch {
            key: "active_theme".to_string(),
            message: "expected a string".to_string(),
        };
        assert!(w.to_string().contains("active_theme"));
        assert!(w.to_string().contains("default"));

        let w = ConfigWarning::MissingTheme {
            name: "phantom".to_string(),
        };
        assert!(w.to_string().contains("phantom"));

        let w = ConfigWarning::UserThemeParse {
            name: "my-theme".to_string(),
            message: "bad color".to_string(),
        };
        assert!(w.to_string().contains("my-theme"));
    }

    #[test]
    fn config_error_io_renders_path() {
        let err = ConfigError::Io {
            path: std::path::PathBuf::from("/x/config.toml"),
            source: std::io::Error::other("boom"),
        };
        assert!(err.to_string().contains("config.toml"));
    }
}

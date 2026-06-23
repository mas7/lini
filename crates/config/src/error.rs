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

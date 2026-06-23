//! `lini-config` — the layered config loader plus the theme model. Deep-merges bundled defaults →
//! user → workspace TOML (workspace wins) into a typed [`Config`] with friendly, non-fatal
//! validation, and owns the `Theme`/`ResolvedStyle` model. See `AGENTS.md` for this crate's charter.

mod theme;
pub use theme::{ResolvedStyle, Rgba, Theme, ThemeBuilder, ThemeError};

mod default_theme;
pub use default_theme::{default_dark_theme, default_light_theme};

mod themes;
pub use themes::{ThemeSet, THEME_NAME_DARK, THEME_NAME_LIGHT};

mod merge;
pub use merge::merge;

mod error;
pub use error::{ConfigError, ConfigWarning};

mod schema;
pub use schema::{Config, GeneralSettings, KeymapSelector, DEFAULT_ACTIVE_THEME};

mod config;
pub use config::CONFIG_FILE_NAME;

mod watcher;
pub use watcher::{
    coalesce, watch_existing, ChangeSignal, ChangeStream, ConfigWatcher, Timestamp, VirtualMillis,
    DEBOUNCE_WINDOW,
};

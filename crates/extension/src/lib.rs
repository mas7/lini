//! `lini-extension` — the headless (L3, GPU-free) extension host core.
//!
//! Owns the `manifest.json` schema + friendly non-fatal validation, the precedence-tiered
//! contribution registry, activation-event matching + lazy-instantiation hooks, the default-deny
//! capability/limits model, the frozen `lini:ext@0.1.0` WIT world, the wasmtime sandbox glue, and
//! the narrow read-only host **service traits** (`HostEditor`/`HostWorkspace`/`HostStatusBar`/
//! `HostNotify`) that `workbench` implements over the live editor. See `AGENTS.md` for the charter.
//!
//! **No GPUI, no rendering, no upward edge.** The crate reaches the editor only through the [`host`]
//! service traits implemented in `workbench`, so it never links `gpui` and never takes an upward or
//! sideways edge in the layering graph.
//!
//! The frozen WIT contract lives in this crate's `wit/` directory (the real `wit/lini.wit` v0 is
//! frozen + compat-tested in a later workstream task); until then the modules below are stubs that
//! the owning H/S tasks flesh out.

// Enforce rustdoc coverage on every public item (charter invariant).
#![deny(missing_docs)]

/// The crate's package name, used by the governance smoke test and diagnostics.
pub const CRATE_NAME: &str = "lini-extension";

pub mod activation;
pub mod builtins;
pub mod capability;
pub mod error;
pub mod host;
pub mod limits;
pub mod manifest;
pub mod registry;

pub use activation::{ActivationEvent, ActivationSet, ActivationTrigger};
pub use builtins::{
    builtin_registry, command_registry_from_contributions, theme_contributions,
    theme_set_from_contributions, BUILTIN_MANIFEST_ID,
};
pub use capability::{Capability, GrantSet};
pub use error::{
    CapabilityDenied, ContributionWarning, HostError, ManifestError, ManifestWarning,
    RegistryError, TrapKind,
};
pub use host::{
    build_engine, build_linker, DenialLog, ExtensionHost, ExtensionHostBuilder, HostEdit,
    HostEditor, HostLevel, HostNotify, HostRange, HostState, HostStatusBar, HostWorkspace,
    Instance, LoadedComponent,
};
pub use limits::{StoreLimitsSpec, MAX_ACTIVATION_DEADLINE, MAX_GUEST_MEMORY_BYTES};
pub use manifest::{
    Alignment, CommandContribution, Contributions, KeybindingContribution, LanguageContribution,
    Manifest, SettingsContribution, StatusBarItemContribution, ThemeContribution, ThemeScopeStyle,
};
pub use registry::{PrecedenceTier, Registry};

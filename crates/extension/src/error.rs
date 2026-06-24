//! `lini-extension` error and non-fatal-warning surfaces (`thiserror`).
//!
//! Nothing here ever panics: a malformed manifest, a denied capability, or a guest trap is a value,
//! not an abort (mirroring [`lini_config`]). These enums are intentionally minimal stubs; the
//! owning workstream tasks (H2/H4/H6, S2+) add variants as each concern lands.

/// A fatal error parsing a `manifest.json` (malformed JSON that is not recoverable as a layer).
///
/// Non-fatal validation findings are [`ManifestWarning`]s instead, mirroring
/// [`lini_config::ConfigWarning`]: a malformed field degrades and warns, never aborts.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    /// The manifest bytes were not valid JSON at all.
    #[error("manifest is not valid JSON: {0}")]
    Json(String),
}

/// A non-fatal manifest-validation finding (the parse still yields a usable manifest).
///
/// Mirrors [`lini_config::ConfigWarning`]: a malformed field degrades and warns, never panics.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestWarning {
    /// An unknown top-level key was ignored.
    #[error("unknown manifest key {key:?} was ignored")]
    UnknownKey {
        /// The dotted path of the unrecognized key.
        key: String,
    },
}

/// A registry ingest/query error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// Two contributions of the same id collided at the same precedence tier.
    #[error("duplicate contribution {id:?} at tier {tier} (extensions {a:?} and {b:?})")]
    DuplicateAtTier {
        /// The colliding contribution id.
        id: String,
        /// The tier name at which they collided.
        tier: &'static str,
        /// One contributing extension id.
        a: String,
        /// The other contributing extension id.
        b: String,
    },
}

/// A host-call failure surfaced to the guest (mediated editor/workspace seam).
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// The requested buffer range was out of bounds for the active document.
    #[error("range {start}..{end} is out of bounds (len {len})")]
    RangeOutOfBounds {
        /// Range start byte offset.
        start: u32,
        /// Range end byte offset.
        end: u32,
        /// The active buffer length.
        len: u32,
    },
}

/// A capability check denied a host call (default-deny). Returned for `result`-typed WIT imports;
/// infallible imports trap the guest instead (see [`crate::host`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("capability {requested} was not granted to extension {extension:?}")]
pub struct CapabilityDenied {
    /// The extension whose call was denied.
    pub extension: String,
    /// A human-readable description of the missing capability.
    pub requested: String,
}

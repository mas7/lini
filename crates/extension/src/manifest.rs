//! The `manifest.json` schema (serde) with friendly, non-fatal validation.
//!
//! Parsing degrades per-field (mirroring [`lini_config::Config`]): a malformed entry is dropped and
//! a [`crate::ManifestWarning`] is emitted; the rest of the manifest still parses. Only JSON that is
//! not parseable at all is a fatal [`crate::ManifestError`].
//!
//! Stub: the `Manifest`/`Contributions` schema + `Manifest::parse` land in workstream task H2/S4.

/// Placeholder for the manifest-module surface; replaced by `Manifest::parse` in task H2/S4.
pub const MODULE: &str = "manifest";

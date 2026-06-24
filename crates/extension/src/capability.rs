//! The default-deny capability model.
//!
//! The [`Capability`] enum, the [`GrantSet`] derived from a manifest's requested capabilities, and
//! the default-deny check that gates every host import: an empty grant set permits nothing. This is
//! the security keystone — fully headless, oracle-tested, no wasmtime involved.
//!
//! Stub: the `Capability`/`GrantSet`/`GrantWarning` types land in workstream task H5/S3.

/// Placeholder for the capability-module surface; replaced by `Capability` in task H5/S3.
pub const MODULE: &str = "capability";

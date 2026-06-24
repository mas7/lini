//! The precedence-tiered contribution registry.
//!
//! Ingests parsed manifests into a deduplicated, precedence-ordered index of contributions
//! (commands, keybindings, themes, languages, settings, status-bar items). A duplicate id within
//! one precedence tier is a [`crate::RegistryError`]; across tiers, the higher tier wins.
//!
//! Stub: the `Registry`/`PrecedenceTier` types land in workstream task H3/S7.

/// Placeholder for the registry-module surface; replaced by `Registry` in task H3/S7.
pub const MODULE: &str = "registry";

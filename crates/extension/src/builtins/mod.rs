//! The built-in contributions — Lini's own themes/commands/etc. expressed as registry contribution
//! data, so "built-ins are contributions too": the contribution registry, not a hand-written
//! `bundled()` constructor, is the single source of "what is contributed". Each submodule is a pure
//! data exporter (no color/command tables are duplicated; they are adapted from the owning crates).

pub mod commands;
pub mod registry;
pub mod themes;

pub use registry::{builtin_registry, BUILTIN_MANIFEST_ID};

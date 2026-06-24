//! The resource-limits model (epoch deadline + guest memory cap).
//!
//! The [`Limits`] a guest instance runs under, plus the workspace-wide ceilings the host enforces
//! via wasmtime epoch interruption and a memory cap. The deadline is a value advanced manually in
//! tests (clock-free), so the limit logic stays headless.
//!
//! Stub: `Limits`/`MAX_ACTIVATION_DEADLINE`/`MAX_GUEST_MEMORY_BYTES` land in workstream task S/X.

/// Placeholder for the limits-module surface; replaced by `Limits` in workstream task S/X.
pub const MODULE: &str = "limits";

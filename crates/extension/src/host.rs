//! The narrow read-only host **service traits** + the wasmtime sandbox glue.
//!
//! Defines the `HostEditor`/`HostWorkspace`/`HostStatusBar`/`HostNotify` service traits that
//! `workbench` implements over the live `Document`/`Workspace`, plus the wasmtime `Engine`/`Linker`/
//! per-instance `Store` host that drives capability-gated, epoch-interrupted, memory-capped guest
//! calls. This crate never owns the live editor — it reaches it only through these traits, so it
//! never links `gpui`.
//!
//! Stub: the service traits + wasmtime host land in workstream task S5/X.

/// Placeholder for the host-module surface; replaced by the `Host*` service traits in task S5/X.
pub const MODULE: &str = "host";

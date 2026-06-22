//! Panel trait — the minimal sidebar-panel seam for Phase-4 (D10 deviation).
//!
//! The full extension/contribution registry is deferred to Phase 6 (see D10 deviation
//! in `AGENTS.md`).  This trait is the documented interface that Phase 6 will replace.

/// A sidebar panel hosted by the [`Workbench`].
///
/// Minimal v1 seam — the full contribution/extension registry is deferred (spec D10).
/// Built-in panels (Explorer, future Search) implement this trait and register with
/// the `Workbench` directly until Phase 6 introduces the real contribution registry.
pub trait Panel {
    /// The short title shown in the activity bar / panel header.
    fn title(&self) -> &str;
}

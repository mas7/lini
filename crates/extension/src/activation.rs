//! Activation-event matching + lazy-instantiation hooks.
//!
//! Models the `activationEvents` an extension declares (`onLanguage:*`, `onCommand:*`, …) and the
//! [`ActivationSet`] matcher the host queries to decide when to lazily instantiate an extension's
//! wasm component. Pure and clock-free.
//!
//! Stub: the `ActivationEvent`/`ActivationSet` types land in workstream task H4/S8.

/// Placeholder for the activation-module surface; replaced by `ActivationEvent` in task H4/S8.
pub const MODULE: &str = "activation";

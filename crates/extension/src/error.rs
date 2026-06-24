//! The crate's typed error surface (`thiserror`). Nothing here ever panics; a malformed manifest,
//! a denied capability, or a guest trap is a value, not an abort (mirrors `lini_config`).
//!
//! **Fatal vs. non-fatal:** [`ManifestError`] is fatal (parse fails entirely); [`ManifestWarning`]
//! is non-fatal (a single field was unrecognisable but the rest of the manifest still loads).

/// A host import was called whose backing [`crate::capability`] the manifest did not grant.
///
/// For `result`-typed WIT imports this is surfaced to the guest as the error arm; for infallible
/// imports the host traps the instance instead (the call never reaches a host resource — spec §3.3).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("capability denied: import `{import}` requires `{capability}`, which was not granted")]
pub struct CapabilityDenied {
    /// The host import that was refused (e.g. `"apply-edit"`).
    pub import: String,
    /// The capability the manifest would have had to declare (e.g. `"editor:write"`).
    pub capability: String,
}

/// A failure originating in the wasmtime sandbox (instantiation, a guest trap, or a host-call
/// failure). Carries a message, never a live wasmtime handle, so it stays GPU-free and `Send`.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// The component failed to compile or instantiate.
    #[error("failed to instantiate extension component: {message}")]
    Instantiate {
        /// The wasmtime error message.
        message: String,
    },
    /// The guest trapped (an epoch-deadline interrupt, a memory-cap growth failure, or a panic).
    /// `kind` classifies the trap so the sandbox-limit proofs can assert *which* bound fired
    /// ([`is_epoch_interrupt`](HostError::is_epoch_interrupt) /
    /// [`is_memory_denied`](HostError::is_memory_denied)); `reason` keeps the original wasmtime text.
    #[error("extension guest trapped: {reason}")]
    Trap {
        /// A short human-readable reason (e.g. `"epoch deadline exceeded"`).
        reason: String,
        /// The classified cause of the trap (epoch interrupt / memory cap / other).
        kind: TrapKind,
    },
    /// A denied capability propagated out of an infallible host call as a trap.
    #[error(transparent)]
    Denied(#[from] CapabilityDenied),
}

impl HostError {
    /// `true` iff this is a guest trap caused by crossing the epoch deadline (a runaway guest was
    /// interrupted). The wasmtime glue classifies a `Trap::Interrupt` as
    /// [`TrapKind::EpochInterrupt`] when mapping the failed call.
    pub fn is_epoch_interrupt(&self) -> bool {
        matches!(
            self,
            HostError::Trap {
                kind: TrapKind::EpochInterrupt,
                ..
            }
        )
    }

    /// `true` iff this is a guest trap caused by an over-cap linear-memory growth being denied by the
    /// store's `ResourceLimiter` (the guest trapped without OOMing the host). The wasmtime glue
    /// classifies it as [`TrapKind::MemoryDenied`] when the limiter's over-cap `Err` surfaces.
    pub fn is_memory_denied(&self) -> bool {
        matches!(
            self,
            HostError::Trap {
                kind: TrapKind::MemoryDenied,
                ..
            }
        )
    }
}

/// The classified cause of a guest [`HostError::Trap`]. The wasmtime glue (`host.rs`) inspects the
/// raw `wasmtime::Error` when mapping a failed call and tags it here, so the sandbox-limit proofs can
/// assert *which* deterministic bound fired without parsing free-form trap text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrapKind {
    /// The epoch deadline was crossed (a `wasmtime::Trap::Interrupt`) — a runaway guest was
    /// interrupted within the activation deadline (spec §3.4).
    EpochInterrupt,
    /// An over-cap linear-memory growth was denied by the store's `ResourceLimiter`. The limiter
    /// returns an `Err` on a grow past `MAX_GUEST_MEMORY_BYTES`, so the guest traps inside the
    /// sandbox WITHOUT OOMing the host (spec §3.4).
    MemoryDenied,
    /// Any other trap (a guest panic, an unreachable, a denied infallible host import, …).
    Other,
}

/// A fatal error parsing a `manifest.json` (the schema is unrecoverable JSON). Non-fatal findings
/// are [`ManifestWarning`]s instead, mirroring `lini_config::ConfigWarning`.
///
/// Only unrecoverable parse failures live here; field-level problems (unknown keys, wrong types,
/// missing optional fields) become warnings so the manifest degrades gracefully.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    /// The manifest text was not valid JSON.
    #[error("manifest is not valid JSON: {message}")]
    Json {
        /// The `serde_json` error message.
        message: String,
    },
}

/// A non-fatal manifest-validation finding (the parse still yields a usable manifest).
///
/// Mirrors `lini_config::ConfigWarning`: a malformed field degrades and warns, never panics.
/// Collected and returned alongside a successful [`ManifestError`]-free parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestWarning {
    /// An unknown top-level key was encountered and ignored.
    ///
    /// Emitted so extension authors are notified of typos without breaking activation.
    #[error("unknown manifest key {key:?} was ignored")]
    UnknownKey {
        /// The dotted path of the unrecognised key.
        key: String,
    },
    /// A known key held a value of the wrong JSON type and was replaced by the default.
    ///
    /// Emitted so authors see type errors without a hard failure (degrades gracefully).
    #[error("manifest key {key:?} has wrong type (expected {expected}); using default")]
    TypeMismatch {
        /// The dotted path of the field.
        key: String,
        /// A short description of the expected type (e.g. `"string"`, `"array of strings"`).
        expected: String,
    },
    /// A required field was absent; the manifest loaded with a built-in default.
    ///
    /// Non-fatal because the registry can substitute a sane default (e.g. empty activation list).
    #[error("manifest key {key:?} is missing; using default")]
    MissingField {
        /// The dotted path of the absent field.
        key: String,
    },
}

/// A non-fatal finding from loading contributions into live Phase-5 state. The load always still
/// returns usable state; a warning records what was skipped or degraded (the binary prints these
/// to stderr — never aborts boot), mirroring [`lini_config::ConfigWarning`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContributionWarning {
    /// A contributed theme's scope table failed to parse; the theme was skipped. The same friendly
    /// shape as `lini_config::ConfigWarning::UserThemeParse`, since both paths share `parse_theme`.
    #[error("contributed theme {name:?} could not be parsed and was ignored: {message}")]
    ThemeParse {
        /// The theme name that failed.
        name: String,
        /// The parse error message.
        message: String,
    },
    /// A contributed command's `when` clause failed to parse; the command was registered with no
    /// `when` guard (degraded to always-available) rather than dropped.
    #[error("contributed command {id:?} has an invalid `when` clause, treated as always-available: {message}")]
    CommandWhenParse {
        /// The command id whose `when` failed.
        id: String,
        /// The parse error message.
        message: String,
    },
}

/// A fatal error ingesting a manifest into the contribution registry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    /// Two extensions in the same precedence tier claimed the same contribution id. Across tiers the
    /// higher tier wins (no error); within a tier a collision is unresolvable and must be surfaced.
    #[error(
        "duplicate contribution id `{id}` at precedence tier `{tier}` (claimed by `{a}` and `{b}`)"
    )]
    DuplicateAtTier {
        /// The colliding contribution id.
        id: String,
        /// The precedence tier name the collision occurred at.
        tier: &'static str,
        /// One colliding source extension id.
        a: String,
        /// The other colliding source extension id.
        b: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_render_friendly_messages() {
        let d = CapabilityDenied {
            capability: "editor:write".to_string(),
            import: "apply-edit".to_string(),
        };
        assert!(d.to_string().contains("apply-edit"));
        assert!(d.to_string().contains("editor:write"));

        let h = HostError::Trap {
            reason: "epoch deadline exceeded".to_string(),
            kind: TrapKind::EpochInterrupt,
        };
        assert!(h.to_string().contains("deadline"));

        let m = ManifestError::Json {
            message: "expected `,`".to_string(),
        };
        assert!(m.to_string().contains("expected"));

        let r = RegistryError::DuplicateAtTier {
            id: "lini.word-count".to_string(),
            tier: "default",
            a: "ext-a".to_string(),
            b: "ext-b".to_string(),
        };
        assert!(r.to_string().contains("word-count"));
    }

    #[test]
    fn host_error_denied_wraps_capability_denied() {
        let denied = CapabilityDenied {
            capability: "fs:read".to_string(),
            import: "read-file".to_string(),
        };
        let h: HostError = denied.into();
        let s = h.to_string();
        assert!(s.contains("read-file"));
        assert!(s.contains("fs:read"));
    }

    #[test]
    fn trap_kind_classifiers_match_only_their_own_kind() {
        let epoch = HostError::Trap {
            reason: "interrupt".to_string(),
            kind: TrapKind::EpochInterrupt,
        };
        assert!(epoch.is_epoch_interrupt());
        assert!(!epoch.is_memory_denied());

        let mem = HostError::Trap {
            reason: "memory limit exceeded".to_string(),
            kind: TrapKind::MemoryDenied,
        };
        assert!(mem.is_memory_denied());
        assert!(!mem.is_epoch_interrupt());

        let other = HostError::Trap {
            reason: "unreachable".to_string(),
            kind: TrapKind::Other,
        };
        assert!(!other.is_epoch_interrupt());
        assert!(!other.is_memory_denied());

        // A non-trap variant is never an epoch/memory classification.
        let inst = HostError::Instantiate {
            message: "x".to_string(),
        };
        assert!(!inst.is_epoch_interrupt());
        assert!(!inst.is_memory_denied());
    }

    #[test]
    fn host_error_instantiate_message() {
        let h = HostError::Instantiate {
            message: "component type mismatch".to_string(),
        };
        assert!(h.to_string().contains("component type mismatch"));
    }

    #[test]
    fn manifest_warnings_render() {
        let w1 = ManifestWarning::UnknownKey {
            key: "engines.vscode".to_string(),
        };
        assert!(w1.to_string().contains("engines.vscode"));

        let w2 = ManifestWarning::TypeMismatch {
            key: "activationEvents".to_string(),
            expected: "array of strings".to_string(),
        };
        assert!(w2.to_string().contains("activationEvents"));
        assert!(w2.to_string().contains("array of strings"));

        let w3 = ManifestWarning::MissingField {
            key: "displayName".to_string(),
        };
        assert!(w3.to_string().contains("displayName"));
        assert!(w3.to_string().contains("default"));
    }

    #[test]
    fn contribution_warnings_render_friendly_and_carry_their_id() {
        let t = ContributionWarning::ThemeParse {
            name: "dark".to_string(),
            message: "invalid color literal \"nope\"".to_string(),
        };
        let s = t.to_string();
        assert!(s.contains("dark"), "theme name surfaced: {s}");
        assert!(s.contains("ignored"), "skip is communicated: {s}");
        assert!(s.contains("invalid color"), "cause surfaced: {s}");

        let c = ContributionWarning::CommandWhenParse {
            id: "x.bad".to_string(),
            message: "unexpected token".to_string(),
        };
        let s = c.to_string();
        assert!(s.contains("x.bad"), "command id surfaced: {s}");
        assert!(
            s.contains("always-available"),
            "degrade-not-drop is communicated: {s}"
        );

        // Clone + Eq hold (collected into a Vec, compared in tests).
        assert_eq!(t.clone(), t);
        assert_ne!(t, c);
    }

    #[test]
    fn registry_error_duplicate_id() {
        let e = RegistryError::DuplicateAtTier {
            id: "lini.word-count".to_string(),
            tier: "default",
            a: "ext-a".to_string(),
            b: "ext-b".to_string(),
        };
        assert!(e.to_string().contains("word-count"));
        assert!(e.to_string().contains("precedence tier"));
    }

    #[test]
    fn capability_denied_debug_and_clone() {
        let d = CapabilityDenied {
            capability: "editor:write".to_string(),
            import: "apply-edit".to_string(),
        };
        let d2 = d.clone();
        assert_eq!(d, d2);
        let dbg = format!("{d:?}");
        assert!(dbg.contains("CapabilityDenied"));
    }
}

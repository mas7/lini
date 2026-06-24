//! Sandbox limit configuration: the named safety consts and a pure spec the wasmtime glue maps
//! to a `StoreLimits` + epoch deadline. The deadline is advanced manually in tests (no wall clock).
//!
//! This module is **headless and clock-free**: it carries only plain values. Workstream task S5 maps
//! [`StoreLimitsSpec`] onto wasmtime's `StoreLimitsBuilder` + an epoch deadline, so no wasmtime type
//! ever leaks into this crate's lower layers.

use std::time::Duration;

/// The maximum wall-time a guest may run inside `activate`/a handler before the epoch interrupt
/// traps it. Bounded so a runaway guest can never hang a keystroke (spec §3.4). 250 ms.
pub const MAX_ACTIVATION_DEADLINE: Duration = Duration::from_millis(250);

/// The maximum guest linear memory; an over-cap allocation fails inside the guest, never OOMing
/// the host (spec §3.4). 64 MiB.
pub const MAX_GUEST_MEMORY_BYTES: usize = 64 << 20;

/// A pure description of a guest store's limits. Workstream S maps this onto wasmtime's
/// `StoreLimitsBuilder` + epoch deadline; keeping it a plain value keeps this module headless.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreLimitsSpec {
    /// The linear-memory cap in bytes.
    pub max_memory_bytes: usize,
    /// The activation/handler deadline.
    pub deadline: Duration,
}

impl Default for StoreLimitsSpec {
    fn default() -> Self {
        Self {
            max_memory_bytes: MAX_GUEST_MEMORY_BYTES,
            deadline: MAX_ACTIVATION_DEADLINE,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use std::time::Duration;

    #[test]
    fn deadline_and_memory_consts_are_bounded() {
        assert!(MAX_ACTIVATION_DEADLINE >= Duration::from_millis(50));
        assert!(
            MAX_ACTIVATION_DEADLINE <= Duration::from_secs(2),
            "activation must not hang a keystroke"
        );
        // The memory bounds fold to constants, so they are `const` asserts (compile-time checked).
        const {
            assert!(MAX_GUEST_MEMORY_BYTES >= 1 << 20); // at least 1 MiB to be useful
            assert!(MAX_GUEST_MEMORY_BYTES <= 256 << 20); // capped so a guest can't OOM the host
        }
    }

    #[test]
    fn store_limits_spec_carries_the_memory_cap() {
        let spec = StoreLimitsSpec::default();
        assert_eq!(spec.max_memory_bytes, MAX_GUEST_MEMORY_BYTES);
        assert_eq!(spec.deadline, MAX_ACTIVATION_DEADLINE);
    }

    #[test]
    fn store_limits_spec_is_a_plain_copy_value() {
        // A pure value: Copy + Eq, so the wasmtime glue can take it by value without borrowing.
        let a = StoreLimitsSpec::default();
        let b = a;
        assert_eq!(a, b);
        let custom = StoreLimitsSpec {
            max_memory_bytes: 1 << 20,
            deadline: Duration::from_millis(100),
        };
        assert_ne!(custom, a);
    }
}

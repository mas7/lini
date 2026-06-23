//! Shared epoch/supersession and debounce primitives for off-thread queries in the workbench.
//!
//! Every off-thread query (content search, fuzzy file/symbol/command matching) must
//! satisfy three invariants from spec D3:
//!
//! 1. **Epoch supersession** — a result arriving after a newer query has been launched must
//!    be discarded, never installed. This mirrors `editor::EditorSyntax::install_if_current` /
//!    `current_generation` exactly.
//! 2. **Cancel-on-keystroke** — when the user types a new character the prior in-flight query
//!    is superseded immediately; the background task checks [`DebounceToken::is_cancelled`]
//!    between work chunks and stops early.
//! 3. **UI-thread-only install** — no workbench state is mutated off-thread; the background
//!    task returns its result to the UI thread via the `cx.spawn` / `cx.update` channel and
//!    calls `install_if_current` there.
//!
//! # Usage pattern (Tasks 13 / 16 follow this shape)
//!
//! ```ignore
//! // UI thread (inside a view method):
//! let epoch = self.query_epoch.advance();          // bumps the counter
//! let token = self.query_epoch.debounce_token();   // cheap cancel flag for the task
//! cx.spawn(async move |this, cx| {
//!     // Compute result on background executor:
//!     let result = cx.background_executor().spawn(async move {
//!         // check token.is_cancelled() between batches
//!         expensive_query(&token)
//!     }).await;
//!     // Install on UI thread — epoch guard prevents stale installs:
//!     this.update(&mut cx, |view, cx| {
//!         if view.query_epoch.install_if_current(epoch) {
//!             view.apply_result(result, cx);
//!             cx.notify();
//!         }
//!     }).ok();
//! }).detach();
//! ```
//!
//! The pure epoch/guard logic ([`QueryEpoch`]) carries no GPUI dependency and is
//! unit-testable without a GPUI context.

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

// ── Epoch counter ────────────────────────────────────────────────────────────

/// A monotonically increasing epoch counter shared between the UI thread and background tasks.
///
/// The UI thread holds a `QueryEpoch` and calls [`advance`](QueryEpoch::advance) on every new
/// keystroke / query launch. Background tasks receive the epoch value at spawn time
/// (a plain `u64`) and the [`DebounceToken`] (a cheap `Arc` clone). On the UI thread, the
/// completed result is installed only when `install_if_current(epoch)` returns `true` —
/// i.e. no newer query has been launched since this task was spawned.
///
/// Mirrors `editor::EditorSyntax`'s `generation: Arc<AtomicUsize>` pattern precisely.
pub struct QueryEpoch {
    counter: Arc<AtomicU64>,
}

impl QueryEpoch {
    /// Construct a fresh counter starting at 0.
    pub fn new() -> Self {
        Self {
            counter: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Bump the counter and return the new epoch value for the task being launched.
    ///
    /// Analogous to `EditorSyntax::on_edit` (which also bumps the generation).
    pub fn advance(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// The current epoch (what a task must equal to still be current).
    ///
    /// Analogous to `EditorSyntax::current_generation`.
    pub fn current(&self) -> u64 {
        self.counter.load(Ordering::SeqCst)
    }

    /// Install guard: returns `true` only if `epoch` equals the current counter value.
    ///
    /// Call this on the UI thread after receiving the background result. If it returns
    /// `false` a newer query superseded this one and the result must be discarded.
    ///
    /// Analogous to the epoch check inside `EditorSyntax::install_if_current`.
    pub fn install_if_current(&self, epoch: u64) -> bool {
        epoch == self.counter.load(Ordering::SeqCst)
    }

    /// A cheap [`DebounceToken`] the background task polls to detect cancellation.
    ///
    /// Advancing the counter (i.e. calling [`advance`](QueryEpoch::advance)) automatically
    /// makes any previously issued token stale: the task calls
    /// [`DebounceToken::is_cancelled`] which compares the token's snapshot epoch to the
    /// shared counter.
    ///
    /// Analogous to `EditorSyntax::generation_handle`.
    pub fn debounce_token(&self) -> DebounceToken {
        DebounceToken {
            snapshot: self.counter.load(Ordering::SeqCst),
            counter: Arc::clone(&self.counter),
        }
    }
}

impl Default for QueryEpoch {
    fn default() -> Self {
        Self::new()
    }
}

// ── Debounce / cancel token ──────────────────────────────────────────────────

/// A lightweight, cheaply-clonable cancel token a background task polls between work chunks.
///
/// Issued by [`QueryEpoch::debounce_token`]; becomes stale the moment the UI thread calls
/// [`QueryEpoch::advance`], because the shared counter advances past the snapshot. The
/// background task should call [`is_cancelled`](DebounceToken::is_cancelled) between
/// batches / files and abort early if it returns `true`.
///
/// The token does NOT own a stop flag of its own — it re-uses the same `Arc<AtomicU64>`
/// as the epoch counter, so no extra allocation is needed. A task spawned for epoch N
/// is cancelled the instant the UI thread starts epoch N+1.
#[derive(Clone)]
pub struct DebounceToken {
    /// The epoch value at the moment this token was issued.
    snapshot: u64,
    /// Shared counter; advancing it supersedes this token.
    counter: Arc<AtomicU64>,
}

impl DebounceToken {
    /// Returns `true` if a newer query has been launched (the counter moved past
    /// `snapshot`), meaning this task should stop and discard its partial result.
    pub fn is_cancelled(&self) -> bool {
        self.counter.load(Ordering::SeqCst) != self.snapshot
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// A fresh `QueryEpoch` starts at 0 — no advance has occurred.
    #[test]
    fn fresh_counter_starts_at_zero() {
        let eq = QueryEpoch::new();
        assert_eq!(eq.current(), 0, "counter must start at 0");
    }

    /// Mirroring `install_if_current_accepts_current_generation`:
    /// a query tagged with the current epoch installs successfully.
    #[test]
    fn install_if_current_accepts_current_epoch() {
        let eq = QueryEpoch::new();
        let epoch = eq.advance(); // → 1
        assert_eq!(epoch, 1, "first advance must yield epoch 1");
        assert!(
            eq.install_if_current(epoch),
            "current epoch must be accepted"
        );
    }

    /// Mirroring `install_if_current_rejects_stale_generation`:
    /// a query from a prior epoch (before the counter advanced) is rejected.
    #[test]
    fn install_if_current_rejects_stale_epoch() {
        let eq = QueryEpoch::new();
        let stale = eq.advance(); // epoch = 1 (task started here)
        eq.advance(); //  epoch → 2 (UI thread started a new query)

        assert!(
            !eq.install_if_current(stale),
            "a stale epoch (1) must be rejected when current is 2"
        );
    }

    /// Mirroring `install_if_current_supersedes_when_newer_edit_arrives`:
    /// a task started at epoch N is superseded when the counter reaches N+1,
    /// but the epoch-N+1 task installs correctly.
    #[test]
    fn install_if_current_supersedes_when_newer_query_arrives() {
        let eq = QueryEpoch::new();
        let first = eq.advance(); // epoch → 1  (first query in flight)
        let second = eq.advance(); // epoch → 2  (second query supersedes first)

        // The first query's result must be dropped.
        assert!(
            !eq.install_if_current(first),
            "epoch 1 must be superseded by epoch 2"
        );
        // The second query's result installs.
        assert!(
            eq.install_if_current(second),
            "epoch 2 is current and must be accepted"
        );
    }

    /// A token issued before an advance reports cancelled after that advance.
    #[test]
    fn debounce_token_becomes_cancelled_after_advance() {
        let eq = QueryEpoch::new();
        eq.advance(); // epoch → 1
        let token = eq.debounce_token(); // snapshot = 1

        assert!(!token.is_cancelled(), "token is live at epoch 1");

        eq.advance(); // epoch → 2 (new keystroke)
        assert!(
            token.is_cancelled(),
            "token must be cancelled once the counter advances past its snapshot"
        );
    }

    /// A token cloned into a background task sees the cancellation through the `Arc`.
    #[test]
    fn cloned_debounce_token_shares_cancellation_state() {
        let eq = QueryEpoch::new();
        eq.advance(); // epoch → 1
        let token = eq.debounce_token();
        let cloned = token.clone();

        assert!(!cloned.is_cancelled(), "clone is live before advance");
        eq.advance(); // epoch → 2
        assert!(
            cloned.is_cancelled(),
            "clone sees cancellation through the shared Arc"
        );
    }
}

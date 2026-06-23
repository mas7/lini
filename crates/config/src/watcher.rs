//! [`ConfigWatcher`] — a `notify`-backed, debounced hot-reload signal over the config locations (D8).
//!
//! ## Watcher home (spec D8)
//!
//! The user-config dir (`~/Library/Application Support/lini/`) lies **outside** the workspace
//! root, so the Phase-4 `lini-fs` workspace-tree watcher cannot cover it. `lini-config` therefore
//! owns its own narrowly-scoped `notify` watcher over the config **locations** (the user dir + the
//! workspace `.lini/`). The two watchers cover **disjoint roots**: the workspace `.lini/` overlap
//! is the **explorer's** concern to filter out of its tree (so config writes don't churn it), not
//! this crate's — `ConfigWatcher` simply watches whatever roots it is given.
//!
//! ## Pure core vs. effectful thread
//!
//! The debounce/coalesce logic is a **pure**, headless-testable function — [`coalesce`] — that
//! never reads the clock: timestamps are passed *in*, so tests inject a virtual clock and assert
//! the collapse behaviour with no real sleeps. The effectful [`ConfigWatcher`] is a thin wiring
//! shim: it runs `notify` on its **own OS thread**, stamps each raw event with its arrival
//! [`Instant`], feeds the timestamped stream through the same coalescing discipline, and forwards
//! one [`ChangeSignal`] per quiescent burst to the [`ChangeStream`].
//!
//! ## Cancel-on-drop
//!
//! [`ConfigWatcher`] mirrors the `lini-fs` [`WatchStream`] drop semantics: dropping the watcher
//! drops the receiver, which closes the channel; the next `send` on the watcher thread fails and
//! the thread exits cleanly (it also owns the `notify` watcher, which is torn down on thread exit).
//! No UI state is touched here and no syscall runs on the UI thread — the workbench (Task 19) pumps
//! the [`ChangeStream`] exactly like the binary pumps the `fs` `WatchStream` in `start_file_watcher`.
//!
//! The watcher only **signals**; the reload + re-validate + install happens caller-side, off-thread
//! (the syntax `spawn_reparse` / `install_if_current` discipline — this primitive does not reload).
//!
//! [`WatchStream`]: https://docs.rs/lini-fs
//! [`Instant`]: std::time::Instant

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

use crate::ConfigError;

/// The quiet-period debounce window: raw `notify` events that arrive within this window of one
/// another collapse into a **single** [`ChangeSignal`]; a gap larger than the window starts a new
/// signal. 75 ms sits in the editor-standard 50–100 ms band — long enough to absorb the multi-event
/// burst a single logical save produces (write-temp → rename → metadata touch), short enough to feel
/// instant on a live theme/keymap edit.
pub const DEBOUNCE_WINDOW: Duration = Duration::from_millis(75);

// ── Pure signal types ──────────────────────────────────────────────────────────

/// A single coalesced "config changed" notification emitted per quiescent burst (D8).
///
/// The signal is intentionally **opaque** — it carries no path or kind. A config reload re-reads
/// *all* layers anyway, so the workbench only needs to know *that* something changed, not what; this
/// keeps the primitive trivially correct and the debounce window the only tunable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeSignal;

// ── Pure debounce/coalesce core (headless, clock-injected) ──────────────────────

/// A timestamp source for [`coalesce`].
///
/// Abstracting the clock lets the pure core run against a **virtual** clock in tests (so a burst
/// "within the window" needs no real sleep) while the effectful [`ConfigWatcher`] stamps events
/// with the real [`Instant::now`].
pub trait Timestamp: Copy {
    /// The non-negative elapsed time from `earlier` (an earlier timestamp) to `self`.
    ///
    /// Implementations must be monotonic-safe: if `self` is somehow *before* `earlier` (clock
    /// quirk), return [`Duration::ZERO`] rather than panicking.
    fn since(self, earlier: Self) -> Duration;
}

impl Timestamp for Instant {
    fn since(self, earlier: Self) -> Duration {
        self.saturating_duration_since(earlier)
    }
}

/// A virtual clock value (milliseconds since an arbitrary origin) for headless tests.
///
/// Implements [`Timestamp`] so the same [`coalesce`] core that production drives with [`Instant`]
/// can be driven deterministically with hand-rolled timestamps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct VirtualMillis(pub u64);

impl Timestamp for VirtualMillis {
    fn since(self, earlier: Self) -> Duration {
        Duration::from_millis(self.0.saturating_sub(earlier.0))
    }
}

/// Collapse a time-ordered stream of raw events into one [`ChangeSignal`] per quiescent burst.
///
/// Two consecutive events belong to the same burst when the gap between their timestamps is
/// `<= window`; a gap **strictly greater** than `window` ends the current burst and starts a new
/// one. Each burst yields exactly one signal. An empty stream yields no signals; a single event
/// yields exactly one.
///
/// This function is **pure**: it never reads the clock. Timestamps are supplied by the caller via
/// the generic [`Timestamp`] `T`, so tests can inject a [`VirtualMillis`] clock and model debounce
/// behaviour with no real sleeps. The associated event payload `E` is ignored for signalling (a
/// reload re-reads every layer regardless of which path fired) but is accepted so callers can pass
/// their native event type through unchanged.
///
/// The input is assumed **non-decreasing** in timestamp (the order `notify` delivers events on a
/// single thread). Out-of-order input degrades gracefully — [`Timestamp::since`] saturates at zero,
/// so an out-of-order event is simply folded into the current burst rather than panicking.
pub fn coalesce<T, E, I>(events: I, window: Duration) -> Vec<ChangeSignal>
where
    T: Timestamp,
    I: IntoIterator<Item = (T, E)>,
{
    let mut signals = Vec::new();
    let mut last: Option<T> = None;

    for (ts, _event) in events {
        match last {
            // First event in a fresh burst, or a gap larger than the window: open a new burst.
            None => signals.push(ChangeSignal),
            Some(prev) if ts.since(prev) > window => signals.push(ChangeSignal),
            // Within the window of the previous event: same burst, no new signal.
            Some(_) => {}
        }
        last = Some(ts);
    }

    signals
}

// ── Change stream (cancel-on-drop consumer) ─────────────────────────────────────

/// A cancel-on-drop receiver of [`ChangeSignal`]s from a [`ConfigWatcher`].
///
/// The consumer side of an `mpsc` channel, shaped exactly like `lini-fs`'s `WatchStream` so the
/// workbench pumps it identically. Dropping the [`ConfigWatcher`] (which owns the [`Sender`] and the
/// `notify` watcher) closes the channel; [`recv`](Self::recv) then returns `None`, signalling
/// shutdown to the pump.
pub struct ChangeStream {
    rx: Receiver<ChangeSignal>,
}

impl ChangeStream {
    /// Block until the next [`ChangeSignal`] arrives, returning `None` once the [`ConfigWatcher`]
    /// has been dropped (the watcher thread has shut down).
    pub fn recv(&self) -> Option<ChangeSignal> {
        self.rx.recv().ok()
    }

    /// Non-blocking receive: `Some(signal)` if one is ready, `None` otherwise.
    pub fn try_recv(&self) -> Option<ChangeSignal> {
        self.rx.try_recv().ok()
    }

    /// Blocking receive with a timeout: `Some(signal)` if one arrives within `timeout`, else `None`
    /// (timeout elapsed or the watcher was dropped).
    pub fn recv_timeout(&self, timeout: Duration) -> Option<ChangeSignal> {
        self.rx.recv_timeout(timeout).ok()
    }
}

impl std::fmt::Debug for ChangeStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChangeStream").finish_non_exhaustive()
    }
}

// ── Effectful watcher (own OS thread, cancel-on-drop) ───────────────────────────

/// A `notify`-backed, debounced hot-reload watcher over the config locations (spec D8).
///
/// Construct with [`ConfigWatcher::watch`], passing the config roots (the user dir and/or the
/// workspace `.lini/`). The returned watcher owns a `notify` watcher and a background OS thread that
/// debounces raw fs events ([`DEBOUNCE_WINDOW`]) into a single [`ChangeSignal`] per quiescent burst,
/// forwarded over the paired [`ChangeStream`]. Dropping the `ConfigWatcher` stops the thread
/// (cancel-on-drop): the `notify` watcher is torn down and the channel closes.
///
/// A `notify` setup failure (e.g. watching a nonexistent path) returns [`ConfigError::Watch`] —
/// never a panic.
pub struct ConfigWatcher {
    /// Held to keep the `notify` watcher alive for the watcher's lifetime; dropped on
    /// `ConfigWatcher` drop, which tears the OS watch down.
    _watcher: Box<dyn notify::Watcher + Send>,
}

impl ConfigWatcher {
    /// Start watching `paths` for changes, returning the watcher and a [`ChangeStream`] of debounced
    /// signals.
    ///
    /// Each path in `paths` is watched **non-recursively at the directory granularity** that
    /// `notify` reports; the config dirs are flat (a handful of TOML files), so recursive watching is
    /// unnecessary and would risk overlapping the workspace tree. Raw events are stamped with their
    /// arrival [`Instant`] and fed through the same [`coalesce`] discipline the pure tests model.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Watch`] if the `notify` watcher cannot be constructed or cannot watch
    /// one of `paths` (e.g. the path does not exist). No path is partially watched: the watcher is
    /// only returned once **every** path is registered.
    pub fn watch(paths: &[PathBuf]) -> Result<(Self, ChangeStream), ConfigError> {
        use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};

        let (signal_tx, signal_rx) = mpsc::channel::<ChangeSignal>();
        let stream = ChangeStream { rx: signal_rx };

        // Raw notify events cross from notify's internal thread to our debounce thread here.
        let (raw_tx, raw_rx) = mpsc::channel::<notify::Result<notify::Event>>();

        let mut watcher = RecommendedWatcher::new(
            move |res| {
                // The receiver lives on the debounce thread; a send error means we are shutting
                // down, in which case dropping the event is correct.
                let _ = raw_tx.send(res);
            },
            Config::default(),
        )
        .map_err(|e| ConfigError::Watch {
            path: paths.first().cloned().unwrap_or_default(),
            message: format!("notify init error: {e}"),
        })?;

        for path in paths {
            watcher
                .watch(path, RecursiveMode::NonRecursive)
                .map_err(|e| ConfigError::Watch {
                    path: path.clone(),
                    message: format!("notify watch error: {e}"),
                })?;
        }

        // The debounce thread: block for a raw event, stamp it, then drain the in-window burst and
        // emit one signal per burst. Blocking on `recv` means an idle app does zero polling wakeups.
        std::thread::spawn(move || debounce_loop(raw_rx, signal_tx, DEBOUNCE_WINDOW));

        Ok((
            ConfigWatcher {
                _watcher: Box::new(watcher),
            },
            stream,
        ))
    }
}

impl std::fmt::Debug for ConfigWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigWatcher").finish_non_exhaustive()
    }
}

/// The watcher thread's body: turn a blocking stream of raw `notify` events into one debounced
/// [`ChangeSignal`] per quiescent burst.
///
/// Discipline mirrors the pure [`coalesce`] core, made effectful: block for the first event of a
/// burst, then keep draining (with a `recv_timeout(window)`) until a `window`-sized gap of silence
/// passes; emit one signal and loop. A raw `recv` error or a closed signal channel (the
/// [`ChangeStream`] was dropped → the [`ConfigWatcher`] was dropped) ends the loop and the thread.
fn debounce_loop(
    raw_rx: Receiver<notify::Result<notify::Event>>,
    signal_tx: Sender<ChangeSignal>,
    window: Duration,
) {
    // Block until the next burst begins. `recv` returns `Err` once the watcher (and thus the raw
    // sender) is dropped, which ends the thread.
    while raw_rx.recv().is_ok() {
        // A burst has started. Keep absorbing events until the line goes quiet for `window`.
        let mut deadline = Instant::now() + window;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match raw_rx.recv_timeout(remaining) {
                // Another event landed inside the window → extend the quiet-period deadline.
                Ok(_) => deadline = Instant::now() + window,
                // The window elapsed in silence → the burst is complete.
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                // The raw sender was dropped → shut the thread down.
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        // Emit exactly one signal for the burst. A send error means the `ChangeStream` was dropped
        // (the consumer/watcher is going away) → stop.
        if signal_tx.send(ChangeSignal).is_err() {
            return;
        }
    }
}

/// Watch only the config locations that currently exist among `paths`.
///
/// A convenience over [`ConfigWatcher::watch`] for the common boot case where the workspace may have
/// no `.lini/` dir yet (so watching it would error): missing paths are silently skipped. Returns
/// `Ok(None)` when **no** path exists (nothing to watch — not an error). A `notify` failure on a
/// path that *does* exist still surfaces as [`ConfigError::Watch`].
pub fn watch_existing(
    paths: &[PathBuf],
) -> Result<Option<(ConfigWatcher, ChangeStream)>, ConfigError> {
    let existing: Vec<PathBuf> = paths.iter().filter(|p| path_exists(p)).cloned().collect();
    if existing.is_empty() {
        return Ok(None);
    }
    ConfigWatcher::watch(&existing).map(Some)
}

/// Whether `path` currently exists on disk.
///
/// Isolated so the `std::fs` touch is a single, named call (the crate is otherwise headless; this is
/// the same kind of thin bootstrap read `load_from_dirs` performs).
fn path_exists(path: &Path) -> bool {
    path.exists()
}

// ── Tests ───────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    // A trivial event payload for the pure-core tests; `coalesce` ignores it.
    type Ev = ();

    fn vm(ms: u64) -> VirtualMillis {
        VirtualMillis(ms)
    }

    // ── Pure coalesce core (virtual clock — no real sleeps) ───────────────────────

    #[test]
    fn empty_stream_produces_no_signal() {
        let events: Vec<(VirtualMillis, Ev)> = Vec::new();
        assert_eq!(coalesce(events, DEBOUNCE_WINDOW), Vec::new());
    }

    #[test]
    fn single_event_produces_one_signal() {
        let events = vec![(vm(0), ())];
        assert_eq!(coalesce(events, DEBOUNCE_WINDOW), vec![ChangeSignal]);
    }

    #[test]
    fn burst_within_window_collapses_to_one_signal() {
        // Five events, each within 75 ms of the previous → one burst → one signal.
        let events = vec![
            (vm(0), ()),
            (vm(10), ()),
            (vm(40), ()),
            (vm(100), ()), // 60 ms after the previous (40) — still <= 75
            (vm(170), ()), // 70 ms after the previous (100) — still <= 75
        ];
        assert_eq!(coalesce(events, DEBOUNCE_WINDOW), vec![ChangeSignal]);
    }

    #[test]
    fn gap_greater_than_window_starts_new_signal() {
        // Two events 200 ms apart (gap > 75) → two distinct signals.
        let events = vec![(vm(0), ()), (vm(200), ())];
        assert_eq!(
            coalesce(events, DEBOUNCE_WINDOW),
            vec![ChangeSignal, ChangeSignal]
        );
    }

    #[test]
    fn exact_window_boundary_is_same_burst() {
        // A gap of exactly `window` is `<= window` → same burst (one signal).
        let events = vec![(vm(0), ()), (vm(75), ())];
        assert_eq!(coalesce(events, DEBOUNCE_WINDOW), vec![ChangeSignal]);
    }

    #[test]
    fn one_over_window_boundary_is_new_burst() {
        // A gap of `window + 1` is `> window` → a new burst (two signals).
        let events = vec![(vm(0), ()), (vm(76), ())];
        assert_eq!(
            coalesce(events, DEBOUNCE_WINDOW),
            vec![ChangeSignal, ChangeSignal]
        );
    }

    #[test]
    fn three_bursts_separated_by_gaps() {
        // Burst A: 0,20,40 | gap | Burst B: 200,210 | gap | Burst C: 500
        let events = vec![
            (vm(0), ()),
            (vm(20), ()),
            (vm(40), ()),
            (vm(200), ()),
            (vm(210), ()),
            (vm(500), ()),
        ];
        assert_eq!(
            coalesce(events, DEBOUNCE_WINDOW),
            vec![ChangeSignal, ChangeSignal, ChangeSignal]
        );
    }

    #[test]
    fn out_of_order_timestamp_folds_into_current_burst_no_panic() {
        // An earlier-than-previous timestamp saturates to a zero gap → same burst, never panics.
        let events = vec![(vm(100), ()), (vm(50), ())];
        assert_eq!(coalesce(events, DEBOUNCE_WINDOW), vec![ChangeSignal]);
    }

    #[test]
    fn zero_window_makes_every_distinct_timestamp_its_own_signal() {
        // With a zero window, any positive gap starts a new burst; equal timestamps coalesce.
        let events = vec![(vm(0), ()), (vm(0), ()), (vm(1), ())];
        assert_eq!(
            coalesce(events, Duration::ZERO),
            vec![ChangeSignal, ChangeSignal]
        );
    }

    #[test]
    fn instant_timestamp_impl_saturates_on_reverse_order() {
        // `Instant::since` must saturate (no panic) when `self` precedes `earlier`.
        let later = Instant::now();
        let earlier = later + Duration::from_millis(5);
        assert_eq!(later.since(earlier), Duration::ZERO);
    }

    // ── Signal-count proptest over a virtual clock ────────────────────────────────

    use proptest::prelude::*;

    proptest! {
        /// The number of signals equals the number of gaps strictly greater than `window`, plus one
        /// (for any non-empty stream). This is the independent oracle for `coalesce`.
        #[test]
        fn signal_count_equals_large_gap_count_plus_one(
            gaps in proptest::collection::vec(0u64..400, 0..40usize),
        ) {
            let window = DEBOUNCE_WINDOW;

            // Build absolute timestamps from successive gaps.
            let mut ts = Vec::with_capacity(gaps.len() + 1);
            let mut acc = 0u64;
            ts.push(vm(acc));
            for g in &gaps {
                acc += *g;
                ts.push(vm(acc));
            }
            let events: Vec<(VirtualMillis, Ev)> = ts.iter().map(|t| (*t, ())).collect();

            // Oracle: one signal to open the (non-empty) stream, plus one per gap > window.
            let large_gaps = gaps.iter().filter(|g| **g > window.as_millis() as u64).count();
            let expected = 1 + large_gaps; // events is always non-empty (>= 1 element)

            prop_assert_eq!(coalesce(events, window).len(), expected);
        }

        /// An empty stream always yields zero signals, for any window.
        #[test]
        fn empty_is_always_zero(window_ms in 0u64..1000) {
            let events: Vec<(VirtualMillis, Ev)> = Vec::new();
            prop_assert!(coalesce(events, Duration::from_millis(window_ms)).is_empty());
        }
    }

    // ── Effectful integration (real temp dir + a short, gated sleep) ──────────────

    /// A real write under a watched dir produces at least one debounced signal, and dropping the
    /// watcher stops the thread (the stream then returns `None`).
    ///
    /// Gated behind a generous timeout so it cannot hang CI; `notify` delivery is platform-dependent
    /// so we assert "at least one signal within the timeout", not an exact count.
    #[test]
    fn real_write_produces_signal_and_drop_stops_watcher() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();

        let (watcher, stream) = ConfigWatcher::watch(std::slice::from_ref(&dir)).unwrap();

        // Let the watcher initialize before mutating.
        std::thread::sleep(Duration::from_millis(150));

        std::fs::write(dir.join("config.toml"), b"active_theme = \"light\"\n").unwrap();

        // A debounced signal should arrive well within this generous window.
        let got = stream.recv_timeout(Duration::from_secs(5));
        assert!(
            got.is_some(),
            "expected at least one debounced change signal"
        );

        // Cancel-on-drop: dropping the watcher must stop the thread; the stream then drains to None.
        drop(watcher);
        // Any already-queued signals drain first; eventually `recv` returns None (sender dropped).
        // `Some` = a straggler from the burst (keep draining); `None` = sender dropped → watcher
        // stopped, so the loop ends.
        while stream.recv_timeout(Duration::from_secs(2)).is_some() {}
    }

    #[test]
    fn watch_nonexistent_path_returns_typed_error_not_panic() {
        let ghost = PathBuf::from("/tmp/__lini_config_watch_ghost_xyzzy__/");
        let err = ConfigWatcher::watch(&[ghost]).unwrap_err();
        assert!(
            matches!(err, ConfigError::Watch { .. }),
            "expected ConfigError::Watch, got {err:?}"
        );
    }

    /// Exercise the `ChangeStream` receive API deterministically (no `notify`, no real timing) by
    /// driving the underlying channel directly, plus the `Debug` impls.
    #[test]
    fn change_stream_recv_api_and_debug() {
        let (tx, rx) = mpsc::channel::<ChangeSignal>();
        let stream = ChangeStream { rx };

        // Nothing queued yet.
        assert_eq!(stream.try_recv(), None);

        tx.send(ChangeSignal).unwrap();
        assert_eq!(stream.recv(), Some(ChangeSignal));

        tx.send(ChangeSignal).unwrap();
        assert_eq!(
            stream.recv_timeout(Duration::from_millis(50)),
            Some(ChangeSignal)
        );

        // Sender dropped → all receives report shutdown.
        drop(tx);
        assert_eq!(stream.recv(), None);
        assert_eq!(stream.try_recv(), None);
        assert_eq!(stream.recv_timeout(Duration::from_millis(10)), None);

        // `Debug` impls render their type name (finish_non_exhaustive).
        assert!(format!("{stream:?}").contains("ChangeStream"));
    }

    #[test]
    fn config_watcher_is_debug() {
        let tmp = tempfile::tempdir().unwrap();
        let (watcher, _stream) = ConfigWatcher::watch(&[tmp.path().to_path_buf()]).unwrap();
        assert!(format!("{watcher:?}").contains("ConfigWatcher"));
    }

    #[test]
    fn watch_existing_returns_none_when_no_path_exists() {
        let ghost = PathBuf::from("/tmp/__lini_config_watch_existing_ghost_xyzzy__/");
        let result = watch_existing(&[ghost]).unwrap();
        assert!(result.is_none(), "no existing path → nothing to watch");
    }

    #[test]
    fn watch_existing_skips_missing_but_watches_present() {
        let tmp = tempfile::tempdir().unwrap();
        let present = tmp.path().to_path_buf();
        let ghost = PathBuf::from("/tmp/__lini_config_we_ghost_xyzzy__/");

        let result = watch_existing(&[ghost, present]).unwrap();
        assert!(
            result.is_some(),
            "a present path among missing ones must still be watched"
        );
    }
}

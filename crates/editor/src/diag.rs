//! Minimal in-house logging facade (R4).
//!
//! View-layer code calls [`error`] for every non-fatal diagnostic.
//! In production builds this writes to stderr with a uniform `[lini]` prefix.
//! In test builds the message is pushed to a thread-local sink so tests can
//! assert exact diagnostics without observing stderr.
//!
//! Library crates (`config`, `fs`, …) do **not** depend on this module — they
//! surface typed warnings/errors to their callers.

/// Record a non-fatal diagnostic from view-layer code.
///
/// `context` is a short tag identifying the call site (e.g. `"edit"`).
/// `err` is the error value printed via its [`Display`](core::fmt::Display) impl.
#[cfg(not(test))]
pub fn error(context: &str, err: &dyn core::fmt::Display) {
    eprintln!("[lini] {context}: {err}");
}

#[cfg(test)]
/// Record a non-fatal diagnostic from view-layer code (test build: captured in thread-local sink).
pub fn error(context: &str, err: &dyn core::fmt::Display) {
    let msg = format!("[lini] {context}: {err}");
    SINK.with(|s| s.borrow_mut().push(msg));
}

/// Drain and return all messages recorded since the last [`taken_logs`] call.
/// Only available in test builds.
#[cfg(test)]
pub fn taken_logs() -> Vec<String> {
    SINK.with(|s| {
        let mut guard = s.borrow_mut();
        let out = guard.clone();
        guard.clear();
        out
    })
}

#[cfg(test)]
thread_local! {
    static SINK: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_is_captured_in_tests() {
        let _ = taken_logs(); // drain any prior state
        let e = std::io::Error::other("disk full");
        error("save", &e);
        let logs = taken_logs();
        assert_eq!(logs, vec!["[lini] save: disk full"]);
    }

    #[test]
    fn taken_logs_drains_the_sink() {
        let _ = taken_logs();
        error("a", &"first");
        error("b", &"second");
        let first_drain = taken_logs();
        let second_drain = taken_logs();
        assert_eq!(first_drain.len(), 2);
        assert!(second_drain.is_empty(), "sink must be empty after drain");
    }
}

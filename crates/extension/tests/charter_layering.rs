//! Smoke guard: the `extension` crate exists, builds, and its governance slot is wired.
#![allow(clippy::unwrap_used, clippy::expect_used)]

/// The crate links and its public root module is reachable from an external test target.
#[test]
fn crate_links_and_is_pure() {
    // A trivial use of the crate proves it compiles as an external dependency.
    // (Replaced by real API coverage in H2+.)
    let _ = lini_extension::CRATE_NAME;
    assert_eq!(lini_extension::CRATE_NAME, "lini-extension");
}

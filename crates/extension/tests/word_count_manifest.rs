//! The `word-count` fixture's `manifest.json` parses through the host's `Manifest` and derives the
//! exact capability grant the dogfood relies on: `editor:read` GRANTED, `fs:write` DENIED. This is
//! the static half of DoD §4 (the runtime denial is asserted in `host_integration.rs`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use lini_extension::capability::Capability;
use lini_extension::manifest::Manifest;

/// Read the shipped fixture manifest. `CARGO_MANIFEST_DIR` for `lini-extension` is
/// `crates/extension`, so `../../extensions/...` reaches the repo-root `extensions/` tree.
fn fixture_manifest() -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../extensions/word-count/manifest.json"
    );
    std::fs::read_to_string(path).expect("word-count manifest.json must exist")
}

#[test]
fn word_count_manifest_parses_with_no_warnings() {
    let (manifest, warnings) =
        Manifest::parse(&fixture_manifest()).expect("a valid fixture manifest must parse");
    assert_eq!(manifest.id, "word-count");
    assert!(
        warnings.is_empty(),
        "the shipped fixture manifest must be warning-clean: {warnings:?}"
    );
}

#[test]
fn word_count_activates_on_markdown_and_contributes_a_status_item() {
    let (manifest, _) =
        Manifest::parse(&fixture_manifest()).expect("a valid fixture manifest must parse");
    assert!(
        manifest.activates_on_language("markdown"),
        "fixture must declare onLanguage:markdown"
    );
    assert!(
        manifest
            .contributes
            .status_bar_items
            .iter()
            .any(|i| i.id == "word-count.count"),
        "fixture must contribute the word-count.count status-bar item"
    );
}

#[test]
fn word_count_grants_editor_read_but_not_fs_write() {
    let (manifest, _) =
        Manifest::parse(&fixture_manifest()).expect("a valid fixture manifest must parse");
    let grants = manifest.grant_set();
    assert!(
        grants.allows(&Capability::EditorRead),
        "fixture must be granted editor:read"
    );
    assert!(
        !grants.allows(&Capability::FsWrite),
        "fixture must NOT be granted fs:write (default-deny proof)"
    );
}

//! Shared harness for the wasmtime host integration tests. Locates the built `word-count`
//! component, wires a headless host (in-memory fake editor + status bar), and drives activation.
//! No GPUI — `lini-extension` is L3/GPU-free; the host runs on a plain async block (`pollster`).
//!
//! Self-skipping: [`word_count_component`] returns `None` when the fixture `.wasm` is absent, so
//! `cargo test --workspace` stays GREEN on a machine that has not run `cargo xtask build-fixtures`.
//! CI builds the fixture first, so the round-trip actually runs there (and locally, once built).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lini_extension::capability::GrantSet;
use lini_extension::host::{ExtensionHost, HostEdit, HostEditor, HostRange, HostStatusBar};
use lini_extension::manifest::Manifest;

/// Absolute path to the component the fixture build produces, or `None` if it is absent.
///
/// Returning `None` (instead of panicking) lets each test self-skip with a hint when the `.wasm`
/// has not been built, keeping `cargo test --workspace` green pre-`build-fixtures`.
pub fn word_count_component() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../extensions/word-count/target/wasm32-wasip2/release/word_count.wasm");
    p.exists().then_some(p)
}

/// Absolute path to the adversarial `spin-and-grow` limits component, or `None` if it is absent.
///
/// Same self-skip contract as [`word_count_component`]: returning `None` lets the limits tests
/// early-return when the `.wasm` has not been built (`cargo xtask build-fixtures`).
pub fn spin_and_grow_component() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../extensions/spin-and-grow/target/wasm32-wasip2/release/spin_and_grow.wasm");
    p.exists().then_some(p)
}

/// A no-capability host (empty grant set) for the adversarial fixture: the deterministic sandbox
/// limits (epoch deadline + memory cap) are enforced regardless of capabilities, so an unprivileged
/// guest must still be bounded.
pub fn bare_host() -> ExtensionHost {
    ExtensionHost::builder()
        .grants(GrantSet::default())
        .editor(Arc::new(FakeEditor::default()))
        .status_bar(Arc::new(FakeStatusBar::default()))
        .build()
        .expect("bare host builds")
}

/// The fixture's manifest-derived grant set (editor:read, no fs).
pub fn word_count_grants() -> GrantSet {
    let manifest_src = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extensions/word-count/manifest.json"),
    )
    .unwrap();
    let (manifest, _warnings) = Manifest::parse(&manifest_src).expect("valid manifest");
    manifest.grant_set()
}

/// An in-memory editor the guest reads through `read-text`.
#[derive(Clone, Default)]
pub struct FakeEditor {
    /// The active-buffer text, mutable so `on_change` tests can swap it between calls.
    pub text: Arc<Mutex<String>>,
}
impl FakeEditor {
    /// Construct a fake editor whose buffer is `text`.
    pub fn with(text: &str) -> Self {
        Self {
            text: Arc::new(Mutex::new(text.to_string())),
        }
    }
}
impl HostEditor for FakeEditor {
    fn read_text(&self) -> String {
        self.text.lock().unwrap().clone()
    }
    fn read_selection(&self) -> HostRange {
        HostRange { start: 0, end: 0 }
    }
    fn apply_edit(&self, _edits: Vec<HostEdit>) -> Result<(), String> {
        Ok(())
    }
    fn add_decoration(&self, _r: HostRange, _kind: String) {}
}

/// Captures the last `set-status-item` call the guest makes through the host.
#[derive(Clone, Default)]
pub struct FakeStatusBar {
    /// The `(id, text)` of the most recent `set-status-item` call, if any.
    pub last: Arc<Mutex<Option<(String, String)>>>,
}
impl HostStatusBar for FakeStatusBar {
    fn set_item(&self, id: &str, text: &str) {
        *self.last.lock().unwrap() = Some((id.to_string(), text.to_string()));
    }
}

/// Build a host bound to the fixture's grants + the given editor/status-bar.
pub fn host(editor: FakeEditor, status: FakeStatusBar) -> ExtensionHost {
    ExtensionHost::builder()
        .grants(word_count_grants())
        .editor(Arc::new(editor))
        .status_bar(Arc::new(status))
        .build()
        .expect("host builds")
}

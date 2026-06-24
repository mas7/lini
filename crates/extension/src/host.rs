//! The narrow read-only host **service traits** + the hardened wasmtime sandbox core.
//!
//! Defines the `HostEditor`/`HostWorkspace`/`HostStatusBar`/`HostNotify` service traits that
//! `workbench` implements over the live `Document`/`Workspace`, plus the capability-gated
//! [`HostState`] whose `guarded_*` methods enforce the default-deny [`GrantSet`] BEFORE any host
//! resource is touched, plus the hardened wasmtime [`Engine`](wasmtime::Engine) (epoch-interruption +
//! async + component-model). This crate never owns the live editor — it reaches it only through
//! these traits, so it never links `gpui`.
//!
//! GPU-free: the service traits are implemented in `workbench` over the live `Document`/`Workspace`;
//! this crate only sees the trait objects. The capability/limit *decisions* are unit-tested here
//! with a fake editor (no wasm); the thin wasmtime glue that wires these gates to the generated
//! component imports (the `bindgen!` linker + a wasm round-trip) is the **X integration task**
//! (`tests/host_integration.rs`), where it can actually be exercised and covered.

use std::sync::Arc;

use wasmtime::{Config, Engine, ResourceLimiter, StoreLimits, StoreLimitsBuilder};

use crate::capability::{Capability, GrantSet};
use crate::error::{CapabilityDenied, HostError};
use crate::limits::StoreLimitsSpec;

/// A byte-offset range in the active buffer (mirrors `lini.wit` `record range`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostRange {
    /// Start byte offset.
    pub start: u32,
    /// End byte offset.
    pub end: u32,
}

/// One edit applied as part of a single transaction (mirrors `lini.wit` `record edit`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostEdit {
    /// The range to replace.
    pub range: HostRange,
    /// The replacement text.
    pub text: String,
}

/// Log/notify severity (mirrors `lini.wit` `enum level`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostLevel {
    /// Debug-level diagnostics.
    Debug,
    /// Informational messages.
    Info,
    /// Warnings (recoverable, but worth surfacing).
    Warn,
    /// Errors (a failure the user should see).
    Error,
}

/// Read-only-plus-mediated editor seam. Implemented in `workbench` over the live `Document`; the
/// only write path is [`apply_edit`](HostEditor::apply_edit), landing as ONE `text` transaction
/// through the undo/anchor machinery (spec §3.3). Defined here so `extension` stays GPU-free.
pub trait HostEditor: Send + Sync {
    /// The full active-buffer text.
    fn read_text(&self) -> String;
    /// The active selection as a byte range.
    fn read_selection(&self) -> HostRange;
    /// Apply edits as one transaction; `Err(message)` on a rejected edit (no panic).
    fn apply_edit(&self, edits: Vec<HostEdit>) -> Result<(), String>;
    /// Add a decoration over a range (mediated; never raw view access).
    fn add_decoration(&self, range: HostRange, kind: String);
}

/// Read-only workspace seam (file reads + watch registration). Implemented in `workbench`.
pub trait HostWorkspace: Send + Sync {
    /// Read a workspace file's bytes; `Err(message)` maps to the WIT `io-error` variant.
    fn read_file(&self, path: &str) -> Result<Vec<u8>, String>;
    /// Register interest in changes to `path` (the `watch` import; v1 best-effort).
    fn watch(&self, path: &str);
}

/// Status-bar contribution seam (`set-status-item`). Implemented in `workbench`.
pub trait HostStatusBar: Send + Sync {
    /// Set the text of a contributed status-bar item.
    fn set_item(&self, id: &str, text: &str);
}

/// Notification seam (`notify`). Implemented in `workbench`.
pub trait HostNotify: Send + Sync {
    /// Surface a notification at the given level.
    fn notify(&self, level: HostLevel, message: &str);
}

/// The per-instance store data: the granted capabilities, the wasmtime memory limiter (for the
/// [`ResourceLimiter`] hook), and the live editor service-trait object. wasmtime host-import shims
/// read `self`, consult the [`GrantSet`], then delegate to the trait. `editor` is the only seam the
/// headless tests exercise; the other seams (`workspace`/`status-bar`/`notify`) are wired the same
/// way and covered by the integration test (workstream X).
pub struct HostState {
    /// The default-deny capabilities granted to this instance.
    grants: GrantSet,
    /// The wasmtime memory limiter, built from the default [`StoreLimitsSpec`]; exposed via
    /// [`limiter`](HostState::limiter) so an over-cap `memory.grow` traps (spec §3.4).
    store_limits: StoreLimits,
    /// The editor seam this instance drives; gated reads/writes delegate here after the grant check.
    editor: Arc<dyn HostEditor>,
}

impl HostState {
    /// Build host state from a grant set + an editor seam, with the default sandbox limits.
    pub fn new(grants: GrantSet, editor: Arc<dyn HostEditor>) -> Self {
        let spec = StoreLimitsSpec::default();
        let store_limits = StoreLimitsBuilder::new()
            .memory_size(spec.max_memory_bytes)
            .build();
        HostState {
            grants,
            store_limits,
            editor,
        }
    }

    /// Gated `read-text` host import: deny unless `editor:read` was granted.
    pub fn guarded_read_text(&self) -> Result<String, CapabilityDenied> {
        self.grants.check("read-text", &Capability::EditorRead)?;
        Ok(self.editor.read_text())
    }

    /// Gated `read-selection` host import: deny unless `editor:read` was granted.
    pub fn guarded_read_selection(&self) -> Result<HostRange, CapabilityDenied> {
        self.grants
            .check("read-selection", &Capability::EditorRead)?;
        Ok(self.editor.read_selection())
    }

    /// Gated `apply-edit` host import: deny unless `editor:write` was granted; an editor-rejected
    /// edit surfaces as `Ok(Err(message))` (the WIT `result<_, string>` error arm).
    #[allow(clippy::type_complexity)]
    pub fn guarded_apply_edit(
        &self,
        edits: Vec<HostEdit>,
    ) -> Result<Result<(), String>, CapabilityDenied> {
        self.grants.check("apply-edit", &Capability::EditorWrite)?;
        Ok(self.editor.apply_edit(edits))
    }

    /// Gated `read-file` host import: deny unless a granted `fs:read` glob covers `path`. Delegates
    /// to [`GrantSet::check_fs_read`], which already returns the correctly-shaped denial.
    ///
    /// `path` is assumed host-canonicalized + traversal-free: the host MUST canonicalize and reject
    /// `..` before calling (the glob matcher is a shape check, not a path-safety boundary).
    pub fn guarded_read_file(&self, path: &str) -> Result<(), CapabilityDenied> {
        self.grants.check_fs_read("read-file", path)
    }

    /// The limiter hook wired via `Store::limiter` (spec §3.4 — an over-cap `memory.grow` traps).
    pub fn limiter(&mut self) -> &mut dyn ResourceLimiter {
        &mut self.store_limits
    }
}

/// Build the hardened wasmtime [`Engine`](wasmtime::Engine): epoch-interruption ON (the limit timer
/// bumps the epoch, so a spinning guest is interrupted within the activation deadline) and
/// component-model ON. Async host calls run on the background executor (spec §3.4) — in wasmtime
/// 46.0.0 the async runtime is enabled by the crate's `async` feature (the old `Config::async_support`
/// toggle is a no-op), so no config call is needed here. A failure to accept the config surfaces as
/// [`HostError::Instantiate`], never a panic.
pub fn build_engine() -> Result<Engine, HostError> {
    let mut config = Config::new();
    config.epoch_interruption(true);
    config.wasm_component_model(true);
    Engine::new(&config).map_err(|e| HostError::Instantiate {
        message: e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::capability::{Capability, GrantSet};
    use std::sync::{Arc, Mutex};

    /// A fake editor capturing applied edits, so host-call gating is tested with NO wasm.
    #[derive(Default)]
    struct FakeEditor {
        text: String,
        applied: Arc<Mutex<Vec<HostEdit>>>,
    }
    impl HostEditor for FakeEditor {
        fn read_text(&self) -> String {
            self.text.clone()
        }
        fn read_selection(&self) -> HostRange {
            HostRange { start: 0, end: 0 }
        }
        fn apply_edit(&self, edits: Vec<HostEdit>) -> Result<(), String> {
            self.applied.lock().expect("lock").extend(edits);
            Ok(())
        }
        fn add_decoration(&self, _r: HostRange, _kind: String) {}
    }

    /// A fake editor that rejects every edit, to exercise the `Ok(Err(_))` error arm.
    struct RejectingEditor;
    impl HostEditor for RejectingEditor {
        fn read_text(&self) -> String {
            String::new()
        }
        fn read_selection(&self) -> HostRange {
            HostRange { start: 1, end: 4 }
        }
        fn apply_edit(&self, _edits: Vec<HostEdit>) -> Result<(), String> {
            Err("rejected".into())
        }
        fn add_decoration(&self, _r: HostRange, _kind: String) {}
    }

    fn host_state(grants: GrantSet) -> HostState {
        HostState::new(
            grants,
            Arc::new(FakeEditor {
                text: "hello world".into(),
                ..Default::default()
            }),
        )
    }

    #[test]
    fn read_text_passes_through_when_editor_read_granted() {
        let state = host_state(GrantSet::from_manifest(
            "test-ext",
            &[Capability::EditorRead],
        ));
        assert_eq!(state.guarded_read_text().expect("granted"), "hello world");
    }

    #[test]
    fn read_text_is_denied_without_editor_read() {
        let state = host_state(GrantSet::default());
        let err = state.guarded_read_text().expect_err("default-deny");
        assert_eq!(err.capability, "editor:read");
        assert_eq!(err.import, "read-text");
    }

    #[test]
    fn read_selection_passes_through_when_editor_read_granted() {
        let state = HostState::new(
            GrantSet::from_manifest("test-ext", &[Capability::EditorRead]),
            Arc::new(RejectingEditor),
        );
        assert_eq!(
            state.guarded_read_selection().expect("granted"),
            HostRange { start: 1, end: 4 }
        );
    }

    #[test]
    fn read_selection_is_denied_without_editor_read() {
        let state = host_state(GrantSet::default());
        let err = state.guarded_read_selection().expect_err("default-deny");
        assert_eq!(err.capability, "editor:read");
        assert_eq!(err.import, "read-selection");
    }

    #[test]
    fn apply_edit_passes_through_when_editor_write_granted() {
        let applied = Arc::new(Mutex::new(Vec::new()));
        let editor = FakeEditor {
            text: "x".into(),
            applied: Arc::clone(&applied),
        };
        let state = HostState::new(
            GrantSet::from_manifest("test-ext", &[Capability::EditorWrite]),
            Arc::new(editor),
        );
        let edit = HostEdit {
            range: HostRange { start: 0, end: 0 },
            text: "y".into(),
        };
        state
            .guarded_apply_edit(vec![edit.clone()])
            .expect("granted")
            .expect("editor accepts");
        assert_eq!(applied.lock().expect("lock").as_slice(), &[edit]);
    }

    #[test]
    fn apply_edit_surfaces_editor_rejection_as_error_arm() {
        let state = HostState::new(
            GrantSet::from_manifest("test-ext", &[Capability::EditorWrite]),
            Arc::new(RejectingEditor),
        );
        let arm = state
            .guarded_apply_edit(vec![HostEdit {
                range: HostRange { start: 0, end: 0 },
                text: "x".into(),
            }])
            .expect("write is granted");
        assert_eq!(arm, Err("rejected".to_string()));
    }

    #[test]
    fn apply_edit_is_denied_without_editor_write() {
        let state = host_state(GrantSet::from_manifest(
            "test-ext",
            &[Capability::EditorRead],
        ));
        let err = state
            .guarded_apply_edit(vec![HostEdit {
                range: HostRange { start: 0, end: 0 },
                text: "x".into(),
            }])
            .expect_err("read does not imply write");
        assert_eq!(err.capability, "editor:write");
        assert_eq!(err.import, "apply-edit");
    }

    #[test]
    fn read_file_passes_through_when_glob_covers_path() {
        let state = HostState::new(
            GrantSet::from_manifest("test-ext", &[Capability::FsRead("**/*.md".into())]),
            Arc::new(FakeEditor::default()),
        );
        assert!(state.guarded_read_file("docs/readme.md").is_ok());
    }

    #[test]
    fn read_file_is_denied_when_path_outside_granted_glob() {
        let state = HostState::new(
            GrantSet::from_manifest("test-ext", &[Capability::FsRead("docs/**".into())]),
            Arc::new(FakeEditor::default()),
        );
        let err = state
            .guarded_read_file("secret.key")
            .expect_err("path outside grant");
        assert_eq!(err.import, "read-file");
        assert!(err.capability.contains("fs:read:secret.key"));
    }

    #[test]
    fn read_file_is_default_deny_with_no_grant() {
        let state = host_state(GrantSet::default());
        assert!(state.guarded_read_file("a.md").is_err());
    }

    #[test]
    fn limiter_exposes_the_memory_resource_limiter() {
        let mut state = host_state(GrantSet::default());
        // The limiter is the wasmtime `ResourceLimiter` over the default memory cap; obtaining the
        // hook is what `Store::limiter` needs, and it never panics.
        let _limiter: &mut dyn ResourceLimiter = state.limiter();
    }

    #[test]
    fn engine_is_configured_for_epoch_and_components() {
        // The Engine builds with our hardened config (epoch + async + component-model) — a smoke
        // assertion that the config is accepted (the real round-trip is the X integration test).
        let _engine = build_engine().expect("engine builds with hardened config");
    }
}

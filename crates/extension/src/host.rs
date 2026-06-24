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

use std::path::Path;
use std::sync::{Arc, Mutex};

use std::time::Duration;

use wasmtime::component::{Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, ResourceLimiter, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::capability::{Capability, GrantSet};
use crate::error::{CapabilityDenied, HostError, TrapKind};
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

/// The shared denial-audit log: every capability a host import refused, recorded in order. Shared
/// (`Arc<Mutex<_>>`) between the [`HostState`] living in a guest's `Store` and the owning
/// [`ExtensionHost`], so a denial that traps (or is caught) inside the guest is observable host-side
/// via [`ExtensionHost::capability_denials`] (workstream X7).
pub type DenialLog = Arc<Mutex<Vec<Capability>>>;

/// The marker string a [`CappedLimiter`] over-cap denial carries in its `wasmtime::Error`, so the
/// call-error classifier ([`trap_from`]) can recognise a memory-cap trap unambiguously regardless of
/// how the guest's allocator reacts to the failed `memory.grow`.
const MEMORY_LIMIT_MARKER: &str = "lini: guest linear-memory cap exceeded";

/// A large but FINITE epoch-deadline delta used to re-arm a store far in the future after a manual
/// epoch budget. Unlike `u64::MAX`, it can't overflow `current_epoch + delta` once the engine epoch
/// has advanced past 0 (the deadline is stored relative to the current epoch). 2^40 ticks is
/// astronomically beyond any real call, so it never spuriously trips.
const LARGE_EPOCH_DELTA: u64 = 1 << 40;

/// The per-store linear-memory limiter (wired via [`Store::limiter`]). Unlike wasmtime's built-in
/// `StoreLimits` (which returns `Ok(false)` on an over-cap grow — surfacing only as a generic guest
/// alloc-abort trap), this returns an `Err` carrying [`MEMORY_LIMIT_MARKER`] so a denial is
/// CLASSIFIABLE host-side as [`TrapKind::MemoryDenied`] (spec §3.4: an over-cap grow traps the guest
/// without OOMing the host). Tables are left unbounded (the guest declares none).
struct CappedLimiter {
    /// The linear-memory cap in bytes (from [`StoreLimitsSpec`]/`MAX_GUEST_MEMORY_BYTES`).
    max_memory_bytes: usize,
}

impl ResourceLimiter for CappedLimiter {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired > self.max_memory_bytes {
            // Deny with a clear, classifiable reason rather than `Ok(false)`: the resulting call
            // error carries this marker, so `trap_from` tags it `TrapKind::MemoryDenied` instead of
            // having to guess from the guest allocator's downstream abort code.
            Err(wasmtime::Error::msg(format!(
                "{MEMORY_LIMIT_MARKER} (requested {desired} bytes > cap {} bytes)",
                self.max_memory_bytes
            )))
        } else {
            Ok(true)
        }
    }

    fn table_growing(
        &mut self,
        _current: usize,
        _desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(true)
    }
}

/// A no-op workspace seam: the v1 default when no real `fs:read` is granted. Every read is denied —
/// the host never reaches the real filesystem unless `workbench` installs a live seam.
#[derive(Default)]
struct NullWorkspace;
impl HostWorkspace for NullWorkspace {
    fn read_file(&self, _path: &str) -> Result<Vec<u8>, String> {
        Err("no workspace seam installed".to_string())
    }
    fn watch(&self, _path: &str) {}
}

/// A no-op status-bar seam: the default when none is installed. Drops every contribution.
#[derive(Default)]
struct NullStatusBar;
impl HostStatusBar for NullStatusBar {
    fn set_item(&self, _id: &str, _text: &str) {}
}

/// A no-op notify seam: the default when none is installed. Drops every notification/log line.
#[derive(Default)]
struct NullNotify;
impl HostNotify for NullNotify {
    fn notify(&self, _level: HostLevel, _message: &str) {}
}

/// The per-instance store data: the granted capabilities, the wasmtime memory limiter (for the
/// [`ResourceLimiter`] hook), the live host service-trait objects, and the shared denial-audit log.
/// wasmtime host-import shims read `self`, consult the [`GrantSet`], then delegate to the matching
/// seam. `editor` is the seam the headless `guarded_*` tests exercise; the other seams
/// (`workspace`/`status_bar`/`notify`) are wired the same way and covered by the X integration test.
pub struct HostState {
    /// The default-deny capabilities granted to this instance.
    grants: GrantSet,
    /// The wasmtime memory limiter, built from the default [`StoreLimitsSpec`]; exposed via
    /// [`limiter`](HostState::limiter) so an over-cap `memory.grow` traps (spec §3.4).
    store_limits: CappedLimiter,
    /// The editor seam this instance drives; gated reads/writes delegate here after the grant check.
    editor: Arc<dyn HostEditor>,
    /// The workspace seam (`read-file`); defaults to a deny-everything [`NullWorkspace`].
    workspace: Arc<dyn HostWorkspace>,
    /// The status-bar seam (`set-status-item`); defaults to a drop-everything [`NullStatusBar`].
    status_bar: Arc<dyn HostStatusBar>,
    /// The notify/log seam (`notify`/`log`); defaults to a drop-everything [`NullNotify`].
    notify: Arc<dyn HostNotify>,
    /// The shared denial-audit log; a denied import records its [`Capability`] here.
    denials: DenialLog,
    /// The WASI preview-2 context. The `wasm32-wasip2` guest imports `wasi:cli`/`wasi:io` via the
    /// Rust std runtime, so a per-store [`WasiCtx`] is required for it to instantiate; it grants the
    /// guest NO ambient authority (no preopened dirs, inherited stdio off — a sealed sandbox).
    wasi_ctx: WasiCtx,
    /// The per-store resource table the WASI host implementation uses.
    wasi_table: ResourceTable,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi_ctx,
            table: &mut self.wasi_table,
        }
    }
}

impl HostState {
    /// Build host state from a grant set + an editor seam, with the default sandbox limits and
    /// drop-everything defaults for the other seams. Used by the headless `guarded_*` unit tests;
    /// the runtime uses [`HostState::with_seams`] to wire the full seam set + a shared audit log.
    pub fn new(grants: GrantSet, editor: Arc<dyn HostEditor>) -> Self {
        Self::with_seams(
            grants,
            editor,
            Arc::new(NullWorkspace),
            Arc::new(NullStatusBar),
            Arc::new(NullNotify),
            DenialLog::default(),
        )
    }

    /// Build host state wiring every seam plus the shared denial-audit log, with the default sandbox
    /// limits. The runtime ([`ExtensionHost::instantiate`]) builds one of these per guest store so a
    /// denial recorded inside the guest is observable host-side.
    pub fn with_seams(
        grants: GrantSet,
        editor: Arc<dyn HostEditor>,
        workspace: Arc<dyn HostWorkspace>,
        status_bar: Arc<dyn HostStatusBar>,
        notify: Arc<dyn HostNotify>,
        denials: DenialLog,
    ) -> Self {
        let spec = StoreLimitsSpec::default();
        let store_limits = CappedLimiter {
            max_memory_bytes: spec.max_memory_bytes,
        };
        // A sealed WASI context: no preopened directories, no inherited stdio, no env — the guest is
        // granted zero ambient authority (filesystem access is mediated solely by the `read-file`
        // capability gate, never WASI). The default builder is already empty/sealed.
        let wasi_ctx = WasiCtxBuilder::new().build();
        HostState {
            grants,
            store_limits,
            editor,
            workspace,
            status_bar,
            notify,
            denials,
            wasi_ctx,
            wasi_table: ResourceTable::new(),
        }
    }

    /// Record a denied capability in the shared audit log (best-effort: a poisoned lock is ignored,
    /// never panics). Called by the import shims when a grant check fails (spec §3.3 / X7).
    fn record_denial(&self, cap: Capability) {
        if let Ok(mut log) = self.denials.lock() {
            log.push(cap);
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

/// The `bindgen!`-generated host bindings for the frozen `wit/lini.wit` world. `imports`/`exports`
/// are `async` (host calls run off the UI thread, spec §3.4) and `trappable`, so a denial on an
/// infallible import (`read-text`/`read-selection`) returns an `Err` that **traps** the instance,
/// while the `result`-typed `read-file` maps its `Err(HostError)` to the WIT `io-error` error arm via
/// the generated `convert_io_error` (so the guest's `match read_file { Err => log("denied") }`
/// catches it and the instance **survives**).
///
/// The generated names this crate relies on (wasmtime 46.0.0): the world struct `Extension`, the
/// world-level host-import trait `ExtensionImports`, `Extension::add_to_linker::<_, HasSelf<_>>`,
/// `Extension::instantiate_async`, and the guest-export calls
/// `call_activate`/`call_on_change`/`call_on_command`.
///
/// `read-file` keeps the WIT `result<list<u8>, io-error>` shape (no `trappable_error_type`): the host
/// method returns `wasmtime::Result<Result<Vec<u8>, IoError>>`, so a capability denial is delivered
/// as the WIT `io-error::denied` **error arm** (`Ok(Err(IoError::Denied))`) — the guest catches it and
/// the instance **survives** (X7's default-deny proof) — while reserving the outer `Err` for a true
/// trap. (Routing the denial through a `trappable_error_type` converter on the `types` interface hits
/// a 46.0.0 `add_to_linker` bound quirk for a world-level function whose error type is owned by a
/// types-only `use`d interface; handling the error arm directly is equivalent and simpler.)
mod bindings {
    wasmtime::component::bindgen!({
        world: "extension",
        path: "wit/lini.wit",
        imports: { default: async | trappable },
        exports: { default: async },
    });
}

use bindings::lini::ext::types as wit_types;

/// Map a wasmtime call error to a [`HostError::Trap`], CLASSIFYING the cause into a [`TrapKind`] so
/// the sandbox-limit proofs can assert *which* bound fired (spec §3.4). Never panics.
///
/// Classification (empirically verified against wasmtime 46.0.0 + the `spin-and-grow` guest):
/// - An epoch-deadline interrupt surfaces as a `wasmtime::Trap::Interrupt` in the error chain →
///   [`TrapKind::EpochInterrupt`].
/// - An over-cap `memory.grow` is denied by [`CappedLimiter`], which returns an `Err` carrying
///   [`MEMORY_LIMIT_MARKER`]; that marker propagates into the call error → [`TrapKind::MemoryDenied`].
///   (Because the limiter returns `Err` — not `Ok(false)` — the denial reason is explicit rather than
///   an approximation of the guest allocator's downstream abort trap.)
/// - Anything else (guest panic, `unreachable`, a denied infallible host import) → [`TrapKind::Other`].
fn trap_from(e: wasmtime::Error) -> HostError {
    let reason = format!("{e:#}");
    let kind = classify_trap(&e, &reason);
    HostError::Trap { reason, kind }
}

/// Classify a wasmtime call error into a [`TrapKind`]. Downcasts to `wasmtime::Trap` for the epoch
/// interrupt and scans the (already-formatted, full-chain) `reason` for the memory-cap marker.
fn classify_trap(e: &wasmtime::Error, reason: &str) -> TrapKind {
    // The limiter's over-cap denial carries the marker through the error chain (it may be wrapped by
    // wasmtime's "error while executing" context, so match on the formatted chain, not just the root).
    if reason.contains(MEMORY_LIMIT_MARKER) {
        return TrapKind::MemoryDenied;
    }
    // An epoch interrupt is a `Trap::Interrupt` somewhere in the chain.
    if let Some(trap) = e.downcast_ref::<wasmtime::Trap>() {
        if *trap == wasmtime::Trap::Interrupt {
            return TrapKind::EpochInterrupt;
        }
    }
    TrapKind::Other
}

/// Map an instantiation/linking error to a [`HostError::Instantiate`]. Never panics.
fn instantiate_err(e: wasmtime::Error) -> HostError {
    HostError::Instantiate {
        message: e.to_string(),
    }
}

impl From<HostLevel> for wit_types::Level {
    fn from(level: HostLevel) -> Self {
        match level {
            HostLevel::Debug => wit_types::Level::Debug,
            HostLevel::Info => wit_types::Level::Info,
            HostLevel::Warn => wit_types::Level::Warn,
            HostLevel::Error => wit_types::Level::Error,
        }
    }
}

impl From<wit_types::Level> for HostLevel {
    fn from(level: wit_types::Level) -> Self {
        match level {
            wit_types::Level::Debug => HostLevel::Debug,
            wit_types::Level::Info => HostLevel::Info,
            wit_types::Level::Warn => HostLevel::Warn,
            wit_types::Level::Error => HostLevel::Error,
        }
    }
}

impl From<wit_types::Range> for HostRange {
    fn from(r: wit_types::Range) -> Self {
        HostRange {
            start: r.start,
            end: r.end,
        }
    }
}

impl From<HostRange> for wit_types::Range {
    fn from(r: HostRange) -> Self {
        wit_types::Range {
            start: r.start,
            end: r.end,
        }
    }
}

impl From<wit_types::Edit> for HostEdit {
    fn from(e: wit_types::Edit) -> Self {
        HostEdit {
            range: e.range.into(),
            text: e.text,
        }
    }
}

/// The `types` interface `Host` trait: a marker the linker requires for the `use`d interface. The
/// interface declares only value types (no functions), so the trait is empty.
impl wit_types::Host for HostState {}

/// The world-level host imports. Each method consults the [`GrantSet`] via the matching `guarded_*`
/// gate BEFORE touching a seam: an infallible import (`read-text`/`read-selection`) returns an `Err`
/// that **traps** on denial (recording it first), while `read-file` returns the `io-error` error arm
/// (also recorded). `set-status-item`/`log`/`notify` are not capability-gated.
impl bindings::ExtensionImports for HostState {
    async fn log(&mut self, lvl: wit_types::Level, msg: String) -> wasmtime::Result<()> {
        self.notify.notify(lvl.into(), &msg);
        Ok(())
    }

    async fn exec_command(&mut self, id: String) -> wasmtime::Result<()> {
        match self.grants.check("exec-command", &Capability::CommandsExec) {
            Ok(()) => {
                // No command seam in v1 beyond the notify log; a granted exec is a best-effort
                // forward so the import is wired (word-count never calls it).
                self.notify
                    .notify(HostLevel::Debug, &format!("exec-command: {id}"));
                Ok(())
            }
            Err(denied) => {
                self.record_denial(Capability::CommandsExec);
                Err(denied.into())
            }
        }
    }

    async fn read_text(&mut self) -> wasmtime::Result<String> {
        match self.guarded_read_text() {
            Ok(text) => Ok(text),
            Err(denied) => {
                self.record_denial(Capability::EditorRead);
                Err(denied.into())
            }
        }
    }

    async fn read_selection(&mut self) -> wasmtime::Result<wit_types::Range> {
        match self.guarded_read_selection() {
            Ok(range) => Ok(range.into()),
            Err(denied) => {
                self.record_denial(Capability::EditorRead);
                Err(denied.into())
            }
        }
    }

    async fn apply_edit(
        &mut self,
        edits: Vec<wit_types::Edit>,
    ) -> wasmtime::Result<Result<(), String>> {
        let edits: Vec<HostEdit> = edits.into_iter().map(Into::into).collect();
        match self.guarded_apply_edit(edits) {
            Ok(arm) => Ok(arm),
            Err(denied) => {
                self.record_denial(Capability::EditorWrite);
                Err(denied.into())
            }
        }
    }

    async fn add_decoration(&mut self, r: wit_types::Range, kind: String) -> wasmtime::Result<()> {
        match self
            .grants
            .check("add-decoration", &Capability::EditorWrite)
        {
            Ok(()) => {
                self.editor.add_decoration(r.into(), kind);
                Ok(())
            }
            Err(denied) => {
                self.record_denial(Capability::EditorWrite);
                Err(denied.into())
            }
        }
    }

    async fn read_file(
        &mut self,
        path: String,
    ) -> wasmtime::Result<Result<Vec<u8>, wit_types::IoError>> {
        // Gate FIRST. On denial: record the path-scoped capability and return the WIT
        // `io-error::denied` ERROR ARM (`Ok(Err(_))`) — NOT the outer `Err` (which would trap) — so
        // the guest's `match read_file { Err => log("denied") }` catches it and the instance SURVIVES
        // (X7's default-deny proof). The outer `Err` is reserved for a genuine host fault.
        match self.guarded_read_file(&path) {
            Ok(()) => {
                // Granted (no grant in v1): delegate to the workspace seam. A seam error surfaces as
                // the `io-error::other` error arm, still never a trap.
                Ok(self
                    .workspace
                    .read_file(&path)
                    .map_err(wit_types::IoError::Other))
            }
            Err(_denied) => {
                self.record_denial(Capability::FsRead(path));
                Ok(Err(wit_types::IoError::Denied))
            }
        }
    }

    async fn set_status_item(&mut self, id: String, text: String) -> wasmtime::Result<()> {
        self.status_bar.set_item(&id, &text);
        Ok(())
    }

    async fn notify(&mut self, lvl: wit_types::Level, msg: String) -> wasmtime::Result<()> {
        self.notify.notify(lvl.into(), &msg);
        Ok(())
    }
}

/// Build the `component::Linker` wiring every host import. The `bindgen!`-generated `add_to_linker`
/// installs the async, capability-gated shims (`impl ExtensionImports`/`types::Host for HostState`)
/// that delegate to `HostState`'s `guarded_*` gates. `HasSelf<_>` is the identity projection from the
/// store data `HostState` to the trait object (no separate host-data type). Failure to add the
/// imports surfaces as [`HostError::Instantiate`], never a panic.
pub fn build_linker(engine: &Engine) -> Result<Linker<HostState>, HostError> {
    let mut linker: Linker<HostState> = Linker::new(engine);
    // Wire WASI preview-2 FIRST: the `wasm32-wasip2` guest imports `wasi:cli`/`wasi:io` instances
    // (via the Rust std runtime) which must be present for it to instantiate. The async variant
    // matches our async engine. The guest is granted no ambient authority (sealed `WasiCtx`).
    wasmtime_wasi::p2::add_to_linker_async(&mut linker).map_err(instantiate_err)?;
    bindings::Extension::add_to_linker::<_, HasSelf<HostState>>(&mut linker, |s| s)
        .map_err(instantiate_err)?;
    Ok(linker)
}

/// An opaque, loaded-and-validated component, ready to instantiate. Wraps the wasmtime
/// [`Component`](wasmtime::component::Component) so the integration test never imports a wasmtime
/// type directly. Obtain one via [`ExtensionHost::load_component`].
pub struct LoadedComponent {
    component: Component,
}

/// A live guest instance: its `Store<HostState>` plus the generated `Extension` bindings. Drives the
/// guest exports (`activate`/`on_change`/`on_command`) through the capability-gated, epoch-armed,
/// memory-capped sandbox. Each call maps a wasmtime error to a [`HostError`] preserving the trap
/// reason (so X8 can classify epoch/memory traps). Obtain one via [`ExtensionHost::instantiate`].
pub struct Instance {
    store: Store<HostState>,
    bindings: bindings::Extension,
}

impl Instance {
    /// Drive the guest's `activate` export. The guest reads the buffer via the gated `read-text`
    /// import, counts words, and pushes the contributed status item. A trap (epoch/memory/panic)
    /// maps to [`HostError::Trap`] preserving the reason. The `host` is accepted for API symmetry
    /// with X8's epoch-budget driving (shared engine access); the call uses the instance's own store.
    pub async fn activate(&mut self, _host: &mut ExtensionHost) -> Result<(), HostError> {
        self.bindings
            .call_activate(&mut self.store)
            .await
            .map_err(trap_from)
    }

    /// Drive the guest's `on-change` export (the active document changed) — recomputes + republishes.
    pub async fn on_change(&mut self, _host: &mut ExtensionHost) -> Result<(), HostError> {
        self.bindings
            .call_on_change(&mut self.store)
            .await
            .map_err(trap_from)
    }

    /// Drive the guest's `on-command` export for command `id` (e.g. the X7 `__poke_fs` arm that
    /// exercises the denied `read-file` path).
    pub async fn on_command(
        &mut self,
        _host: &mut ExtensionHost,
        id: &str,
    ) -> Result<(), HostError> {
        self.bindings
            .call_on_command(&mut self.store, id)
            .await
            .map_err(trap_from)
    }

    /// Arm this instance's per-store epoch deadline `ticks_beyond_current` engine-epoch increments in
    /// the future. With [`epoch_deadline_trap`](Store::epoch_deadline_trap) set at instantiation,
    /// crossing the deadline traps the guest at its next epoch check. Used by
    /// [`ExtensionHost::run_with_epoch_budget`] to bound a runaway guest deterministically.
    fn set_epoch_deadline(&mut self, ticks_beyond_current: u64) {
        self.store.set_epoch_deadline(ticks_beyond_current);
    }
}

/// A builder for [`ExtensionHost`]: collects the grant set + host seams, then builds the hardened
/// `Engine` + capability-gated `Linker`. The editor + status-bar seams are required (the v1 example
/// needs both); `notify`/`workspace` default to drop-everything/deny-everything seams.
#[derive(Default)]
pub struct ExtensionHostBuilder {
    grants: GrantSet,
    editor: Option<Arc<dyn HostEditor>>,
    workspace: Option<Arc<dyn HostWorkspace>>,
    status_bar: Option<Arc<dyn HostStatusBar>>,
    notify: Option<Arc<dyn HostNotify>>,
}

impl ExtensionHostBuilder {
    /// Set the default-deny grant set the host's guests run under.
    pub fn grants(mut self, grants: GrantSet) -> Self {
        self.grants = grants;
        self
    }

    /// Set the editor seam (`read-text`/`read-selection`/`apply-edit`/`add-decoration`).
    pub fn editor(mut self, editor: Arc<dyn HostEditor>) -> Self {
        self.editor = Some(editor);
        self
    }

    /// Set the workspace seam (`read-file`); defaults to a deny-everything seam.
    pub fn workspace(mut self, workspace: Arc<dyn HostWorkspace>) -> Self {
        self.workspace = Some(workspace);
        self
    }

    /// Set the status-bar seam (`set-status-item`); defaults to a drop-everything seam.
    pub fn status_bar(mut self, status_bar: Arc<dyn HostStatusBar>) -> Self {
        self.status_bar = Some(status_bar);
        self
    }

    /// Set the notify/log seam (`notify`/`log`); defaults to a drop-everything seam.
    pub fn notify(mut self, notify: Arc<dyn HostNotify>) -> Self {
        self.notify = Some(notify);
        self
    }

    /// Build the host: construct the hardened [`Engine`](wasmtime::Engine) and the capability-gated
    /// [`Linker`]. Errors as [`HostError::Instantiate`] if the engine/linker config is rejected;
    /// never panics. An absent `editor` defaults to a deny-everything editor seam.
    pub fn build(self) -> Result<ExtensionHost, HostError> {
        let engine = build_engine()?;
        let linker = build_linker(&engine)?;
        Ok(ExtensionHost {
            engine,
            linker,
            grants: self.grants,
            editor: self.editor.unwrap_or_else(|| Arc::new(DenyEditor)),
            workspace: self.workspace.unwrap_or_else(|| Arc::new(NullWorkspace)),
            status_bar: self.status_bar.unwrap_or_else(|| Arc::new(NullStatusBar)),
            notify: self.notify.unwrap_or_else(|| Arc::new(NullNotify)),
            denials: DenialLog::default(),
        })
    }
}

/// A deny-everything editor seam: the default when no editor is wired. Reads are empty, edits error.
#[derive(Default)]
struct DenyEditor;
impl HostEditor for DenyEditor {
    fn read_text(&self) -> String {
        String::new()
    }
    fn read_selection(&self) -> HostRange {
        HostRange { start: 0, end: 0 }
    }
    fn apply_edit(&self, _edits: Vec<HostEdit>) -> Result<(), String> {
        Err("no editor seam installed".to_string())
    }
    fn add_decoration(&self, _r: HostRange, _kind: String) {}
}

/// The extension host runtime: owns the hardened wasmtime [`Engine`](wasmtime::Engine) + the
/// capability-gated [`Linker`], plus the per-host grants/seams and the shared denial-audit log. It
/// loads + instantiates components and produces [`Instance`] handles that drive the guest exports
/// through the sandbox. GPU-free: it reaches the editor only through the host service traits.
///
/// The [`Engine`](wasmtime::Engine) is cheaply clonable (it shares an inner `Arc`), so X8 can hold a
/// clone to manually `increment_epoch` while a guest call runs under a small deadline.
pub struct ExtensionHost {
    engine: Engine,
    linker: Linker<HostState>,
    grants: GrantSet,
    editor: Arc<dyn HostEditor>,
    workspace: Arc<dyn HostWorkspace>,
    status_bar: Arc<dyn HostStatusBar>,
    notify: Arc<dyn HostNotify>,
    denials: DenialLog,
}

impl ExtensionHost {
    /// Start building a host. Wire the grant set + seams, then [`build`](ExtensionHostBuilder::build).
    pub fn builder() -> ExtensionHostBuilder {
        ExtensionHostBuilder::default()
    }

    /// Load + validate a component from `path` (`Component::from_file`). The result is opaque so the
    /// caller need not import wasmtime types. A compile/validation failure is
    /// [`HostError::Instantiate`], never a panic.
    pub async fn load_component(&mut self, path: &Path) -> Result<LoadedComponent, HostError> {
        let component = Component::from_file(&self.engine, path).map_err(instantiate_err)?;
        Ok(LoadedComponent { component })
    }

    /// Instantiate a loaded component into a live [`Instance`]. Builds a `Store<HostState>` from the
    /// host's grants + seams + shared audit log, installs the memory limiter
    /// (`store.limiter(|s| s.limiter())` — an over-cap `memory.grow` traps), and ARMS the epoch
    /// deadline far out ([`LARGE_EPOCH_DELTA`]) so a normal call never spuriously trips the epoch
    /// interrupt (the store's default deadline of 0 would otherwise trap immediately). A large FINITE
    /// delta (not `u64::MAX`) keeps `current_epoch + delta` overflow-safe even when re-instantiating on
    /// an engine whose epoch already advanced (e.g. after [`run_with_epoch_budget`]). X8 drives a small
    /// deadline + manual `Engine::increment_epoch` ticks to force the timeout trap.
    pub async fn instantiate(&mut self, loaded: LoadedComponent) -> Result<Instance, HostError> {
        let state = HostState::with_seams(
            self.grants.clone(),
            Arc::clone(&self.editor),
            Arc::clone(&self.workspace),
            Arc::clone(&self.status_bar),
            Arc::clone(&self.notify),
            Arc::clone(&self.denials),
        );
        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| s.limiter());
        // Trap on deadline (the default), but arm it far out so no normal call trips it: with
        // `epoch_interruption(true)` the store starts at deadline 0 ("already elapsed"), which would
        // trap the very first epoch check. A large budget + no epoch ticks during `activate` = no trap.
        store.epoch_deadline_trap();
        store.set_epoch_deadline(LARGE_EPOCH_DELTA);

        let bindings =
            bindings::Extension::instantiate_async(&mut store, &loaded.component, &self.linker)
                .await
                .map_err(instantiate_err)?;
        Ok(Instance { store, bindings })
    }

    /// The shared denial-audit log's contents: every capability a host import refused, in order
    /// (workstream X7). Best-effort on a poisoned lock (returns what is readable), never panics.
    pub fn capability_denials(&self) -> Vec<Capability> {
        self.denials
            .lock()
            .map(|log| log.clone())
            .unwrap_or_default()
    }

    /// A clone of the hardened [`Engine`](wasmtime::Engine), for manual epoch ticking (X8's
    /// `run_with_epoch_budget`). The clone shares the inner engine, so ticks are observed by guests.
    pub fn engine(&self) -> Engine {
        self.engine.clone()
    }

    /// Drive `inst.on_command(id)` under a bounded epoch budget, so a runaway guest is
    /// EPOCH-INTERRUPTED deterministically (never allowed to hang the host).
    ///
    /// Mechanism (deterministic in outcome, bounded in work):
    /// 1. Arm the instance's per-store epoch deadline a fixed (small) number of ticks out.
    /// 2. Spawn a **bounded** background OS thread that increments the shared engine epoch a fixed
    ///    number of times (`>` the deadline), with a tiny sleep between ticks. The thread STOPS after
    ///    those increments — it is never an unbounded wait — so it cannot itself hang.
    /// 3. Await the guest call. A spinning guest hits an epoch check, sees the crossed deadline, and
    ///    traps; the call returns `Err` classified as [`TrapKind::EpochInterrupt`]. A well-behaved
    ///    guest returns `Ok` before the deadline.
    /// 4. Join the ticker (it has finished its bounded loop) so no thread leaks.
    ///
    /// `budget` maps to the tick count (a small, deterministic translation — the absolute wall time is
    /// irrelevant to the outcome, only that the epoch crosses the deadline while the guest spins).
    pub async fn run_with_epoch_budget(
        &mut self,
        budget: Duration,
        inst: &mut Instance,
        id: &str,
    ) -> Result<(), HostError> {
        // Deadline: trap after this many epoch increments. Small + fixed → deterministic.
        const DEADLINE_TICKS: u64 = 2;
        // The bounded ticker fires strictly more increments than the deadline, so the deadline is
        // GUARANTEED crossed even if the call starts a hair late. It then stops — never unbounded.
        const TICKER_INCREMENTS: u64 = 64;

        inst.set_epoch_deadline(DEADLINE_TICKS);

        // Translate the budget to a tiny per-tick sleep, clamped so the whole ticker runs in a small,
        // bounded wall-time window regardless of the configured deadline. The outcome (the guest
        // traps) does not depend on this value; it only paces the bounded increments.
        let per_tick = (budget / (TICKER_INCREMENTS as u32 * 4)).min(Duration::from_micros(200));

        let eng = self.engine();
        let ticker = std::thread::spawn(move || {
            for _ in 0..TICKER_INCREMENTS {
                eng.increment_epoch();
                if !per_tick.is_zero() {
                    std::thread::sleep(per_tick);
                }
            }
        });

        let result = inst.on_command(self, id).await;

        // The ticker runs a fixed, bounded loop, so this join always completes (it is not waiting on
        // the guest). Re-arm the deadline far out so the instance stays usable after the call. Use a
        // large FINITE delta (not `u64::MAX`): the deadline is stored as `current_epoch + delta`, and
        // the engine epoch is no longer 0 after the ticker, so `u64::MAX` would overflow.
        let _ = ticker.join();
        inst.set_epoch_deadline(LARGE_EPOCH_DELTA);
        result
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::capability::{Capability, GrantSet};
    use crate::limits::MAX_GUEST_MEMORY_BYTES;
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
    fn capped_limiter_allows_within_cap_and_denies_over_cap_with_a_classifiable_marker() {
        let mut limiter = CappedLimiter {
            max_memory_bytes: MAX_GUEST_MEMORY_BYTES,
        };
        // A grow up to the cap is allowed.
        assert!(limiter
            .memory_growing(0, MAX_GUEST_MEMORY_BYTES, None)
            .expect("within-cap grow is Ok"));
        // A grow PAST the cap is denied with an Err carrying the classifiable marker (so the host can
        // tag it `TrapKind::MemoryDenied`), NOT `Ok(false)`.
        let err = limiter
            .memory_growing(0, MAX_GUEST_MEMORY_BYTES + 1, None)
            .expect_err("over-cap grow is denied");
        assert!(err.to_string().contains(MEMORY_LIMIT_MARKER));
        // Tables are unbounded (the guest declares none).
        assert!(limiter.table_growing(0, 1_000, None).expect("tables ok"));
    }

    #[test]
    fn engine_is_configured_for_epoch_and_components() {
        // The Engine builds with our hardened config (epoch + async + component-model) — a smoke
        // assertion that the config is accepted (the real round-trip is the X integration test).
        let _engine = build_engine().expect("engine builds with hardened config");
    }

    // ---- runtime surface: the generated-import shims + builder + seams ----
    //
    // The wasm ROUND-TRIP (instantiate → activate → imports) is covered by `tests/host_integration.rs`,
    // but only the imports the `word-count` guest actually calls (`read-text`/`set-status-item`/`log`).
    // These headless unit tests exercise the remaining shims (the denial/granted arms of every import,
    // the value conversions, the default seams, and the builder) WITHOUT wasm, by calling the generated
    // `ExtensionImports`/seam methods on a `HostState` directly. No GPUI, no clock — pure decisions.

    use crate::host::bindings::ExtensionImports;
    use crate::host::{wit_types, DenyEditor, NullNotify, NullStatusBar, NullWorkspace};

    /// A status bar capturing the last `(id, text)`, so `set-status-item` is observable headlessly.
    #[derive(Default, Clone)]
    struct CapturingStatusBar {
        last: Arc<Mutex<Option<(String, String)>>>,
    }
    impl HostStatusBar for CapturingStatusBar {
        fn set_item(&self, id: &str, text: &str) {
            *self.last.lock().expect("lock") = Some((id.to_string(), text.to_string()));
        }
    }

    /// A notify seam counting calls, so `log`/`notify` are observable headlessly.
    #[derive(Default, Clone)]
    struct CountingNotify {
        count: Arc<Mutex<usize>>,
    }
    impl HostNotify for CountingNotify {
        fn notify(&self, _level: HostLevel, _message: &str) {
            *self.count.lock().expect("lock") += 1;
        }
    }

    /// A workspace returning fixed bytes, to exercise the granted `read-file` ok arm.
    struct BytesWorkspace(Vec<u8>);
    impl HostWorkspace for BytesWorkspace {
        fn read_file(&self, _path: &str) -> Result<Vec<u8>, String> {
            Ok(self.0.clone())
        }
        fn watch(&self, _path: &str) {}
    }

    fn state_with(
        grants: GrantSet,
        editor: Arc<dyn HostEditor>,
        workspace: Arc<dyn HostWorkspace>,
        status: Arc<dyn HostStatusBar>,
        notify: Arc<dyn HostNotify>,
    ) -> (HostState, DenialLog) {
        let denials = DenialLog::default();
        let state = HostState::with_seams(
            grants,
            editor,
            workspace,
            status,
            notify,
            Arc::clone(&denials),
        );
        (state, denials)
    }

    #[test]
    fn value_conversions_round_trip_between_host_and_wit_types() {
        // Level both directions.
        for lvl in [
            HostLevel::Debug,
            HostLevel::Info,
            HostLevel::Warn,
            HostLevel::Error,
        ] {
            let w: wit_types::Level = lvl.into();
            let back: HostLevel = w.into();
            assert_eq!(back, lvl);
        }
        // Range both directions.
        let r = HostRange { start: 3, end: 9 };
        let w: wit_types::Range = r.into();
        let back: HostRange = w.into();
        assert_eq!(back, r);
        // Edit from WIT.
        let e: HostEdit = wit_types::Edit {
            range: wit_types::Range { start: 1, end: 2 },
            text: "hi".into(),
        }
        .into();
        assert_eq!(
            e,
            HostEdit {
                range: HostRange { start: 1, end: 2 },
                text: "hi".into(),
            }
        );
    }

    #[test]
    fn import_shims_granted_arms_delegate_to_seams() {
        pollster::block_on(async {
            let status = CapturingStatusBar::default();
            let notify = CountingNotify::default();
            let editor = Arc::new(FakeEditor {
                text: "alpha beta".into(),
                ..Default::default()
            });
            let (mut state, denials) = state_with(
                GrantSet::from_manifest("x", &[Capability::EditorWrite, Capability::CommandsExec]),
                editor,
                Arc::new(NullWorkspace),
                Arc::new(status.clone()),
                Arc::new(notify.clone()),
            );

            // read-text / read-selection (editor:write subsumes read).
            assert_eq!(state.read_text().await.expect("granted"), "alpha beta");
            let sel = state.read_selection().await.expect("granted");
            assert_eq!((sel.start, sel.end), (0, 0));
            // apply-edit ok arm.
            assert_eq!(
                state
                    .apply_edit(vec![wit_types::Edit {
                        range: wit_types::Range { start: 0, end: 0 },
                        text: "z".into(),
                    }])
                    .await
                    .expect("granted"),
                Ok(())
            );
            // add-decoration granted.
            state
                .add_decoration(wit_types::Range { start: 0, end: 1 }, "hl".into())
                .await
                .expect("granted");
            // exec-command granted (forwards to notify).
            state.exec_command("cmd".into()).await.expect("granted");
            // log / notify / set-status-item (ungated).
            state
                .log(wit_types::Level::Info, "hello".into())
                .await
                .expect("ok");
            state
                .notify(wit_types::Level::Warn, "warn".into())
                .await
                .expect("ok");
            state
                .set_status_item("id".into(), "txt".into())
                .await
                .expect("ok");

            assert_eq!(
                status.last.lock().expect("lock").clone(),
                Some(("id".into(), "txt".into()))
            );
            // exec-command + log + notify each hit the notify seam at least 3 times.
            assert!(*notify.count.lock().expect("lock") >= 3);
            // Nothing was denied.
            assert!(denials.lock().expect("lock").is_empty());
        });
    }

    #[test]
    fn infallible_import_denials_trap_and_record() {
        pollster::block_on(async {
            // Default-deny: no grants. read-text / read-selection / apply-edit / add-decoration /
            // exec-command all return the outer Err (a trap) AND record the denied capability.
            let (mut state, denials) = state_with(
                GrantSet::default(),
                Arc::new(DenyEditor),
                Arc::new(NullWorkspace),
                Arc::new(NullStatusBar),
                Arc::new(NullNotify),
            );
            assert!(state.read_text().await.is_err());
            assert!(state.read_selection().await.is_err());
            assert!(state
                .apply_edit(vec![wit_types::Edit {
                    range: wit_types::Range { start: 0, end: 0 },
                    text: "x".into(),
                }])
                .await
                .is_err());
            assert!(state
                .add_decoration(wit_types::Range { start: 0, end: 0 }, "k".into())
                .await
                .is_err());
            assert!(state.exec_command("c".into()).await.is_err());

            let log = denials.lock().expect("lock");
            assert!(log.contains(&Capability::EditorRead));
            assert!(log.contains(&Capability::EditorWrite));
            assert!(log.contains(&Capability::CommandsExec));
        });
    }

    #[test]
    fn read_file_denial_returns_io_error_denied_arm_not_a_trap() {
        pollster::block_on(async {
            // No fs grant: read-file returns the io-error::denied ERROR ARM (Ok(Err(_))), NOT a trap,
            // and records the path-scoped capability (X7's default-deny proof, exercised headlessly).
            let (mut state, denials) = state_with(
                GrantSet::default(),
                Arc::new(DenyEditor),
                Arc::new(NullWorkspace),
                Arc::new(NullStatusBar),
                Arc::new(NullNotify),
            );
            let arm = state
                .read_file("/etc/hosts".into())
                .await
                .expect("denial is the error ARM, not the outer trap");
            assert!(matches!(arm, Err(wit_types::IoError::Denied)));
            assert!(denials
                .lock()
                .expect("lock")
                .iter()
                .any(|c| matches!(c, Capability::FsRead(p) if p == "/etc/hosts")));
        });
    }

    #[test]
    fn read_file_granted_delegates_to_workspace_seam() {
        pollster::block_on(async {
            // A granting glob → the workspace seam is reached; its bytes flow back as the ok arm.
            let (mut state, _denials) = state_with(
                GrantSet::from_manifest("x", &[Capability::FsRead("**".into())]),
                Arc::new(DenyEditor),
                Arc::new(BytesWorkspace(vec![1, 2, 3])),
                Arc::new(NullStatusBar),
                Arc::new(NullNotify),
            );
            let arm = state.read_file("any.txt".into()).await.expect("ok");
            assert_eq!(arm.expect("ok arm"), vec![1, 2, 3]);
        });
    }

    #[test]
    fn default_seams_are_inert_and_safe() {
        // The Null/Deny defaults never panic and deny/drop as documented.
        assert!(NullWorkspace.read_file("x").is_err());
        NullWorkspace.watch("x");
        NullStatusBar.set_item("a", "b");
        NullNotify.notify(HostLevel::Info, "m");
        assert_eq!(DenyEditor.read_text(), "");
        assert_eq!(DenyEditor.read_selection(), HostRange { start: 0, end: 0 });
        assert!(DenyEditor.apply_edit(vec![]).is_err());
        DenyEditor.add_decoration(HostRange { start: 0, end: 0 }, "k".into());
    }

    #[test]
    fn builder_wires_every_seam_and_exposes_engine_and_denials() {
        let host = ExtensionHost::builder()
            .grants(GrantSet::from_manifest("x", &[Capability::EditorRead]))
            .editor(Arc::new(FakeEditor::default()))
            .workspace(Arc::new(NullWorkspace))
            .status_bar(Arc::new(NullStatusBar))
            .notify(Arc::new(NullNotify))
            .build()
            .expect("host builds");
        // Fresh host: no denials yet, and the engine clone is obtainable for X8 epoch ticking.
        assert!(host.capability_denials().is_empty());
        let _engine: Engine = host.engine();
    }

    #[test]
    fn builder_defaults_unset_seams() {
        // Only grants set: editor/workspace/status/notify all fall back to inert defaults; build OK.
        let host = ExtensionHost::builder()
            .build()
            .expect("host builds with defaults");
        assert!(host.capability_denials().is_empty());
    }
}

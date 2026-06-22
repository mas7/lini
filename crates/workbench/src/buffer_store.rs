//! [`BufferStore`] — the path→`Entity<Document>` registry for `lini-workbench`.
//!
//! The central Phase-4 pivot: a canonical path maps to **exactly one**
//! `Entity<Document>`. Opening the same file twice returns the existing entity
//! (dedup), so N panes can show N views backed by a single shared buffer.
//!
//! # Lifecycle
//!
//! The store holds only *weak* handles (`WeakEntity<Document>`).  The strong
//! handles live in the pane/tab layer.  When every pane that holds a file
//! closes, the entity is freed automatically; the next `open` call rebuilds it
//! from the provider.
//!
//! # IO contract
//!
//! All disk access goes through the injected [`FileSystemProvider`].  The
//! store itself never calls `std::fs`.  Callers on the UI thread should drive
//! `open` synchronously (the provider is sync; off-thread dispatch is the
//! workbench's concern for large trees — `open` is fast for individual files).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::SystemTime,
};

use gpui::{App, AppContext as _, Entity, WeakEntity};
use lini_editor::Document;
use lini_fs::{FileRead, FileSystemProvider, FsError, LineEnding};
use lini_syntax::{language_for_path, LanguageId};

// ── Error ─────────────────────────────────────────────────────────────────────

/// Errors returned by [`BufferStore`].
#[derive(Debug, thiserror::Error)]
pub enum WorkbenchError {
    /// A filesystem read failed.
    #[error("filesystem error: {0}")]
    Fs(#[from] FsError),

    /// The file exceeds the maximum inline-open threshold (see [`lini_fs::MAX_OPEN_BYTES`]).
    ///
    /// Full chunked streaming for large files is a later refinement (Phase-4+).
    /// For now the store fails gracefully rather than panicking or silently
    /// truncating.
    #[error(
        "file too large to open inline ({size} bytes); chunked streaming is not yet implemented"
    )]
    FileTooLarge {
        /// The byte size reported by the provider.
        size: u64,
    },

    /// A save was requested for a path that is not currently open in the store.
    #[error("path not open: {0}")]
    NotOpen(PathBuf),
}

// ── SaveOutcome ───────────────────────────────────────────────────────────────

/// The result of a successful [`BufferStore::save`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The file was written to disk and dirty was cleared.
    Saved,
    /// An external on-disk change was detected; the buffer was NOT written (D11 no-clobber).
    Conflict,
    /// The document was not dirty; no write was performed.
    NotDirty,
    /// A write for this file is already in flight; this save was coalesced and did
    /// nothing (m1 single-flight). The buffer stays dirty if it advanced past the
    /// in-flight write, so the next save persists the latest content. This prevents
    /// two overlapping detached writes from racing and leaving the older bytes on
    /// disk while the document reports clean.
    InFlight,
}

// ── DiskBaseline ─────────────────────────────────────────────────────────────

/// The on-disk metadata captured at open/save time, used for conflict detection.
///
/// Stored as `(len, modified)` matching [`lini_fs::Metadata`].  If the current
/// metadata differs from this baseline the file has been externally edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DiskBaseline {
    len: u64,
    modified: Option<SystemTime>,
}

// ── Entry ─────────────────────────────────────────────────────────────────────

/// The per-path metadata stored alongside the weak document handle.
///
/// Language detection and line-ending detection run **once at open** (D13) so
/// that every view of the same file agrees on both without recomputing them per
/// view.
struct OpenEntry {
    /// Weak handle — does not keep the document alive.  `None` in the slot
    /// means the entry was inserted but the upgrade failed (dead); callers prune
    /// via [`BufferStore::prune_dead`] or lazily inside `open`.
    doc: WeakEntity<Document>,
    /// The line-ending style detected at open time (used by the save path to
    /// write back with the original style, Task 10).
    line_ending: LineEnding,
    /// The syntax language detected for this path, or `None` for unrecognised
    /// extensions.
    language: Option<LanguageId>,
    /// On-disk metadata captured at open time (and updated after each successful
    /// save).  Used by [`BufferStore::save`] to detect external changes (D11).
    ///
    /// Wrapped in `Arc<Mutex<…>>` so the spawned write task can update it from
    /// the UI thread after the background write completes, without requiring the
    /// store itself to be a GPUI `Entity`.
    ///
    /// `None` baseline means "skip conflict check" (e.g. metadata was not
    /// available at open time).
    disk_baseline: Arc<Mutex<Option<DiskBaseline>>>,
    /// Single-flight guard (m1): `true` while a background write for this entry is
    /// dispatched but not yet complete. A second `save` flips this and finds it
    /// already set, so it coalesces (returns [`SaveOutcome::InFlight`]) instead of
    /// spawning a second detached write that could land out of order and clobber
    /// the newer bytes. Cleared by the write task's completion.
    writing: Arc<AtomicBool>,
}

// ── BufferStore ───────────────────────────────────────────────────────────────

/// A path→`Entity<Document>` registry that enforces "one buffer per canonical path".
///
/// # Deduplication
///
/// `open` normalises the given path to a canonical key before looking up the
/// map.  If an entry exists **and the weak handle is still alive** (upgrades to
/// `Some`), the existing entity is returned — the caller gets the same shared
/// buffer as every other open pane.
///
/// If the weak handle has dangled (all panes closed), the entry is evicted and
/// the file is re-read from the provider.
///
/// # Provider
///
/// The provider is held as `Arc<dyn FileSystemProvider>` so the store is
/// object-safe, swappable (production `LocalFs` / test `InMemoryFs`), and
/// cheaply cloneable across the save task boundary.
pub struct BufferStore {
    provider: Arc<dyn FileSystemProvider>,
    open: HashMap<PathBuf, OpenEntry>,
}

impl BufferStore {
    /// Create a new, empty `BufferStore` backed by `provider`.
    pub fn new(provider: Arc<dyn FileSystemProvider>) -> Self {
        Self {
            provider,
            open: HashMap::new(),
        }
    }

    /// Open the file at `path`, or return the existing shared entity if it is
    /// already open.
    ///
    /// # Steps
    ///
    /// 1. Canonicalize `path` via the provider to a stable key (resolves `.`,
    ///    `..`, and symlinks for `LocalFs`; lexical-absolute for `InMemoryFs`).
    /// 2. If the map already has a live entry (weak handle upgrades), return it.
    /// 3. Otherwise, read via the provider, detect the line-ending and language,
    ///    build a `Document::from_file`, register it, and return the new entity.
    ///
    /// # Errors
    ///
    /// - [`WorkbenchError::Fs`] on any provider error (not-found, permission, …).
    ///   Opening a non-existent path fails here because `canonicalize` requires
    ///   the path to exist.
    /// - [`WorkbenchError::FileTooLarge`] when the provider returns
    ///   [`FileRead::Large`].
    pub fn open<C: gpui::AppContext>(
        &mut self,
        path: &Path,
        cx: &mut C,
    ) -> Result<Entity<Document>, WorkbenchError> {
        // Canonicalize first — propagate the error for missing/unreadable paths.
        let key = self.provider.canonicalize(path)?;

        // Fast path: the entry exists and the weak handle is still alive.
        if let Some(entry) = self.open.get(&key) {
            if let Some(entity) = entry.doc.upgrade() {
                return Ok(entity);
            }
            // Weak handle dangled — fall through to re-read.
        }

        // Read via the canonical path so we use the resolved path identity.
        let file_read = self.provider.read(&key)?;
        let raw_text = match file_read {
            FileRead::Text(t) => t,
            FileRead::Large { size } => return Err(WorkbenchError::FileTooLarge { size }),
        };

        // Detect the line-ending on the RAW bytes (before normalization) so
        // that a CRLF file is recorded as CrLf even though the buffer stores LF.
        let line_ending = LineEnding::detect(&raw_text);

        // Normalize to LF-internal: the buffer always stores LF regardless of
        // what the file used on disk.  On save, `line_ending` is used to
        // re-serialise back to the original style (round-trip, D11).
        let normalized = if line_ending == LineEnding::CrLf {
            raw_text.replace("\r\n", "\n")
        } else {
            raw_text
        };

        let language = language_for_path(&key);

        // Capture the on-disk metadata as the baseline for conflict detection.
        // Best-effort: if metadata fails (e.g. provider doesn't support it) we
        // record `None` and skip the conflict check on the first save.
        let baseline = self.provider.metadata(&key).ok().map(|m| DiskBaseline {
            len: m.len,
            modified: m.modified,
        });

        let doc = Document::from_file(key.clone(), normalized.as_str());
        let entity = cx.new(|_| doc);

        self.open.insert(
            key,
            OpenEntry {
                doc: entity.downgrade(),
                line_ending,
                language,
                disk_baseline: Arc::new(Mutex::new(baseline)),
                writing: Arc::new(AtomicBool::new(false)),
            },
        );

        Ok(entity)
    }

    /// Return the language detected at open time for `path`, if the file is
    /// currently open and the entry is live.
    ///
    /// Canonicalizes `path` for the lookup; falls back to lexical normalisation
    /// if canonicalization fails (e.g. the file was deleted while its buffer
    /// remains open).
    pub fn language(&self, path: &Path) -> Option<LanguageId> {
        let key = self.resolve_key(path);
        let entry = self.open.get(&key)?;
        entry.doc.upgrade()?;
        entry.language
    }

    /// Return the line-ending style detected at open time for `path`, if the
    /// file is currently open and the entry is live.
    ///
    /// Canonicalizes `path` for the lookup; falls back to lexical normalisation
    /// if canonicalization fails (e.g. the file was deleted while its buffer
    /// remains open).
    pub fn line_ending(&self, path: &Path) -> Option<LineEnding> {
        let key = self.resolve_key(path);
        let entry = self.open.get(&key)?;
        entry.doc.upgrade()?;
        Some(entry.line_ending)
    }

    /// Returns `true` when `path` has a live (upgradable) entry in the store.
    ///
    /// Canonicalizes `path` for the lookup; falls back to lexical normalisation
    /// if canonicalization fails (e.g. the file was deleted while its buffer
    /// remains open).
    pub fn is_open(&self, path: &Path) -> bool {
        let key = self.resolve_key(path);
        self.open
            .get(&key)
            .is_some_and(|e| e.doc.upgrade().is_some())
    }

    /// Produce the map key for `path`.
    ///
    /// Tries `provider.canonicalize` first.  If that fails (e.g. the file was
    /// deleted while its buffer is still open), falls back to the purely lexical
    /// [`normalize_path`] so that the accessor keeps working for already-open
    /// entries without propagating the error.
    fn resolve_key(&self, path: &Path) -> PathBuf {
        self.provider
            .canonicalize(path)
            .unwrap_or_else(|_| normalize_path(path))
    }

    /// Remove every entry whose weak handle no longer upgrades.
    ///
    /// The store prunes lazily inside `open`, so explicit calls are optional.
    /// Expose this so the workbench can call it on idle or on pane-close to
    /// bound memory usage.
    pub fn prune_dead(&mut self) {
        self.open.retain(|_, entry| entry.doc.upgrade().is_some());
    }

    /// Save the buffer at `path` to the provider.
    ///
    /// # Flow
    ///
    /// 1. Resolve the canonical key; error if not open ([`WorkbenchError::NotOpen`]).
    /// 2. If the document is not dirty, return [`SaveOutcome::NotDirty`] early. This
    ///    precedes the conflict check (m2): a clean buffer has nothing to write, so an
    ///    external change underneath it is not a conflict.
    /// 3. **Conflict check**: read current on-disk metadata and compare to the stored
    ///    [`DiskBaseline`].  If the file has been externally modified (len or mtime
    ///    changed) return [`SaveOutcome::Conflict`] **without writing** (D11 no-clobber).
    ///    If metadata cannot be read (e.g. the file was deleted), skip the check and
    ///    proceed to write.
    /// 4. Serialize `snapshot.text()` with the entry's detected [`LineEnding`] — LF
    ///    internal → CRLF on disk for Windows files, LF on disk for Unix files.
    /// 5. **Dispatch the write off-thread**: spawn `provider.write` on the background
    ///    executor, then hop back to the UI thread to call `doc.mark_saved(saved_at_version)`
    ///    and clear `disk_baseline` (we just wrote the content ourselves).
    ///
    /// # Off-thread design (cornerstone: the 8.33 ms frame budget)
    ///
    /// `BufferStore` is a plain struct, not a GPUI `Entity`, but it does not need to be:
    /// `App::spawn` gives the same capability as `Context::spawn` without a `this`.  Only
    /// the genuinely blocking step — `provider.write` (`LocalFs` does an atomic temp-file +
    /// `fsync` + rename) — runs on the background executor, so a slow disk never stalls a
    /// frame.  The prep work that must read the entity (snapshot + serialize) and decide a
    /// conflict (a cheap `stat`) stays on the UI thread, where it is pure-CPU and fast.
    /// `disk_baseline` is `Arc<Mutex<…>>` and the document is an `Entity`, so both cross the
    /// thread boundary cleanly; the post-write `mark_saved` runs back on the UI thread.
    ///
    /// The **supersede invariant** ("edit during write keeps dirty") holds automatically:
    /// `mark_saved` is called with the version captured at *dispatch* time, not the current
    /// version.  If a newer edit arrived while the write was in flight, the current version
    /// is greater, so `is_dirty()` stays true.
    ///
    /// `save` returns `SaveOutcome::Saved` as soon as the write is *dispatched*; the dirty
    /// flag clears only after the background write completes (observable in tests by the
    /// gap between the return and `run_until_parked`).
    ///
    /// # Errors
    ///
    /// Returns [`WorkbenchError::NotOpen`] when `path` is not open.
    pub fn save(&mut self, path: &Path, cx: &mut App) -> Result<SaveOutcome, WorkbenchError> {
        // Step 1: resolve canonical key and look up the live entry.
        let key = self
            .provider
            .canonicalize(path)
            .unwrap_or_else(|_| normalize_path(path));

        let entry = self
            .open
            .get(&key)
            .ok_or_else(|| WorkbenchError::NotOpen(key.clone()))?;

        let doc_entity = entry
            .doc
            .upgrade()
            .ok_or_else(|| WorkbenchError::NotOpen(key.clone()))?;

        // Step 2: early-return when not dirty. This MUST precede the conflict check
        // (m2): a clean buffer has nothing to write, so an external change to the
        // file underneath it is not a save conflict — it's simply "nothing to do".
        // Checking conflict first would spuriously report `Conflict` for a buffer the
        // user never edited (and still write nothing either way).
        if !cx.read_entity(&doc_entity, |d, _| d.is_dirty()) {
            return Ok(SaveOutcome::NotDirty);
        }

        // Step 3: conflict check — compare current on-disk metadata to the baseline.
        // A missing current metadata (file deleted) or an absent baseline both mean
        // "nothing to compare against" → proceed to write.
        let current_meta = self.provider.metadata(&key).ok();
        let baseline_now = entry.disk_baseline.lock().ok().and_then(|g| *g);
        let has_conflict = match (&current_meta, baseline_now) {
            (Some(meta), Some(baseline)) => {
                meta.len != baseline.len || meta.modified != baseline.modified
            }
            _ => false,
        };
        if has_conflict {
            return Ok(SaveOutcome::Conflict);
        }

        // Step 3.5: single-flight gate (m1). If a background write for this entry is
        // already in flight, coalesce: do NOT spawn a second detached write. Two
        // concurrent writes can land in either order on the background executor, so a
        // later-dispatched (newer) write could be overtaken by an earlier one, leaving
        // the OLDER bytes on disk while the doc reports clean. By writing at most one at
        // a time and leaving the buffer dirty when it advanced, the latest content is
        // persisted by the next save instead of being silently lost.
        if entry.writing.swap(true, Ordering::AcqRel) {
            return Ok(SaveOutcome::InFlight);
        }

        // Step 4: snapshot + serialize with the file's original line-ending. This
        // reads the entity, so it MUST run on the UI thread; it is pure CPU
        // (rope → String) and fast. Only the disk write in step 5 goes off-thread.
        let line_ending = entry.line_ending;
        let (snapshot, saved_at_version) =
            cx.read_entity(&doc_entity, |d, _| (d.snapshot(), d.version()));
        let lf_text = snapshot.text();
        let bytes: Vec<u8> = if line_ending == LineEnding::CrLf {
            lf_text.replace('\n', "\r\n").into_bytes()
        } else {
            lf_text.into_bytes()
        };

        // Step 5: dispatch the write OFF the UI thread (mirrors editor::spawn_reparse).
        // Everything captured is owned/`'static`: the provider (`Arc<dyn …>`), the key,
        // the serialized bytes, a weak document handle, the shared baseline, and the
        // dispatch-time version. The blocking `provider.write` runs on the background
        // executor; on success we hop back to the UI thread to clear dirty + baseline.
        let provider = Arc::clone(&self.provider);
        let baseline = Arc::clone(&entry.disk_baseline);
        let writing = Arc::clone(&entry.writing);
        let doc = doc_entity.downgrade();
        let write_key = key.clone();
        cx.spawn(async move |cx| {
            // Off-thread: write, then re-`stat` the file we just wrote so the NEXT save's conflict
            // check compares against OUR write (B2). The previous code cleared the baseline to
            // `None` here, which — because the file stays open and `open` never re-captures it —
            // permanently disabled the conflict guard and silently clobbered external edits on
            // every later save.
            let outcome: Result<Option<DiskBaseline>, FsError> = cx
                .background_executor()
                .spawn(async move {
                    provider.write(&write_key, &bytes)?;
                    Ok(provider.metadata(&write_key).ok().map(|m| DiskBaseline {
                        len: m.len,
                        modified: m.modified,
                    }))
                })
                .await;
            if let Ok(fresh_baseline) = outcome {
                // Store the post-write metadata as the new baseline (or `None` only if the re-stat
                // itself failed — a narrow best-effort gap, not the permanent hole from before).
                if let Ok(mut guard) = baseline.lock() {
                    *guard = fresh_baseline;
                }
                // mark_saved at the DISPATCH-time version, not the current one: a newer edit
                // (version > saved_at_version) correctly keeps the buffer dirty.
                let _ = doc.update(cx, |d, _| d.mark_saved(saved_at_version));
            }
            // Release the single-flight slot (m1) whether or not the write succeeded, so a
            // failed write doesn't wedge the file as permanently un-saveable.
            writing.store(false, Ordering::Release);
        })
        .detach();

        Ok(SaveOutcome::Saved)
    }
}

// ── Path normalisation ────────────────────────────────────────────────────────

/// Produce a stable, canonical key for `path`.
///
/// For `LocalFs` in production the workbench will canonicalise through
/// `std::fs::canonicalize` (resolves symlinks, `..`, etc.) before calling
/// `BufferStore::open`.  Inside this crate — and specifically for `InMemoryFs`
/// in tests — we normalise purely lexically: collapse any `.` and `..`
/// components and make the path absolute-looking.  The result is consistent
/// within one `InMemoryFs` session.
///
/// The chosen approach (lexical normalization via component walking) avoids a
/// round-trip to the OS (which would fail for in-memory paths) while still
/// deduplicating the common cases: `//a/../b` and `/b` collapse to the same key.
fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use lini_fs::InMemoryFs;
    use lini_syntax::LanguageId;
    use lini_text::{Origin, Transaction};

    /// Seed an `InMemoryFs` with a UTF-8 text file (creates parent dir first).
    fn seed(fs: &InMemoryFs, path: &str, content: &str) {
        use lini_fs::FileSystemProvider as _;
        // Create parent directory if it has one.
        let p = std::path::Path::new(path);
        if let Some(parent) = p.parent() {
            if parent != std::path::Path::new("") && parent != std::path::Path::new("/") {
                let _ = fs.create_dir(parent);
            }
        }
        fs.write(p, content.as_bytes()).unwrap();
    }

    fn make_store(fs: Arc<InMemoryFs>) -> BufferStore {
        let provider: Arc<dyn FileSystemProvider> = fs;
        BufferStore::new(provider)
    }

    // ── Dedup: same path, same entity ────────────────────────────────────────

    #[gpui::test]
    fn open_same_path_twice_returns_same_entity(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {}");

        let mut store = make_store(fs);

        let e1 = store.open(Path::new("/r/a.rs"), cx).unwrap();
        let e2 = store.open(Path::new("/r/a.rs"), cx).unwrap();

        // Must be the identical GPUI entity — same entity_id.
        assert_eq!(
            e1.entity_id(),
            e2.entity_id(),
            "opening the same path twice must return ONE shared entity"
        );
    }

    // ── Shared-state: edit via one handle is visible through the other ───────

    #[gpui::test]
    fn shared_edit_visible_through_second_handle(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {}");

        let mut store = make_store(fs);

        let e1 = store.open(Path::new("/r/a.rs"), cx).unwrap();
        let e2 = store.open(Path::new("/r/a.rs"), cx).unwrap();

        // Apply an edit through e1.
        let version_before = e1.read_with(cx, |d, _| d.version());
        e1.update(cx, |doc, _| {
            let len = doc.snapshot().len_bytes();
            let tx = Transaction::edit(len, len..len, "// comment", Origin::Type).unwrap();
            doc.apply(tx).unwrap();
        });

        // e2 sees the same version bump — they share a single buffer.
        let version_e2 = e2.read_with(cx, |d, _| d.version());
        assert!(
            version_e2 > version_before,
            "e2 must observe the edit made through e1 (shared entity)"
        );
        let text = e2.read_with(cx, |d, _| d.snapshot().text());
        assert!(
            text.contains("// comment"),
            "e2's buffer must contain the edit applied through e1"
        );
    }

    // ── Reopen after drop rebuilds the entity (new entity_id, re-reads content) ─

    #[gpui::test]
    fn reopen_after_drop_gives_new_entity(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {}");

        let mut store = make_store(Arc::clone(&fs));

        let e1 = store.open(Path::new("/r/a.rs"), cx).unwrap();
        let first_id = e1.entity_id();

        // Drop the only strong handle.
        drop(e1);

        // GPUI needs a chance to process the drop and run effect cycles so the
        // ref-count reaches zero and the weak handle stops upgrading.
        cx.run_until_parked();

        // Mutate the file via the provider BEFORE reopening so that we can
        // confirm the reopen actually re-reads from disk rather than replaying
        // a cached buffer.
        fs.write(Path::new("/r/a.rs"), b"fn main() { /* mutated */ }")
            .unwrap();

        let e2 = store.open(Path::new("/r/a.rs"), cx).unwrap();
        assert_ne!(
            e2.entity_id(),
            first_id,
            "after all strong handles are dropped the next open must create a NEW entity"
        );

        // The new entity must reflect the mutated file contents.
        let text = e2.read_with(cx, |d, _| d.snapshot().text());
        assert!(
            text.contains("mutated"),
            "reopened buffer must contain the mutated content, got: {text:?}"
        );
    }

    // ── Language detection ────────────────────────────────────────────────────

    #[gpui::test]
    fn language_is_rust_for_rs_file(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {}");

        let mut store = make_store(fs);
        // Keep the entity alive so the weak handle can upgrade during the assertion.
        let _entity = store.open(Path::new("/r/a.rs"), cx).unwrap();

        assert_eq!(
            store.language(Path::new("/r/a.rs")),
            Some(LanguageId::Rust),
            "language_for_path must detect Rust for .rs"
        );
    }

    // ── Line-ending detection ─────────────────────────────────────────────────

    #[gpui::test]
    fn crlf_file_is_detected(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {\r\n}\r\n");

        let mut store = make_store(fs);
        // Keep the entity alive so the weak handle can upgrade during the assertion.
        let _entity = store.open(Path::new("/r/a.rs"), cx).unwrap();

        assert_eq!(
            store.line_ending(Path::new("/r/a.rs")),
            Some(LineEnding::CrLf),
            "CRLF file must be detected as CrLf"
        );
    }

    #[gpui::test]
    fn lf_file_is_detected(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {\n}\n");

        let mut store = make_store(fs);
        // Keep the entity alive so the weak handle can upgrade during the assertion.
        let _entity = store.open(Path::new("/r/a.rs"), cx).unwrap();

        assert_eq!(
            store.line_ending(Path::new("/r/a.rs")),
            Some(LineEnding::Lf),
            "LF file must be detected as Lf"
        );
    }

    // ── Large file error ──────────────────────────────────────────────────────

    #[gpui::test]
    fn large_file_returns_error(cx: &mut gpui::TestAppContext) {
        use lini_fs::{FileRead, FsError, Metadata, WatchStream};

        /// A stub provider that always returns `FileRead::Large` for any read.
        struct LargeFileProvider;

        impl FileSystemProvider for LargeFileProvider {
            fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
                // Return a lexical-absolute path; the stub has no real FS.
                Ok(normalize_path(path))
            }
            fn read(&self, _path: &Path) -> Result<FileRead, FsError> {
                Ok(FileRead::Large {
                    size: 128 * 1024 * 1024,
                })
            }
            fn read_dir(&self, _: &Path) -> Result<Vec<lini_fs::DirEntry>, FsError> {
                unimplemented!()
            }
            fn write(&self, _: &Path, _: &[u8]) -> Result<(), FsError> {
                unimplemented!()
            }
            fn create_file(&self, _: &Path) -> Result<(), FsError> {
                unimplemented!()
            }
            fn create_dir(&self, _: &Path) -> Result<(), FsError> {
                unimplemented!()
            }
            fn rename(&self, _: &Path, _: &Path) -> Result<(), FsError> {
                unimplemented!()
            }
            fn remove(&self, _: &Path) -> Result<(), FsError> {
                unimplemented!()
            }
            fn metadata(&self, _: &Path) -> Result<Metadata, FsError> {
                unimplemented!()
            }
            fn watch(&self, _: &Path) -> Result<WatchStream, FsError> {
                unimplemented!()
            }
        }

        let provider: Arc<dyn FileSystemProvider> = Arc::new(LargeFileProvider);
        let mut store = BufferStore::new(provider);

        let err = store
            .open(Path::new("/big.bin"), cx)
            .expect_err("large file must fail");

        assert!(
            matches!(err, WorkbenchError::FileTooLarge { .. }),
            "expected FileTooLarge, got: {err}"
        );
    }

    // ── is_open / prune_dead ──────────────────────────────────────────────────

    #[gpui::test]
    fn is_open_tracks_liveness(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {}");

        let mut store = make_store(fs);

        assert!(!store.is_open(Path::new("/r/a.rs")));

        let entity = store.open(Path::new("/r/a.rs"), cx).unwrap();
        assert!(store.is_open(Path::new("/r/a.rs")));

        drop(entity);
        cx.run_until_parked();

        assert!(!store.is_open(Path::new("/r/a.rs")));
    }

    #[gpui::test]
    fn prune_dead_removes_dangled_entries(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.rs", "fn main() {}");

        let mut store = make_store(fs);

        let entity = store.open(Path::new("/r/a.rs"), cx).unwrap();
        assert_eq!(store.open.len(), 1);

        drop(entity);
        cx.run_until_parked();

        store.prune_dead();
        assert_eq!(store.open.len(), 0, "prune_dead must remove dead entries");
    }

    // ── InMemoryFs canonicalize: .. and . are collapsed ───────────────────────

    #[test]
    fn in_memory_fs_canonicalize_collapses_dot_dot() {
        let fs = InMemoryFs::new();
        // Seed the file so the path is "reachable" in principle.
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/a.rs"), b"fn x() {}").unwrap();

        // /r/../r/a.rs  must collapse to /r/a.rs
        let canon = fs
            .canonicalize(Path::new("/r/../r/a.rs"))
            .expect("canonicalize must succeed for a lexically valid path");
        assert_eq!(
            canon,
            PathBuf::from("/r/a.rs"),
            "InMemoryFs::canonicalize must collapse .."
        );
    }

    #[test]
    fn in_memory_fs_canonicalize_collapses_cur_dir() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/a.rs"), b"fn x() {}").unwrap();

        let canon = fs
            .canonicalize(Path::new("/r/./a.rs"))
            .expect("canonicalize must succeed");
        assert_eq!(canon, PathBuf::from("/r/a.rs"));
    }

    // ── LocalFs dedup regression tests (real tmpdir) ──────────────────────────
    //
    // These prove that `BufferStore::open` keyed on the canonical path deduplicates
    // paths that name the same file via different spellings.

    /// Open `dir/a.rs` and `dir/../dir/a.rs` — must be the SAME entity.
    #[gpui::test]
    fn dot_dot_open_deduplicates(cx: &mut gpui::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        // Create `a.rs` in the temp dir.
        let file_path = dir.join("a.rs");
        std::fs::write(&file_path, b"fn main() {}").unwrap();

        let fs: Arc<dyn FileSystemProvider> = Arc::new(lini_fs::LocalFs::new());
        let mut store = BufferStore::new(Arc::clone(&fs));

        let e1 = store.open(&file_path, cx).unwrap();

        // Construct dir/../dir/a.rs — different string, same inode.
        let via_dot_dot = dir
            .join("..")
            .join(dir.file_name().expect("tmpdir has a file name"))
            .join("a.rs");

        let e2 = store.open(&via_dot_dot, cx).unwrap();

        assert_eq!(
            e1.entity_id(),
            e2.entity_id(),
            "dir/a.rs and dir/../dir/a.rs must deduplicate to ONE entity"
        );
    }

    /// Open `dir/a.rs` and a symlink `dir/link.rs -> a.rs` — must be the SAME entity.
    #[gpui::test]
    fn symlink_open_deduplicates(cx: &mut gpui::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let file_path = dir.join("a.rs");
        std::fs::write(&file_path, b"fn sym() {}").unwrap();

        // Create a symlink: dir/link.rs -> a.rs
        let link_path = dir.join("link.rs");
        std::os::unix::fs::symlink("a.rs", &link_path).unwrap();

        let fs: Arc<dyn FileSystemProvider> = Arc::new(lini_fs::LocalFs::new());
        let mut store = BufferStore::new(Arc::clone(&fs));

        let e1 = store.open(&file_path, cx).unwrap();
        let e2 = store.open(&link_path, cx).unwrap();

        assert_eq!(
            e1.entity_id(),
            e2.entity_id(),
            "a.rs and link.rs (symlink to a.rs) must deduplicate to ONE entity"
        );
    }

    /// On macOS (case-insensitive volume) open `dir/a.rs` and `dir/A.rs` —
    /// must be the SAME entity.
    ///
    /// This test is guarded to macOS because case-insensitivity is a property of
    /// the HFS+/APFS volume, not the OS.  On Linux with a case-sensitive FS these
    /// would be two distinct files and the test is meaningless (so we skip it).
    /// The symlink and `..` tests above already exercise the `canonicalize` path;
    /// case-folding rides on the same `std::fs::canonicalize` call.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn case_different_open_deduplicates_on_macos(cx: &mut gpui::TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let file_path = dir.join("a.rs");
        std::fs::write(&file_path, b"fn case_test() {}").unwrap();

        let upper_path = dir.join("A.rs");

        // If the FS is case-sensitive, `A.rs` will not resolve to `a.rs` and
        // opening it will fail.  In that case the dedup doesn't apply — skip.
        // We detect this by checking whether the uppercase path exists after
        // creating the lowercase one (on case-insensitive FS it does).
        if !upper_path.exists() {
            // Case-sensitive FS on macOS (rare but possible with custom volumes).
            return;
        }

        let fs: Arc<dyn FileSystemProvider> = Arc::new(lini_fs::LocalFs::new());
        let mut store = BufferStore::new(Arc::clone(&fs));

        let e1 = store.open(&file_path, cx).unwrap();
        let e2 = store.open(&upper_path, cx).unwrap();

        assert_eq!(
            e1.entity_id(),
            e2.entity_id(),
            "a.rs and A.rs must deduplicate on a case-insensitive macOS volume"
        );
    }

    // ── Save (TDD red phase — `save` and `SaveOutcome` not yet implemented) ───

    /// Apply one byte of text to the end of a document, making it dirty.
    fn make_dirty(entity: &Entity<Document>, cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};
        entity.update(cx, |doc, _| {
            let len = doc.snapshot().len_bytes();
            let tx = Transaction::edit(len, len..len, "x", Origin::Type).unwrap();
            doc.apply(tx).unwrap();
        });
    }

    #[gpui::test]
    fn save_clears_dirty_and_writes_bytes(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.txt", "hello\n");

        let mut store = make_store(Arc::clone(&fs));
        let entity = store.open(Path::new("/r/a.txt"), cx).unwrap();
        assert!(
            !entity.read_with(cx, |d, _| d.is_dirty()),
            "freshly opened must not be dirty"
        );

        make_dirty(&entity, cx);
        assert!(
            entity.read_with(cx, |d, _| d.is_dirty()),
            "after edit must be dirty"
        );

        let outcome = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(
            matches!(outcome, SaveOutcome::Saved),
            "expected Saved, got {outcome:?}"
        );

        // Off-thread: `save` returns once the write is DISPATCHED. The dirty flag
        // clears only after the background write completes — so it is still set here.
        assert!(
            entity.read_with(cx, |d, _| d.is_dirty()),
            "dirty must persist until the background write completes"
        );

        cx.run_until_parked();

        assert!(
            !entity.read_with(cx, |d, _| d.is_dirty()),
            "after the background write, dirty must be cleared"
        );

        // The provider must now hold the edited bytes.
        let written = match fs.read(Path::new("/r/a.txt")).unwrap() {
            lini_fs::FileRead::Text(t) => t,
            lini_fs::FileRead::Large { .. } => panic!("unexpected Large"),
        };
        assert!(
            written.contains('x'),
            "written bytes must contain the edit, got: {written:?}"
        );
    }

    #[gpui::test]
    fn crlf_file_round_trips_on_save(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        // CRLF file: line ending is \r\n
        seed(&fs, "/r/win.txt", "hello\r\nworld\r\n");

        let mut store = make_store(Arc::clone(&fs));
        let entity = store.open(Path::new("/r/win.txt"), cx).unwrap();

        // Buffer must be LF-internal after open.
        let internal = entity.read_with(cx, |d, _| d.snapshot().text());
        assert!(
            !internal.contains('\r'),
            "internal buffer must be LF-only, got: {internal:?}"
        );

        make_dirty(&entity, cx);

        let outcome = cx
            .update(|app| store.save(Path::new("/r/win.txt"), app))
            .unwrap();
        assert!(matches!(outcome, SaveOutcome::Saved));
        cx.run_until_parked();

        // Written bytes must use CRLF.
        let written = match fs.read(Path::new("/r/win.txt")).unwrap() {
            lini_fs::FileRead::Text(t) => t,
            lini_fs::FileRead::Large { .. } => panic!("unexpected Large"),
        };
        assert!(
            written.contains("\r\n"),
            "saved bytes must use CRLF for a CRLF file, got: {written:?}"
        );
        assert!(
            !written.replace("\r\n", "").contains('\r'),
            "no bare \\r should remain after CRLF save"
        );
    }

    #[gpui::test]
    fn edit_during_write_keeps_dirty(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.txt", "hello\n");

        let mut store = make_store(Arc::clone(&fs));
        let entity = store.open(Path::new("/r/a.txt"), cx).unwrap();

        make_dirty(&entity, cx);

        // Kick off the save (write task is spawned but NOT yet parked).
        let outcome = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(matches!(outcome, SaveOutcome::Saved));

        // Before the background write completes, make ANOTHER edit.
        make_dirty(&entity, cx);

        // Now let everything settle.
        cx.run_until_parked();

        // The document must still be dirty because mark_saved(v1) was called but v2 > v1.
        assert!(
            entity.read_with(cx, |d, _| d.is_dirty()),
            "doc must stay dirty because a second edit arrived after save was dispatched"
        );
    }

    /// m1 single-flight: a save dispatched while a write is still in flight must coalesce
    /// (return `InFlight`) instead of spawning a second racing write. The buffer stays
    /// dirty, and the next save persists the latest content — nothing is lost or clobbered.
    #[gpui::test]
    fn overlapping_save_coalesces_single_flight(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.txt", "hello\n");

        let mut store = make_store(Arc::clone(&fs));
        let entity = store.open(Path::new("/r/a.txt"), cx).unwrap();

        // First edit + save: write task spawned, NOT yet parked (the slot is now taken).
        make_dirty(&entity, cx);
        let first = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(matches!(first, SaveOutcome::Saved), "first save: {first:?}");

        // A second edit, then a second save BEFORE the first write lands. The single-flight
        // gate must coalesce it (no second detached write) rather than race the first.
        make_dirty(&entity, cx);
        let second = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(
            matches!(second, SaveOutcome::InFlight),
            "overlapping save must coalesce to InFlight, got {second:?}"
        );

        // Let the first write land and release the slot. The doc stays dirty (v2 > v1).
        cx.run_until_parked();
        assert!(
            entity.read_with(cx, |d, _| d.is_dirty()),
            "buffer must remain dirty after a coalesced save (latest edit not yet written)"
        );

        // The slot is free again: the next save persists the latest content.
        let third = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(matches!(third, SaveOutcome::Saved), "third save: {third:?}");
        cx.run_until_parked();

        assert!(
            !entity.read_with(cx, |d, _| d.is_dirty()),
            "buffer must be clean once the latest content is persisted"
        );
        // Disk must hold the final buffer content, never an older-bytes clobber.
        let on_disk = match fs.read(Path::new("/r/a.txt")).unwrap() {
            lini_fs::FileRead::Text(t) => t,
            lini_fs::FileRead::Large { .. } => panic!("unexpected Large"),
        };
        let buf = entity.read_with(cx, |d, _| d.snapshot().text());
        assert_eq!(on_disk, buf, "disk must match the latest buffer content");
    }

    #[gpui::test]
    fn external_change_returns_conflict(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.txt", "original\n");

        let mut store = make_store(Arc::clone(&fs));
        let entity = store.open(Path::new("/r/a.txt"), cx).unwrap();

        make_dirty(&entity, cx);

        // Simulate an external edit: overwrite the file via the provider directly.
        // This changes both len and mtime, which the conflict check must detect.
        // We need to briefly sleep or use a significantly different content so the metadata changes.
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs.write(Path::new("/r/a.txt"), b"externally changed!\n")
            .unwrap();

        // Now attempt to save — must return Conflict, NOT clobber.
        let outcome = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(
            matches!(outcome, SaveOutcome::Conflict),
            "expected Conflict when file changed externally, got {outcome:?}"
        );
        cx.run_until_parked();

        // Provider content must still be the external edit, not our buffer.
        let on_disk = match fs.read(Path::new("/r/a.txt")).unwrap() {
            lini_fs::FileRead::Text(t) => t,
            lini_fs::FileRead::Large { .. } => panic!("unexpected Large"),
        };
        assert_eq!(
            on_disk, "externally changed!\n",
            "conflict must not clobber the externally-changed content"
        );
    }

    /// m2 regression: a CLEAN buffer over an externally-changed file must report `NotDirty`,
    /// not `Conflict`. The user never edited it, so there is nothing to write and nothing to
    /// clobber — the old check ordering raised a spurious conflict.
    #[gpui::test]
    fn clean_buffer_over_changed_file_is_not_dirty(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.txt", "original\n");

        let mut store = make_store(Arc::clone(&fs));
        let _entity = store.open(Path::new("/r/a.txt"), cx).unwrap();

        // Do NOT make the buffer dirty. Change the file underneath it externally.
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs.write(Path::new("/r/a.txt"), b"externally changed!\n")
            .unwrap();

        let outcome = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(
            matches!(outcome, SaveOutcome::NotDirty),
            "a clean buffer must report NotDirty, not Conflict, got {outcome:?}"
        );
    }

    /// B2 regression: the conflict guard must SURVIVE a prior successful save. The bug cleared the
    /// disk baseline to `None` after the first write, permanently disabling the check (the file
    /// stays open so `open` never re-captures it), silently clobbering external edits on every
    /// later save. After the fix the baseline is re-`stat`ed post-write.
    #[gpui::test]
    fn conflict_guard_survives_a_prior_save(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        seed(&fs, "/r/a.txt", "v0\n");

        let mut store = make_store(Arc::clone(&fs));
        let entity = store.open(Path::new("/r/a.txt"), cx).unwrap();

        // First edit + save (this is what used to wipe the baseline).
        make_dirty(&entity, cx);
        let first = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(matches!(first, SaveOutcome::Saved), "first save: {first:?}");
        cx.run_until_parked(); // off-thread write + baseline re-stat run here

        // An external process rewrites the file behind our back.
        std::thread::sleep(std::time::Duration::from_millis(10));
        fs.write(Path::new("/r/a.txt"), b"external!\n").unwrap();

        // Second edit + save MUST still detect the external change (guard survived save #1).
        make_dirty(&entity, cx);
        let second = cx
            .update(|app| store.save(Path::new("/r/a.txt"), app))
            .unwrap();
        assert!(
            matches!(second, SaveOutcome::Conflict),
            "second save must detect the external change (no permanent baseline wipe), got {second:?}"
        );
        cx.run_until_parked();

        let on_disk = match fs.read(Path::new("/r/a.txt")).unwrap() {
            lini_fs::FileRead::Text(t) => t,
            lini_fs::FileRead::Large { .. } => panic!("unexpected Large"),
        };
        assert_eq!(
            on_disk, "external!\n",
            "the second save must NOT clobber the external content"
        );
    }

    #[gpui::test]
    fn save_not_open_path_returns_error(cx: &mut gpui::TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        let mut store = make_store(fs);

        let err = cx
            .update(|app| store.save(Path::new("/r/not-open.txt"), app))
            .expect_err("saving a non-open path must return an error");

        // We just need some error — check it is not the FileTooLarge variant.
        assert!(
            !matches!(err, WorkbenchError::FileTooLarge { .. }),
            "expected NotOpen error, got {err}"
        );
    }
}

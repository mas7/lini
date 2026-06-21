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
    sync::Arc,
};

use gpui::{Entity, WeakEntity};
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
        let text = match file_read {
            FileRead::Text(t) => t,
            FileRead::Large { size } => return Err(WorkbenchError::FileTooLarge { size }),
        };

        let line_ending = LineEnding::detect(&text);
        let language = language_for_path(&key);

        let doc = Document::from_file(key.clone(), text.as_str());
        let entity = cx.new(|_| doc);

        self.open.insert(
            key,
            OpenEntry {
                doc: entity.downgrade(),
                line_ending,
                language,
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
}

//! [`LocalFs`] — a `std::fs`-backed [`FileSystemProvider`].
//!
//! This is the effectful adapter that every production path in Lini uses.
//! `std::fs` is **only ever called from this file**; the trait, types, and
//! `InMemoryFs` remain pure (no direct disk access).
//!
//! ## IO-error mapping
//!
//! Every `std::io::Error` is mapped to a typed [`FsError`] at the call site;
//! no raw `io::Error` escapes this module.  The mapping rules are:
//!
//! | `io::ErrorKind`       | `FsError` variant                     |
//! |-----------------------|---------------------------------------|
//! | `NotFound`            | `FsError::NotFound(path)`             |
//! | `PermissionDenied`    | `FsError::PermissionDenied(path)`     |
//! | `AlreadyExists`       | `FsError::AlreadyExists(path)`        |
//! | any other             | `FsError::Io { path, message }`       |
//!
//! ## Non-UTF-8 files
//!
//! `read` uses `String::from_utf8` (strict).  If a file's bytes are not valid
//! UTF-8 the method returns `FsError::Io { path, message }` with a clear
//! description rather than silently replacing characters.  A lossless
//! round-trip is not possible for non-UTF-8 files; failing fast is safer than
//! corrupting content on write.
//!
//! ## Large-file boundary (spec D12)
//!
//! `read` stats the file first.  If `len > MAX_OPEN_BYTES` it returns
//! [`FileRead::Large { size }`] immediately without opening the file body.
//! The chunked reader body is wired in Task 6.
//!
//! ## Atomic write (spec D11)
//!
//! `write` writes bytes to a hidden temp file in the **same directory** as
//! `path` (same filesystem, so the subsequent `rename` is atomic on POSIX),
//! calls `sync_all` for durability, then renames the temp over the target.
//! On any error the temp file is cleaned up before the error is returned.
//! Bytes are written **verbatim** — line-ending choice is the caller's (the
//! buffer-store serialises its buffer with the detected [`LineEnding`] before
//! calling `write`).
//!
//! Temp-name uniqueness uses a process-wide atomic counter
//! (`WRITE_COUNTER.fetch_add`) so that two concurrent `write` calls to the
//! same path cannot collide — even if both calls land in the same nanosecond.
//! The counter is monotonically increasing and requires no external crate.
//!
//! ## `remove` — move to trash (spec D11)
//!
//! `remove` delegates to the [`trash`] crate (`trash::delete(path)`) so the
//! user's file lands in the system trash rather than being permanently deleted.
//! This matches spec D11's "safer UX" requirement.  `trash::Error` is mapped to
//! the appropriate [`FsError`] variant at the boundary.
//!
//! ## `watch` — recursive notify watcher
//!
//! `watch` sets up a [`notify::RecommendedWatcher`] on `root` and maps the raw
//! notify events to [`WatchEvent`]s via `map_notify_event`.  The watcher thread
//! runs until the [`WatchStream`] is dropped (the channel closes, breaking the
//! producer loop).
//!
//! ## `read_dir` — unreadable individual entries
//!
//! When iterating a directory, entries that yield an `Err` from the OS
//! iterator are **skipped** (logged to stderr in debug builds) rather than
//! aborting the whole listing.  This mirrors the behaviour of file managers
//! and shells: a single unreadable entry should not hide all siblings.
//!
//! [`LineEnding`]: crate::LineEnding

use std::{
    fs,
    io::{self, Write as _},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{
    DirEntry, FileKind, FileRead, FileSystemProvider, FsError, Metadata, WatchEvent, WatchKind,
    WatchStream, MAX_OPEN_BYTES,
};

// ── Process-wide write counter (atomic-write temp names) ─────────────────────

/// Monotonically increasing counter used to generate unique temp-file names for
/// the atomic-write pattern.  A process-wide `u64` counter is sufficient: it
/// never wraps within a single process lifetime and requires no external crate
/// or system-clock call.
static WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

// ── Error-mapping helpers ─────────────────────────────────────────────────────

/// Map a `std::io::Error` to the appropriate [`FsError`] variant for `path`.
fn map_io(path: &Path, err: io::Error) -> FsError {
    match err.kind() {
        io::ErrorKind::NotFound => FsError::NotFound(path.to_path_buf()),
        io::ErrorKind::PermissionDenied => FsError::PermissionDenied(path.to_path_buf()),
        io::ErrorKind::AlreadyExists => FsError::AlreadyExists(path.to_path_buf()),
        _ => FsError::Io {
            path: path.to_path_buf(),
            message: err.to_string(),
        },
    }
}

/// Map a [`trash::Error`] to the appropriate [`FsError`] variant for `path`.
fn map_trash(path: &Path, err: trash::Error) -> FsError {
    match err {
        trash::Error::CouldNotAccess { .. } => FsError::PermissionDenied(path.to_path_buf()),
        trash::Error::TargetedRoot => FsError::PermissionDenied(path.to_path_buf()),
        // `trash::Error` does not directly expose NotFound; treat unknown
        // variants as generic IO errors.
        other => FsError::Io {
            path: path.to_path_buf(),
            message: other.to_string(),
        },
    }
}

// ── LocalFs ───────────────────────────────────────────────────────────────────

/// A [`FileSystemProvider`] backed by `std::fs`.
///
/// `LocalFs` is the production adapter; it is the **only** place in the
/// `lini-fs` crate that calls `std::fs` directly.  Tests should use
/// [`crate::InMemoryFs`] instead.
///
/// # Object safety
///
/// `Box<dyn FileSystemProvider> = Box::new(LocalFs::new())` is valid — see
/// [`FileSystemProvider`] for the object-safety contract.
#[derive(Debug, Clone)]
pub struct LocalFs;

impl LocalFs {
    /// Create a new `LocalFs` instance.
    ///
    /// The struct holds no state; it is cheap to clone.
    pub fn new() -> Self {
        LocalFs
    }
}

impl Default for LocalFs {
    fn default() -> Self {
        Self::new()
    }
}

impl FileSystemProvider for LocalFs {
    /// List the immediate children of `dir` (one level, no recursion).
    ///
    /// Symlinks are resolved with [`fs::metadata`] (following the link) so
    /// that a symlink-to-dir appears as [`FileKind::Dir`] and a
    /// symlink-to-file appears as [`FileKind::File`].  Symlinks whose target
    /// does not exist fall back to [`FileKind::File`].
    ///
    /// Individual entries that produce an OS error are **skipped** (logged to
    /// stderr in debug builds) rather than aborting the entire listing.
    fn read_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError> {
        // Guard: the path must exist and be a directory.
        let meta = fs::metadata(dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                FsError::NotFound(dir.to_path_buf())
            } else {
                map_io(dir, e)
            }
        })?;

        if !meta.is_dir() {
            return Err(FsError::NotADirectory(dir.to_path_buf()));
        }

        let read_iter = fs::read_dir(dir).map_err(|e| map_io(dir, e))?;

        let mut entries: Vec<DirEntry> = Vec::new();

        for result in read_iter {
            let raw_entry = match result {
                Ok(e) => e,
                Err(e) => {
                    // Skip unreadable entries; surface as a debug log so
                    // developers can diagnose permission issues in a test run.
                    #[cfg(debug_assertions)]
                    eprintln!(
                        "[lini-fs] read_dir: skipping unreadable entry in {:?}: {}",
                        dir, e
                    );
                    let _ = e; // suppress unused-variable warning in release
                    continue;
                }
            };

            let name = raw_entry.file_name().to_string_lossy().into_owned();

            // Resolve symlinks: stat the target to determine the real kind.
            let kind = resolve_kind(&raw_entry.path());

            entries.push(DirEntry { name, kind });
        }

        Ok(entries)
    }

    /// Read the file at `path`.
    ///
    /// Stats the file first.  If `len <= MAX_OPEN_BYTES` the bytes are read
    /// and validated as UTF-8 (strict — see module docs).  If `len >
    /// MAX_OPEN_BYTES` returns [`FileRead::Large { size }`] without reading
    /// the body (spec D12).
    fn read(&self, path: &Path) -> Result<FileRead, FsError> {
        // Stat first to detect directories and the large-file threshold.
        let meta = fs::metadata(path).map_err(|e| map_io(path, e))?;

        if meta.is_dir() {
            return Err(FsError::NotAFile(path.to_path_buf()));
        }

        let size = meta.len();

        if size > MAX_OPEN_BYTES {
            return Ok(FileRead::Large { size });
        }

        // Read the full contents.
        let bytes = fs::read(path).map_err(|e| map_io(path, e))?;

        // Validate UTF-8 strictly (see module-level doc for the rationale).
        let text = String::from_utf8(bytes).map_err(|e| FsError::Io {
            path: path.to_path_buf(),
            message: format!("file is not valid UTF-8: {e}"),
        })?;

        Ok(FileRead::Text(text))
    }

    /// Atomically write `bytes` to `path` (spec D11).
    ///
    /// Writes `bytes` verbatim to a hidden temp file in the **same directory**
    /// as `path`, calls `sync_all` for durability, then renames the temp over
    /// the target in a single atomic OS rename.  On any error the temp file is
    /// removed before the error is returned.
    ///
    /// # Temp-name uniqueness
    ///
    /// The temp name is `.<stem>.<counter>.tmp` where `<counter>` is drawn from
    /// a process-wide monotonic [`AtomicU64`].  This guarantees uniqueness even
    /// for concurrent writes to the same path within the same process — with no
    /// clock call and no external crate required in production code.
    ///
    /// # Bytes written verbatim
    ///
    /// Line-ending normalisation is the **caller's** responsibility.  The
    /// buffer-store (Task 10) serialises its rope with the file's detected
    /// [`LineEnding`] before calling `write`; `write` does not inspect or
    /// transform the bytes.
    ///
    /// [`AtomicU64`]: std::sync::atomic::AtomicU64
    /// [`LineEnding`]: crate::LineEnding
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError> {
        // Derive the parent directory.  If `path` has no parent component
        // (e.g. a bare filename with no directory) we use "."; the subsequent
        // `create` call will produce a NotFound if "." does not exist, which
        // is semantically correct.
        let dir = path.parent().unwrap_or_else(|| Path::new("."));

        // Build a unique, hidden temp name: .<stem>.<counter>.tmp
        let stem = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("file"));
        let seq = WRITE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{stem}.{seq}.tmp");
        let tmp_path = dir.join(&tmp_name);

        // Write the temp file.
        let result: Result<(), FsError> = (|| {
            let mut f = fs::File::create(&tmp_path).map_err(|e| map_io(&tmp_path, e))?;
            f.write_all(bytes).map_err(|e| map_io(&tmp_path, e))?;
            f.sync_all().map_err(|e| map_io(&tmp_path, e))?;
            Ok(())
        })();

        if let Err(e) = result {
            // Best-effort cleanup: do not shadow the original error.
            let _ = fs::remove_file(&tmp_path);
            return Err(e);
        }

        // Atomically rename temp over target.
        fs::rename(&tmp_path, path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            map_io(path, e)
        })
    }

    /// Create an empty file at `path`.
    ///
    /// Returns [`FsError::AlreadyExists`] when a file or directory already
    /// occupies `path`.  Uses `OpenOptions::create_new` to guarantee the
    /// "create or fail" semantic without a TOCTOU window.
    fn create_file(&self, path: &Path) -> Result<(), FsError> {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map(|_| ())
            .map_err(|e| map_io(path, e))
    }

    /// Create a directory at `path` (single level).
    ///
    /// Uses `std::fs::create_dir` (one level only — the parent must already
    /// exist).  Returns [`FsError::AlreadyExists`] when the directory already
    /// exists, consistent with `create_file`.
    fn create_dir(&self, path: &Path) -> Result<(), FsError> {
        fs::create_dir(path).map_err(|e| map_io(path, e))
    }

    /// Rename (move) `from` to `to`.
    ///
    /// Delegates to `std::fs::rename`, which is atomic on POSIX.  On POSIX,
    /// renaming onto an existing file replaces it; the tree model's collision
    /// guard handles the visual side.
    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsError> {
        fs::rename(from, to).map_err(|e| map_io(from, e))
    }

    /// Remove the file or directory at `path` by moving it to the system trash
    /// (spec D11).
    ///
    /// Delegates to the [`trash`] crate (`trash::delete`), which uses the
    /// platform's native trash mechanism (macOS Finder trash / Windows Recycle
    /// Bin / freedesktop.org Trash on Linux).  Moving to trash is reversible by
    /// the user, which is the spec D11 "safer UX" requirement.
    fn remove(&self, path: &Path) -> Result<(), FsError> {
        trash::delete(path).map_err(|e| map_trash(path, e))
    }

    /// Return metadata for the entry at `path`.
    fn metadata(&self, path: &Path) -> Result<Metadata, FsError> {
        let meta = fs::metadata(path).map_err(|e| map_io(path, e))?;

        let kind = if meta.is_dir() {
            FileKind::Dir
        } else {
            FileKind::File
        };

        let modified = meta.modified().ok();

        Ok(Metadata {
            len: meta.len(),
            modified,
            kind,
        })
    }

    /// Resolve `path` to its canonical, absolute form via `std::fs::canonicalize`.
    ///
    /// Resolves `.`, `..`, and symlinks by asking the OS.  The path **must
    /// exist**; a missing path produces [`FsError::NotFound`] (via `map_io`).
    fn canonicalize(&self, path: &Path) -> Result<std::path::PathBuf, FsError> {
        fs::canonicalize(path).map_err(|e| map_io(path, e))
    }

    /// Start watching `root` for changes.
    ///
    /// Sets up a recursive [`notify::RecommendedWatcher`] and spawns a thread
    /// that forwards raw notify events — mapped via [`map_notify_event`] — to the
    /// returned [`WatchStream`].  Dropping the `WatchStream` closes the channel
    /// which causes the watcher thread to exit cleanly.
    fn watch(&self, root: &Path) -> Result<WatchStream, FsError> {
        use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};

        let (stream, tx) = WatchStream::channel();
        let root_buf = root.to_path_buf();

        let (notify_tx, notify_rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();

        let mut watcher = RecommendedWatcher::new(
            move |res| {
                let _ = notify_tx.send(res);
            },
            Config::default(),
        )
        .map_err(|e| FsError::Io {
            path: root_buf.clone(),
            message: format!("notify init error: {e}"),
        })?;

        watcher
            .watch(root, RecursiveMode::Recursive)
            .map_err(|e| FsError::Io {
                path: root_buf.clone(),
                message: format!("notify watch error: {e}"),
            })?;

        std::thread::spawn(move || {
            // Keep the watcher alive until the thread exits.
            let _watcher = watcher;
            for result in &notify_rx {
                match result {
                    Ok(event) => {
                        for we in map_notify_event(event) {
                            if tx.send(we).is_err() {
                                return;
                            }
                        }
                    }
                    Err(_) => return,
                }
            }
        });

        Ok(stream)
    }
}

// ── Private helpers ───────────────────────────────────────────────────────────

/// Resolve the [`FileKind`] for an arbitrary path, following symlinks.
///
/// Policy (the disk seam's symlink contract — an intentional, documented
/// invariant, not an implicit one): [`fs::metadata`] follows symlinks, so a
/// symlink to a directory is reported as [`FileKind::Dir`] and a symlink to a
/// file as [`FileKind::File`]. On any resolution failure (broken link,
/// permission error) we fall back to [`FileKind::File`] — the safe default that
/// never expands a non-directory.
///
/// Confining traversal across a symlink whose target points *outside* the
/// workspace root is deliberately out of scope for v1: no out-of-tree expansion
/// happens here (the explorer only expands nodes already inside the arena), so
/// the follow-and-trust behavior is the intended seam contract and a sandbox is
/// a tracked future concern rather than a silent assumption.
fn resolve_kind(path: &Path) -> FileKind {
    // `fs::metadata` follows symlinks; `fs::symlink_metadata` does not.
    // We always want the resolved kind.
    match fs::metadata(path) {
        Ok(m) if m.is_dir() => FileKind::Dir,
        _ => FileKind::File,
    }
}

/// Map a `notify::Event` to zero or more [`WatchEvent`]s.
fn map_notify_event(event: notify::Event) -> Vec<WatchEvent> {
    use notify::EventKind;
    match event.kind {
        EventKind::Create(_) => event
            .paths
            .into_iter()
            .map(|p| WatchEvent {
                path: p,
                kind: WatchKind::Created,
            })
            .collect(),
        EventKind::Remove(_) => event
            .paths
            .into_iter()
            .map(|p| WatchEvent {
                path: p,
                kind: WatchKind::Removed,
            })
            .collect(),
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::Both)) => {
            // notify delivers `RenameMode::Both` as a single event with two paths:
            // paths[0] = source (old name), paths[1] = destination (new name).
            // We expose this as one WatchEvent::Renamed { from: paths[0], to: paths[1] }.
            // The outer `.path` field of WatchEvent is also set to paths[0] (the source)
            // for consistency with other event variants — callers that only read `.path`
            // see the pre-rename location.
            if event.paths.len() >= 2 {
                vec![WatchEvent {
                    path: event.paths[0].clone(),
                    kind: WatchKind::Renamed {
                        from: event.paths[0].clone(),
                        to: event.paths[1].clone(),
                    },
                }]
            } else {
                Vec::new()
            }
        }
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::From)) => {
            event
                .paths
                .into_iter()
                .map(|p| WatchEvent {
                    path: p.clone(),
                    kind: WatchKind::Removed,
                })
                .collect()
        }
        EventKind::Modify(notify::event::ModifyKind::Name(notify::event::RenameMode::To)) => event
            .paths
            .into_iter()
            .map(|p| WatchEvent {
                path: p,
                kind: WatchKind::Created,
            })
            .collect(),
        EventKind::Modify(_) => event
            .paths
            .into_iter()
            .map(|p| WatchEvent {
                path: p,
                kind: WatchKind::Modified,
            })
            .collect(),
        EventKind::Access(_) | EventKind::Other | EventKind::Any => Vec::new(),
    }
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::{fs as std_fs, path::PathBuf};

    // ── Temp-dir fixture ──────────────────────────────────────────────────────

    /// Create a uniquely-named temp directory under `std::env::temp_dir()` and
    /// return its path.  The returned guard cleans up on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(prefix: &str) -> Self {
            use std::time::{SystemTime, UNIX_EPOCH};
            // Use a combination of prefix + nanos for a unique name.
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0);
            // Include the thread id for parallel tests.
            let tid = format!("{:?}", std::thread::current().id()).replace(['(', ')', ' '], "_");
            let name = format!("lini_fs_test_{prefix}_{tid}_{nanos}");
            let path = std::env::temp_dir().join(name);
            std_fs::create_dir_all(&path).expect("create temp dir");
            TempDir(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            // Best-effort cleanup; ignore errors (e.g. on Windows with open handles).
            let _ = std_fs::remove_dir_all(&self.0);
        }
    }

    // ── read_dir tests ────────────────────────────────────────────────────────

    #[test]
    fn read_dir_lists_files_and_subdirs() {
        let tmp = TempDir::new("read_dir_basic");
        let dir = tmp.path();

        std_fs::write(dir.join("alpha.txt"), b"a").unwrap();
        std_fs::write(dir.join("beta.rs"), b"b").unwrap();
        std_fs::create_dir(dir.join("subdir")).unwrap();

        let fs = LocalFs::new();
        let entries = fs.read_dir(dir).unwrap();

        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(
            names.contains(&"alpha.txt"),
            "missing alpha.txt in {names:?}"
        );
        assert!(names.contains(&"beta.rs"), "missing beta.rs in {names:?}");
        assert!(names.contains(&"subdir"), "missing subdir in {names:?}");

        let subdir_entry = entries.iter().find(|e| e.name == "subdir").unwrap();
        assert_eq!(subdir_entry.kind, FileKind::Dir);

        let file_entry = entries.iter().find(|e| e.name == "alpha.txt").unwrap();
        assert_eq!(file_entry.kind, FileKind::File);
    }

    #[test]
    fn read_dir_nested_dir_is_one_level_only() {
        let tmp = TempDir::new("read_dir_one_level");
        let dir = tmp.path();

        std_fs::create_dir(dir.join("inner")).unwrap();
        std_fs::write(dir.join("inner").join("nested.txt"), b"x").unwrap();

        let fs = LocalFs::new();
        let entries = fs.read_dir(dir).unwrap();

        // "inner" is visible; "nested.txt" must NOT be visible at this level.
        assert_eq!(entries.len(), 1, "expected exactly one entry: {entries:?}");
        assert_eq!(entries[0].name, "inner");
        assert_eq!(entries[0].kind, FileKind::Dir);
    }

    #[test]
    fn read_dir_missing_path_returns_not_found() {
        let fs = LocalFs::new();
        let path = PathBuf::from("/tmp/__lini_fs_ghost_dir_that_cannot_exist_xyzzy__");
        let err = fs.read_dir(&path).unwrap_err();
        assert!(
            matches!(err, FsError::NotFound(_)),
            "expected NotFound, got {err:?}"
        );
    }

    #[test]
    fn read_dir_on_file_returns_not_a_directory() {
        let tmp = TempDir::new("read_dir_on_file");
        let file_path = tmp.path().join("plain.txt");
        std_fs::write(&file_path, b"hello").unwrap();

        let fs = LocalFs::new();
        let err = fs.read_dir(&file_path).unwrap_err();
        assert!(
            matches!(err, FsError::NotADirectory(_)),
            "expected NotADirectory, got {err:?}"
        );
    }

    // ── read tests ────────────────────────────────────────────────────────────

    #[test]
    fn read_small_file_returns_text_with_exact_bytes() {
        let tmp = TempDir::new("read_small");
        let path = tmp.path().join("hello.txt");
        std_fs::write(&path, b"hello world").unwrap();

        let fs = LocalFs::new();
        match fs.read(&path).unwrap() {
            FileRead::Text(s) => assert_eq!(s, "hello world"),
            FileRead::Large { .. } => panic!("expected Text, got Large"),
        }
    }

    #[test]
    fn read_missing_file_returns_not_found() {
        let fs = LocalFs::new();
        let path = PathBuf::from("/tmp/__lini_fs_ghost_file_xyzzy__.txt");
        let err = fs.read(&path).unwrap_err();
        assert!(
            matches!(err, FsError::NotFound(_)),
            "expected NotFound, got {err:?}"
        );
    }

    #[test]
    fn read_on_directory_returns_not_a_file() {
        let tmp = TempDir::new("read_on_dir");
        let fs = LocalFs::new();
        let err = fs.read(tmp.path()).unwrap_err();
        assert!(
            matches!(err, FsError::NotAFile(_)),
            "expected NotAFile, got {err:?}"
        );
    }

    /// Test the MAX_OPEN_BYTES boundary by writing a file that is exactly
    /// one byte over the threshold and asserting `Large` is returned.
    #[test]
    fn read_file_over_max_open_bytes_returns_large() {
        let tmp = TempDir::new("read_large");
        let path = tmp.path().join("big.bin");

        // MAX_OPEN_BYTES is 4 MiB (4 * 1024 * 1024 = 4_194_304).
        // Write one byte more than the cap.
        let size = MAX_OPEN_BYTES + 1;
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = std_fs::File::create(&path).unwrap();
            // Seek to (size - 1), write one zero byte → OS fills the hole.
            f.seek(SeekFrom::Start(size - 1)).unwrap();
            f.write_all(&[0u8]).unwrap();
        }

        let fs = LocalFs::new();
        match fs.read(&path).unwrap() {
            FileRead::Large { size: reported } => assert_eq!(reported, size),
            FileRead::Text(_) => panic!("expected Large, got Text"),
        }
    }

    #[test]
    fn read_non_utf8_file_returns_typed_error_not_panic() {
        let tmp = TempDir::new("read_non_utf8");
        let path = tmp.path().join("binary.bin");
        // Write invalid UTF-8 bytes.
        std_fs::write(&path, [0xFF, 0xFE, 0x00, 0x80]).unwrap();

        let fs = LocalFs::new();
        let err = fs.read(&path).unwrap_err();
        // Must be a typed FsError, not a panic.
        assert!(
            matches!(err, FsError::Io { .. }),
            "expected Io error for non-UTF-8, got {err:?}"
        );
    }

    // ── metadata tests ────────────────────────────────────────────────────────

    #[test]
    fn metadata_file_returns_correct_len_and_kind() {
        let tmp = TempDir::new("metadata_file");
        let path = tmp.path().join("data.txt");
        std_fs::write(&path, b"hello!").unwrap();

        let fs = LocalFs::new();
        let meta = fs.metadata(&path).unwrap();
        assert_eq!(meta.len, 6);
        assert_eq!(meta.kind, FileKind::File);
        assert!(meta.modified.is_some());
    }

    #[test]
    fn metadata_dir_returns_dir_kind() {
        let tmp = TempDir::new("metadata_dir");
        let fs = LocalFs::new();
        let meta = fs.metadata(tmp.path()).unwrap();
        assert_eq!(meta.kind, FileKind::Dir);
    }

    #[test]
    fn metadata_missing_path_returns_not_found() {
        let fs = LocalFs::new();
        let path = PathBuf::from("/tmp/__lini_fs_meta_ghost_xyzzy__");
        let err = fs.metadata(&path).unwrap_err();
        assert!(
            matches!(err, FsError::NotFound(_)),
            "expected NotFound, got {err:?}"
        );
    }

    // ── write (atomic) tests ──────────────────────────────────────────────────

    #[test]
    fn write_then_read_returns_exact_bytes() {
        let tmp = TempDir::new("write_read");
        let path = tmp.path().join("out.txt");

        let fs = LocalFs::new();
        fs.write(&path, b"hello, world!").unwrap();

        match fs.read(&path).unwrap() {
            FileRead::Text(s) => assert_eq!(s, "hello, world!"),
            FileRead::Large { .. } => panic!("expected Text"),
        }
    }

    #[test]
    fn write_overwrites_existing_file_with_full_content() {
        let tmp = TempDir::new("write_overwrite");
        let path = tmp.path().join("overwrite.txt");

        let fs = LocalFs::new();
        // First write
        fs.write(&path, b"first write - longer content").unwrap();
        // Second write with shorter content (tests no leftover bytes)
        fs.write(&path, b"second").unwrap();

        match fs.read(&path).unwrap() {
            FileRead::Text(s) => assert_eq!(s, "second"),
            FileRead::Large { .. } => panic!("expected Text"),
        }
    }

    #[test]
    fn write_leaves_no_tmp_files_in_directory() {
        let tmp = TempDir::new("write_no_tmp");
        let path = tmp.path().join("clean.txt");

        let fs = LocalFs::new();
        fs.write(&path, b"clean").unwrap();

        let entries = std_fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        // No .tmp files should remain
        let tmp_files: Vec<_> = entries.iter().filter(|n| n.ends_with(".tmp")).collect();
        assert!(
            tmp_files.is_empty(),
            "leftover .tmp files found: {tmp_files:?}"
        );
        // The target file must exist
        assert!(entries.contains(&String::from("clean.txt")));
    }

    #[test]
    fn write_missing_parent_dir_returns_fs_error() {
        let fs = LocalFs::new();
        let path = Path::new("/tmp/__lini_nonexistent_parent_xyzzy__/file.txt");
        let err = fs.write(path, b"bytes").unwrap_err();
        // Must be a typed FsError, not a panic.
        assert!(
            matches!(err, FsError::NotFound(_) | FsError::Io { .. }),
            "expected NotFound or Io error, got {err:?}"
        );
    }

    // ── create_file tests ─────────────────────────────────────────────────────

    #[test]
    fn create_file_makes_empty_file_visible_in_read_dir() {
        let tmp = TempDir::new("create_file");
        let path = tmp.path().join("new_file.txt");

        let fs = LocalFs::new();
        fs.create_file(&path).unwrap();

        let entries = fs.read_dir(tmp.path()).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert!(
            names.contains(&"new_file.txt"),
            "new_file.txt not found in {names:?}"
        );

        // File should be empty
        match fs.read(&path).unwrap() {
            FileRead::Text(s) => assert!(s.is_empty(), "expected empty file, got {s:?}"),
            FileRead::Large { .. } => panic!("unexpected Large for empty file"),
        }
    }

    #[test]
    fn create_file_already_exists_returns_already_exists_error() {
        let tmp = TempDir::new("create_file_exists");
        let path = tmp.path().join("exists.txt");
        std_fs::write(&path, b"content").unwrap();

        let fs = LocalFs::new();
        let err = fs.create_file(&path).unwrap_err();
        assert!(
            matches!(err, FsError::AlreadyExists(_)),
            "expected AlreadyExists, got {err:?}"
        );
    }

    // ── create_dir tests ──────────────────────────────────────────────────────

    #[test]
    fn create_dir_makes_dir_visible_as_dir_kind() {
        let tmp = TempDir::new("create_dir");
        let path = tmp.path().join("new_dir");

        let fs = LocalFs::new();
        fs.create_dir(&path).unwrap();

        let entries = fs.read_dir(tmp.path()).unwrap();
        let dir_entry = entries.iter().find(|e| e.name == "new_dir");
        assert!(dir_entry.is_some(), "new_dir not found in read_dir output");
        assert_eq!(dir_entry.unwrap().kind, FileKind::Dir);
    }

    #[test]
    fn create_dir_already_exists_returns_error() {
        let tmp = TempDir::new("create_dir_exists");
        let path = tmp.path().join("existing_dir");
        std_fs::create_dir(&path).unwrap();

        let fs = LocalFs::new();
        let err = fs.create_dir(&path).unwrap_err();
        // OS returns AlreadyExists for creating an existing dir.
        assert!(
            matches!(err, FsError::AlreadyExists(_) | FsError::Io { .. }),
            "expected AlreadyExists or Io, got {err:?}"
        );
    }

    // ── rename tests ──────────────────────────────────────────────────────────

    #[test]
    fn rename_moves_file_old_gone_new_present_with_content() {
        let tmp = TempDir::new("rename");
        let from = tmp.path().join("original.txt");
        let to = tmp.path().join("renamed.txt");
        std_fs::write(&from, b"content").unwrap();

        let fs = LocalFs::new();
        fs.rename(&from, &to).unwrap();

        // Old path must not exist.
        assert!(
            !from.exists(),
            "original path still exists after rename: {from:?}"
        );
        // New path must exist with the original content.
        match fs.read(&to).unwrap() {
            FileRead::Text(s) => assert_eq!(s, "content"),
            FileRead::Large { .. } => panic!("expected Text"),
        }
    }

    // ── remove tests ─────────────────────────────────────────────────────────

    #[test]
    fn remove_file_subsequent_read_returns_not_found() {
        let tmp = TempDir::new("remove_file");
        let path = tmp.path().join("to_remove.txt");
        std_fs::write(&path, b"bye").unwrap();

        let fs = LocalFs::new();
        fs.remove(&path).unwrap();

        let err = fs.read(&path).unwrap_err();
        assert!(
            matches!(err, FsError::NotFound(_)),
            "expected NotFound after remove, got {err:?}"
        );
    }

    #[test]
    fn remove_dir_removes_it() {
        let tmp = TempDir::new("remove_dir");
        let dir = tmp.path().join("to_remove_dir");
        std_fs::create_dir(&dir).unwrap();

        let fs = LocalFs::new();
        fs.remove(&dir).unwrap();

        assert!(
            !dir.exists(),
            "directory still exists after remove: {dir:?}"
        );
    }

    // ── LineEnding::detect tests ──────────────────────────────────────────────

    #[test]
    fn line_ending_detect_lf_text() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect("a\nb"), LineEnding::Lf);
    }

    #[test]
    fn line_ending_detect_crlf_text() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect("a\r\nb"), LineEnding::CrLf);
    }

    #[test]
    fn line_ending_detect_empty_returns_lf() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect(""), LineEnding::Lf);
    }

    #[test]
    fn line_ending_detect_no_break_returns_lf() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect("no line break here"), LineEnding::Lf);
    }

    #[test]
    fn line_ending_detect_mixed_uses_first_occurrence() {
        use crate::LineEnding;
        // \r\n appears before \n — CrLf wins
        assert_eq!(LineEnding::detect("a\r\nb\nc"), LineEnding::CrLf);
        // \n appears before \r\n — Lf wins
        assert_eq!(LineEnding::detect("a\nb\r\nc"), LineEnding::Lf);
    }

    // ── Object-safety compile test ────────────────────────────────────────────

    #[test]
    fn local_fs_is_object_safe() {
        let _: Box<dyn FileSystemProvider> = Box::new(LocalFs::new());
    }

    // ── canonicalize tests ────────────────────────────────────────────────────

    /// `canonicalize` collapses `dir/../dir/f` to the same path as `dir/f`.
    #[test]
    fn canonicalize_collapses_dot_dot() {
        let tmp = TempDir::new("canon_dot_dot");
        let dir = tmp.path();

        let file = dir.join("f.txt");
        std_fs::write(&file, b"x").unwrap();

        let via_dot_dot = dir
            .join("..")
            .join(dir.file_name().expect("tmpdir has a filename"))
            .join("f.txt");

        let fs = LocalFs::new();
        let canon_direct = fs.canonicalize(&file).unwrap();
        let canon_via = fs.canonicalize(&via_dot_dot).unwrap();

        assert_eq!(
            canon_direct, canon_via,
            "dir/f and dir/../dir/f must canonicalize to the same path"
        );
    }

    /// `canonicalize` resolves a symlink to the same path as the target.
    #[test]
    fn canonicalize_resolves_symlink() {
        let tmp = TempDir::new("canon_symlink");
        let dir = tmp.path();

        let target = dir.join("target.txt");
        std_fs::write(&target, b"hi").unwrap();

        let link = dir.join("link.txt");
        std::os::unix::fs::symlink("target.txt", &link).unwrap();

        let fs = LocalFs::new();
        let canon_target = fs.canonicalize(&target).unwrap();
        let canon_link = fs.canonicalize(&link).unwrap();

        assert_eq!(
            canon_target, canon_link,
            "symlink must canonicalize to the same path as its target"
        );
    }

    /// `canonicalize` returns `FsError::NotFound` for a missing path.
    #[test]
    fn canonicalize_missing_path_returns_not_found() {
        let fs = LocalFs::new();
        let path = PathBuf::from("/tmp/__lini_canon_ghost_xyzzy__.txt");
        let err = fs.canonicalize(&path).unwrap_err();
        assert!(
            matches!(err, FsError::NotFound(_) | FsError::Io { .. }),
            "expected NotFound or Io for missing path, got {err:?}"
        );
    }
}

// ── Watch tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod watch_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::time::Duration;

    #[test]
    fn watch_returns_ok_for_existing_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let fs = LocalFs::new();
        let result = fs.watch(tmp.path());
        assert!(
            result.is_ok(),
            "watch should succeed on existing dir: {result:?}"
        );
    }

    #[test]
    fn dropping_watch_stream_stops_watcher() {
        let tmp = tempfile::tempdir().unwrap();
        let fs = LocalFs::new();
        let stream = fs.watch(tmp.path()).unwrap();
        drop(stream);
        // Should not panic — just verifying clean shutdown.
    }

    /// A real write under a watched dir delivers at least one event within a generous,
    /// CI-safe timeout. `notify` delivery is platform-dependent, so we assert "an event
    /// affecting our file arrives", not an exact kind/count (mirrors config's gated test).
    #[test]
    fn watch_create_remove_sends_events() {
        let tmp = tempfile::tempdir().unwrap();
        let fs = LocalFs::new();
        let stream = fs.watch(tmp.path()).unwrap();

        // Let the watcher initialize before mutating (matches config's 150 ms warm-up).
        std::thread::sleep(Duration::from_millis(150));

        let file_path = tmp.path().join("test.txt");
        std::fs::write(&file_path, b"hello").unwrap();

        // Drain up to a few events within the window; assert one names our file.
        let mut saw_our_file = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            match stream.recv_timeout(Duration::from_secs(1)) {
                Some(ev) if ev.path.ends_with("test.txt") => {
                    saw_our_file = true;
                    break;
                }
                Some(_) => continue, // an unrelated event; keep draining
                None => continue,    // this 1s slice was dry; retry until the 5s deadline
            }
        }
        assert!(
            saw_our_file,
            "watcher must deliver an event for the created file within the timeout"
        );
    }
}

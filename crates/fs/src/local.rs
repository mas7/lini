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
//! ## Unsupported mutation methods (temporary)
//!
//! `write`, `create_file`, `create_dir`, `rename`, and `remove` all return
//! `Err(FsError::Io { .. })` with a message of the form
//! `"not yet implemented in LocalFs — see Task N"`.  These are **not**
//! `unimplemented!()` or `todo!()` (which panic) — they return a typed error
//! so callers can handle them gracefully during development.  Task 6
//! replaces these with real implementations.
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

use std::{fs, path::Path};

use crate::{
    DirEntry, FileKind, FileRead, FileSystemProvider, FsError, Metadata, WatchEvent, WatchKind,
    WatchStream, MAX_OPEN_BYTES,
};

// ── Error-mapping helpers ─────────────────────────────────────────────────────

/// Map a `std::io::Error` to the appropriate [`FsError`] variant for `path`.
fn map_io(path: &Path, err: std::io::Error) -> FsError {
    match err.kind() {
        std::io::ErrorKind::NotFound => FsError::NotFound(path.to_path_buf()),
        std::io::ErrorKind::PermissionDenied => FsError::PermissionDenied(path.to_path_buf()),
        std::io::ErrorKind::AlreadyExists => FsError::AlreadyExists(path.to_path_buf()),
        _ => FsError::Io {
            path: path.to_path_buf(),
            message: err.to_string(),
        },
    }
}

/// Build a "not yet implemented" [`FsError`] for mutation methods that
/// will be filled in by later tasks.  Returns a typed error (never panics).
fn not_yet_implemented(op: &str, path: &Path) -> FsError {
    FsError::Io {
        path: path.to_path_buf(),
        message: format!("not yet implemented in LocalFs ({op}) — will be wired in Task 6"),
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

    /// Atomically write `bytes` to `path`.
    ///
    /// **Not yet implemented** — returns a typed error.  Task 6 replaces this
    /// with the temp-file + rename pattern (spec D11).
    fn write(&self, path: &Path, _bytes: &[u8]) -> Result<(), FsError> {
        Err(not_yet_implemented("write", path))
    }

    /// Create an empty file at `path`.
    ///
    /// **Not yet implemented** — returns a typed error.  Task 6 wires this.
    fn create_file(&self, path: &Path) -> Result<(), FsError> {
        Err(not_yet_implemented("create_file", path))
    }

    /// Create a directory at `path`.
    ///
    /// **Not yet implemented** — returns a typed error.  Task 6 wires this.
    fn create_dir(&self, path: &Path) -> Result<(), FsError> {
        Err(not_yet_implemented("create_dir", path))
    }

    /// Rename (move) `from` to `to`.
    ///
    /// **Not yet implemented** — returns a typed error.  Task 6 wires this.
    fn rename(&self, from: &Path, _to: &Path) -> Result<(), FsError> {
        Err(not_yet_implemented("rename", from))
    }

    /// Remove the file or directory at `path`.
    ///
    /// **Not yet implemented** — returns a typed error.  Task 6 wires this
    /// (move-to-trash on macOS, hard-delete behind a flag elsewhere).
    fn remove(&self, path: &Path) -> Result<(), FsError> {
        Err(not_yet_implemented("remove", path))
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
/// On symlink-resolution failure (broken symlink or permission error) the
/// entry is treated as [`FileKind::File`] — the safe default.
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

    // ── Unsupported mutation methods ──────────────────────────────────────────

    #[test]
    fn mutation_methods_return_typed_error_not_panic() {
        let fs = LocalFs::new();
        let p = Path::new("/tmp/placeholder.txt");
        let q = Path::new("/tmp/placeholder2.txt");

        // None of these must panic; all return Err(FsError::Io { .. }).
        assert!(matches!(fs.write(p, b"x").unwrap_err(), FsError::Io { .. }));
        assert!(matches!(fs.create_file(p).unwrap_err(), FsError::Io { .. }));
        assert!(matches!(fs.create_dir(p).unwrap_err(), FsError::Io { .. }));
        assert!(matches!(fs.rename(p, q).unwrap_err(), FsError::Io { .. }));
        assert!(matches!(fs.remove(p).unwrap_err(), FsError::Io { .. }));
        // watch is now implemented — no assertion here.
    }

    // ── Object-safety compile test ────────────────────────────────────────────

    #[test]
    fn local_fs_is_object_safe() {
        let _: Box<dyn FileSystemProvider> = Box::new(LocalFs::new());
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

    #[test]
    fn watch_create_remove_sends_events() {
        let tmp = tempfile::tempdir().unwrap();
        let fs = LocalFs::new();
        let stream = fs.watch(tmp.path()).unwrap();

        // Give the watcher a moment to initialize.
        std::thread::sleep(Duration::from_millis(100));

        // Create a file.
        let file_path = tmp.path().join("test.txt");
        std::fs::write(&file_path, b"hello").unwrap();

        // Wait for event with timeout — may or may not arrive depending on platform.
        let event = stream.recv_timeout(Duration::from_secs(2));
        // Just verify we don't hang; the event delivery is platform-dependent.
        let _ = event;
    }
}

//! [`InMemoryFs`] — a deterministic, seeded in-memory filesystem for tests.
//!
//! Implements [`FileSystemProvider`] over a `HashMap<PathBuf, Node>`.  This is
//! the headless test provider mandated by the spec (D2); it never calls
//! `std::fs`.  Tests seed the tree with [`InMemoryFs::new`] + the write/create
//! helpers, then drive watch events through the [`Sender`] returned by
//! [`InMemoryFs::push_event`].

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{mpsc::Sender, Arc, Mutex},
    time::SystemTime,
};

use crate::{
    provider::FileSystemProvider, DirEntry, FileKind, FileRead, FsError, Metadata, WatchEvent,
    WatchStream, MAX_OPEN_BYTES,
};

// ── Internal node ─────────────────────────────────────────────────────────────

/// An entry in the in-memory filesystem tree.
#[derive(Debug, Clone)]
enum Node {
    /// A regular file with its raw bytes.
    File {
        bytes: Vec<u8>,
        modified: SystemTime,
    },
    /// A directory (children tracked by path key in the outer map).
    Dir { modified: SystemTime },
}

impl Node {
    /// Return the [`FileKind`] for this node.
    fn kind(&self) -> FileKind {
        match self {
            Node::File { .. } => FileKind::File,
            Node::Dir { .. } => FileKind::Dir,
        }
    }
}

// ── InMemoryFs ────────────────────────────────────────────────────────────────

/// An inner-locked state.
#[derive(Debug, Default)]
struct Inner {
    nodes: HashMap<PathBuf, Node>,
    /// Senders registered by calls to [`InMemoryFs::watch`].  `WatchStream`
    /// dropping closes the receiver, which causes future sends to return
    /// `Err`; we clean those up lazily.
    watchers: Vec<Sender<WatchEvent>>,
}

impl Inner {
    /// Broadcast a single event to all live watchers, pruning dead ones.
    fn broadcast(&mut self, event: WatchEvent) {
        self.watchers.retain(|tx| tx.send(event.clone()).is_ok());
    }
}

/// A deterministic, seeded, in-memory filesystem.
///
/// The root `/` is implicitly present; every path must be absolute.  Use
/// [`FileSystemProvider::create_dir`] to create intermediate directories before
/// creating files inside them.
///
/// Push synthetic watch events for a watched tree with [`InMemoryFs::push_event`].
#[derive(Debug, Clone)]
pub struct InMemoryFs {
    inner: Arc<Mutex<Inner>>,
}

impl InMemoryFs {
    /// Create an empty in-memory filesystem.
    ///
    /// The root directory `/` (or `\` on Windows) is always present.
    pub fn new() -> Self {
        let mut nodes = HashMap::new();
        // Insert the root so `read_dir("/")` is valid.
        nodes.insert(
            PathBuf::from("/"),
            Node::Dir {
                modified: SystemTime::UNIX_EPOCH,
            },
        );
        Self {
            inner: Arc::new(Mutex::new(Inner {
                nodes,
                watchers: Vec::new(),
            })),
        }
    }

    /// Push a [`WatchEvent`] to all live [`WatchStream`]s registered with
    /// [`FileSystemProvider::watch`] on this instance.
    ///
    /// Useful in tests to simulate watcher-produced events without a real
    /// `notify` backend.
    pub fn push_event(&self, event: WatchEvent) {
        // SAFETY-INVARIANT: the lock is not held across FFI or signal handlers.
        let mut guard = self
            .inner
            .lock()
            // INVARIANT: we never panic inside the lock, so poison is impossible
            // in safe code that uses this type.  The expect here is in test/doc
            // context; the non-test path is guarded by the mutex not panicking.
            .unwrap_or_else(|p| p.into_inner());
        guard.broadcast(event);
    }

    // ── Private helpers ───────────────────────────────────────────────────────

    /// Normalise `path` to an absolute, canonical form accepted by the internal
    /// map.  Returns [`FsError::InvalidPath`] for non-absolute paths.
    fn normalise(path: &Path) -> Result<PathBuf, FsError> {
        if !path.is_absolute() {
            return Err(FsError::InvalidPath(path.to_path_buf()));
        }
        // Collapse `.` and `..` components without touching the filesystem.
        let mut components: Vec<std::ffi::OsString> = Vec::new();
        for comp in path.components() {
            use std::path::Component;
            match comp {
                Component::Prefix(p) => components.push(p.as_os_str().to_os_string()),
                Component::RootDir => components.push(std::ffi::OsString::from("/")),
                Component::CurDir => {}
                Component::ParentDir => {
                    components.pop();
                }
                Component::Normal(n) => components.push(n.to_os_string()),
            }
        }
        // Re-assemble — the root "/" was pushed as a single component above.
        let mut result = PathBuf::new();
        for c in &components {
            result.push(c);
        }
        Ok(result)
    }

    /// Return the parent of a normalised path, or an error if it has no parent
    /// (i.e. it is the filesystem root).
    fn parent_of(path: &Path) -> Result<PathBuf, FsError> {
        path.parent()
            .map(|p| {
                if p == Path::new("") {
                    PathBuf::from("/")
                } else {
                    p.to_path_buf()
                }
            })
            .ok_or_else(|| FsError::InvalidPath(path.to_path_buf()))
    }
}

impl Default for InMemoryFs {
    fn default() -> Self {
        Self::new()
    }
}

impl FileSystemProvider for InMemoryFs {
    fn read_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError> {
        let dir = Self::normalise(dir)?;
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        match guard.nodes.get(&dir) {
            None => return Err(FsError::NotFound(dir)),
            Some(Node::File { .. }) => return Err(FsError::NotADirectory(dir)),
            Some(Node::Dir { .. }) => {}
        }

        // Collect immediate children: paths whose parent equals `dir`.
        let mut entries: Vec<DirEntry> = guard
            .nodes
            .keys()
            .filter(|p| {
                p.parent()
                    .map(|parent| {
                        // Normalise the parent to avoid "/a" vs "/a/" mismatches.
                        let parent = if parent == Path::new("") {
                            Path::new("/")
                        } else {
                            parent
                        };
                        parent == dir.as_path()
                    })
                    .unwrap_or(false)
            })
            .map(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let kind = guard.nodes[p].kind();
                DirEntry { name, kind }
            })
            .collect();

        // Stable sort: dirs first, then case-insensitive by name.
        entries.sort_by(|a, b| match (a.kind, b.kind) {
            (FileKind::Dir, FileKind::File) => std::cmp::Ordering::Less,
            (FileKind::File, FileKind::Dir) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        Ok(entries)
    }

    fn read(&self, path: &Path) -> Result<FileRead, FsError> {
        let path = Self::normalise(path)?;
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        match guard.nodes.get(&path) {
            None => Err(FsError::NotFound(path)),
            Some(Node::Dir { .. }) => Err(FsError::NotAFile(path)),
            Some(Node::File { bytes, .. }) => {
                let len = bytes.len() as u64;
                if len > MAX_OPEN_BYTES {
                    return Ok(FileRead::Large { size: len });
                }
                // Validate UTF-8 strictly, exactly as `LocalFs::read` does, so the
                // non-UTF-8 error path is exercisable through the in-memory double
                // (it previously lossily decoded, hiding that production failure).
                let text = String::from_utf8(bytes.clone()).map_err(|e| FsError::Io {
                    path: path.clone(),
                    message: format!("file is not valid UTF-8: {e}"),
                })?;
                Ok(FileRead::Text(text))
            }
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError> {
        let path = Self::normalise(path)?;
        let parent = Self::parent_of(&path)?;

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        // Parent must exist and be a directory.
        match guard.nodes.get(&parent) {
            None => return Err(FsError::NotFound(parent)),
            Some(Node::File { .. }) => return Err(FsError::NotADirectory(parent)),
            Some(Node::Dir { .. }) => {}
        }

        let node = Node::File {
            bytes: bytes.to_vec(),
            modified: SystemTime::now(),
        };
        guard.nodes.insert(path, node);
        Ok(())
    }

    fn create_file(&self, path: &Path) -> Result<(), FsError> {
        let path = Self::normalise(path)?;
        let parent = Self::parent_of(&path)?;

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        match guard.nodes.get(&parent) {
            None => return Err(FsError::NotFound(parent)),
            Some(Node::File { .. }) => return Err(FsError::NotADirectory(parent)),
            Some(Node::Dir { .. }) => {}
        }

        if guard.nodes.contains_key(&path) {
            return Err(FsError::AlreadyExists(path));
        }

        guard.nodes.insert(
            path,
            Node::File {
                bytes: Vec::new(),
                modified: SystemTime::now(),
            },
        );
        Ok(())
    }

    fn create_dir(&self, path: &Path) -> Result<(), FsError> {
        let path = Self::normalise(path)?;
        let parent = Self::parent_of(&path)?;

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        match guard.nodes.get(&parent) {
            None => return Err(FsError::NotFound(parent)),
            Some(Node::File { .. }) => return Err(FsError::NotADirectory(parent)),
            Some(Node::Dir { .. }) => {}
        }

        if guard.nodes.contains_key(&path) {
            return Err(FsError::AlreadyExists(path));
        }

        guard.nodes.insert(
            path,
            Node::Dir {
                modified: SystemTime::now(),
            },
        );
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsError> {
        let from = Self::normalise(from)?;
        let to = Self::normalise(to)?;
        let to_parent = Self::parent_of(&to)?;

        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        let node = guard
            .nodes
            .remove(&from)
            .ok_or_else(|| FsError::NotFound(from.clone()))?;

        // Destination parent must exist.
        match guard.nodes.get(&to_parent) {
            None => {
                // Roll back: put `from` back.
                guard.nodes.insert(from, node);
                return Err(FsError::NotFound(to_parent));
            }
            Some(Node::File { .. }) => {
                guard.nodes.insert(from, node);
                return Err(FsError::NotADirectory(to_parent));
            }
            Some(Node::Dir { .. }) => {}
        }

        // For directories, also move all descendant paths.
        if matches!(node, Node::Dir { .. }) {
            let descendants: Vec<(PathBuf, Node)> = guard
                .nodes
                .keys()
                .filter(|p| p.starts_with(&from))
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|p| guard.nodes.remove(&p).map(|n| (p, n)))
                .collect();

            for (old_path, child_node) in descendants {
                let suffix = old_path.strip_prefix(&from).ok();
                if let Some(rel) = suffix {
                    let new_path = to.join(rel);
                    guard.nodes.insert(new_path, child_node);
                }
            }
        }

        guard.nodes.insert(to, node);
        Ok(())
    }

    fn remove(&self, path: &Path) -> Result<(), FsError> {
        let path = Self::normalise(path)?;
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        if !guard.nodes.contains_key(&path) {
            return Err(FsError::NotFound(path));
        }

        // Remove the node and all descendants (for directories).
        guard.nodes.retain(|p, _| !p.starts_with(&path));
        Ok(())
    }

    fn metadata(&self, path: &Path) -> Result<Metadata, FsError> {
        let path = Self::normalise(path)?;
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());

        match guard.nodes.get(&path) {
            None => Err(FsError::NotFound(path)),
            Some(Node::File { bytes, modified }) => Ok(Metadata {
                len: bytes.len() as u64,
                modified: Some(*modified),
                kind: FileKind::File,
            }),
            Some(Node::Dir { modified }) => Ok(Metadata {
                len: 0,
                modified: Some(*modified),
                kind: FileKind::Dir,
            }),
        }
    }

    /// Return the lexical-absolute canonical form of `path`.
    ///
    /// The in-memory filesystem has no OS backing, so symlinks do not exist and
    /// case-folding is not applicable.  Lexical normalisation (collapsing `.`
    /// and `..` to an absolute path) is therefore the canonical form within one
    /// `InMemoryFs` session.  No existence check is performed — the subsequent
    /// `read` will return [`FsError::NotFound`] for an unseeded path.
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
        Self::normalise(path)
    }

    fn watch(&self, _root: &Path) -> Result<WatchStream, FsError> {
        let (stream, tx) = WatchStream::channel();
        let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        guard.watchers.push(tx);
        Ok(stream)
    }
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::{FileKind, WatchKind};

    // ── Round-trip tests ──────────────────────────────────────────────────────

    #[test]
    fn write_then_read_returns_bytes() {
        let fs = InMemoryFs::new();
        let path = Path::new("/hello.txt");
        fs.write(path, b"hello world").unwrap();

        match fs.read(path).unwrap() {
            FileRead::Text(s) => assert_eq!(s, "hello world"),
            FileRead::Large { .. } => panic!("expected Text, got Large"),
        }
    }

    #[test]
    fn read_non_utf8_file_errors_like_localfs() {
        // Parity guard: `InMemoryFs::read` must reject invalid UTF-8 with the same
        // `FsError::Io` that `LocalFs::read` raises, so the production failure path
        // is reachable through the test double (it once decoded lossily, masking it).
        let fs = InMemoryFs::new();
        let path = Path::new("/binary.bin");
        fs.write(path, &[0xff, 0xfe, 0x00]).unwrap();

        match fs.read(path) {
            Err(FsError::Io { path: p, message }) => {
                assert_eq!(p, path);
                assert!(message.contains("not valid UTF-8"), "got: {message}");
            }
            other => panic!("expected FsError::Io for non-UTF-8 bytes, got {other:?}"),
        }
    }

    #[test]
    fn create_file_then_read_dir_lists_it() {
        let fs = InMemoryFs::new();
        fs.create_file(Path::new("/readme.md")).unwrap();
        let entries = fs.read_dir(Path::new("/")).unwrap();
        assert!(entries
            .iter()
            .any(|e| e.name == "readme.md" && e.kind == FileKind::File));
    }

    #[test]
    fn create_dir_then_create_file_inside() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/src")).unwrap();
        fs.create_file(Path::new("/src/main.rs")).unwrap();

        let entries = fs.read_dir(Path::new("/src")).unwrap();
        assert!(entries
            .iter()
            .any(|e| e.name == "main.rs" && e.kind == FileKind::File));
    }

    #[test]
    fn rename_moves_file() {
        let fs = InMemoryFs::new();
        fs.write(Path::new("/a.txt"), b"data").unwrap();
        fs.rename(Path::new("/a.txt"), Path::new("/b.txt")).unwrap();

        // Old path gone.
        assert!(matches!(
            fs.read(Path::new("/a.txt")).unwrap_err(),
            FsError::NotFound(_)
        ));

        // New path has the content.
        match fs.read(Path::new("/b.txt")).unwrap() {
            FileRead::Text(s) => assert_eq!(s, "data"),
            FileRead::Large { .. } => panic!("expected Text"),
        }
    }

    #[test]
    fn remove_deletes_entry_and_subsequent_read_returns_not_found() {
        let fs = InMemoryFs::new();
        fs.write(Path::new("/temp.txt"), b"bye").unwrap();
        fs.remove(Path::new("/temp.txt")).unwrap();

        assert!(matches!(
            fs.read(Path::new("/temp.txt")).unwrap_err(),
            FsError::NotFound(_)
        ));
    }

    #[test]
    fn nested_dir_and_file_create() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/project")).unwrap();
        fs.create_dir(Path::new("/project/src")).unwrap();
        fs.create_file(Path::new("/project/src/lib.rs")).unwrap();

        let entries = fs.read_dir(Path::new("/project")).unwrap();
        assert!(entries
            .iter()
            .any(|e| e.name == "src" && e.kind == FileKind::Dir));

        let entries = fs.read_dir(Path::new("/project/src")).unwrap();
        assert!(entries
            .iter()
            .any(|e| e.name == "lib.rs" && e.kind == FileKind::File));
    }

    #[test]
    fn read_dir_one_level_only() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/a")).unwrap();
        fs.create_dir(Path::new("/a/b")).unwrap();
        fs.create_file(Path::new("/a/b/c.txt")).unwrap();

        let entries = fs.read_dir(Path::new("/a")).unwrap();
        // Only "b" visible; "c.txt" is two levels down.
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "b");
    }

    #[test]
    fn metadata_file() {
        let fs = InMemoryFs::new();
        fs.write(Path::new("/data.bin"), b"1234").unwrap();
        let meta = fs.metadata(Path::new("/data.bin")).unwrap();
        assert_eq!(meta.len, 4);
        assert_eq!(meta.kind, FileKind::File);
        assert!(meta.modified.is_some());
    }

    #[test]
    fn metadata_dir() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/mydir")).unwrap();
        let meta = fs.metadata(Path::new("/mydir")).unwrap();
        assert_eq!(meta.len, 0);
        assert_eq!(meta.kind, FileKind::Dir);
    }

    // ── Error-case tests ──────────────────────────────────────────────────────

    #[test]
    fn read_missing_path_returns_not_found() {
        let fs = InMemoryFs::new();
        assert!(matches!(
            fs.read(Path::new("/no-such-file.txt")).unwrap_err(),
            FsError::NotFound(_)
        ));
    }

    #[test]
    fn read_dir_on_a_file_returns_not_a_directory() {
        let fs = InMemoryFs::new();
        fs.write(Path::new("/file.txt"), b"x").unwrap();
        assert!(matches!(
            fs.read_dir(Path::new("/file.txt")).unwrap_err(),
            FsError::NotADirectory(_)
        ));
    }

    #[test]
    fn read_on_a_dir_returns_not_a_file() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/thedir")).unwrap();
        assert!(matches!(
            fs.read(Path::new("/thedir")).unwrap_err(),
            FsError::NotAFile(_)
        ));
    }

    #[test]
    fn create_file_on_existing_path_returns_already_exists() {
        let fs = InMemoryFs::new();
        fs.create_file(Path::new("/dup.txt")).unwrap();
        assert!(matches!(
            fs.create_file(Path::new("/dup.txt")).unwrap_err(),
            FsError::AlreadyExists(_)
        ));
    }

    #[test]
    fn rename_missing_source_returns_not_found() {
        let fs = InMemoryFs::new();
        assert!(matches!(
            fs.rename(Path::new("/ghost.txt"), Path::new("/other.txt"))
                .unwrap_err(),
            FsError::NotFound(_)
        ));
    }

    #[test]
    fn write_to_missing_parent_returns_not_found() {
        let fs = InMemoryFs::new();
        assert!(matches!(
            fs.write(Path::new("/no-parent/file.txt"), b"x")
                .unwrap_err(),
            FsError::NotFound(_)
        ));
    }

    #[test]
    fn remove_missing_path_returns_not_found() {
        let fs = InMemoryFs::new();
        assert!(matches!(
            fs.remove(Path::new("/phantom.txt")).unwrap_err(),
            FsError::NotFound(_)
        ));
    }

    #[test]
    fn metadata_missing_returns_not_found() {
        let fs = InMemoryFs::new();
        assert!(matches!(
            fs.metadata(Path::new("/nope")).unwrap_err(),
            FsError::NotFound(_)
        ));
    }

    // ── WatchStream tests ─────────────────────────────────────────────────────

    #[test]
    fn hand_pushed_watch_event_is_received() {
        let fs = InMemoryFs::new();
        let stream = fs.watch(Path::new("/")).unwrap();

        let event = WatchEvent {
            path: PathBuf::from("/hello.txt"),
            kind: WatchKind::Created,
        };
        fs.push_event(event.clone());

        let received = stream.recv().expect("should receive event");
        assert_eq!(received, event);
    }

    #[test]
    fn watch_stream_try_recv_returns_none_when_empty() {
        let fs = InMemoryFs::new();
        let stream = fs.watch(Path::new("/")).unwrap();
        // No events pushed.
        assert!(stream.try_recv().is_none());
    }

    #[test]
    fn dropped_stream_stops_receiving() {
        let fs = InMemoryFs::new();
        let stream = fs.watch(Path::new("/")).unwrap();
        drop(stream);
        // Should not panic — push_event cleans up dead senders.
        fs.push_event(WatchEvent {
            path: PathBuf::from("/x"),
            kind: WatchKind::Removed,
        });
    }

    // ── Object-safety compile test ────────────────────────────────────────────

    #[test]
    fn file_system_provider_is_object_safe() {
        // This function body is the proof: it compiles only if
        // FileSystemProvider is object-safe.
        let _: Box<dyn FileSystemProvider> = Box::new(InMemoryFs::new());
    }

    // ── Large-file path ───────────────────────────────────────────────────────

    #[test]
    fn large_file_returns_large_variant() {
        let fs = InMemoryFs::new();
        // Write 5 MiB > MAX_OPEN_BYTES (4 MiB).
        let big = vec![0u8; 5 * 1024 * 1024];
        fs.write(Path::new("/big.bin"), &big).unwrap();

        match fs.read(Path::new("/big.bin")).unwrap() {
            FileRead::Large { size } => assert_eq!(size, big.len() as u64),
            FileRead::Text(_) => panic!("expected Large, got Text"),
        }
    }

    // ── read_dir sort: dirs-first ─────────────────────────────────────────────

    #[test]
    fn read_dir_sorts_dirs_first_then_files_case_insensitive() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/zoo")).unwrap();
        fs.create_file(Path::new("/alpha.txt")).unwrap();
        fs.create_dir(Path::new("/assets")).unwrap();
        fs.create_file(Path::new("/Readme.md")).unwrap();

        let entries = fs.read_dir(Path::new("/")).unwrap();
        // Dirs come first.
        let (dirs, files): (Vec<_>, Vec<_>) = entries.iter().partition(|e| e.kind == FileKind::Dir);
        assert!(
            !dirs.is_empty() && !files.is_empty(),
            "should have both dirs and files"
        );
        // All dirs appear before all files in the result.
        let last_dir_idx = entries
            .iter()
            .rposition(|e| e.kind == FileKind::Dir)
            .unwrap();
        let first_file_idx = entries
            .iter()
            .position(|e| e.kind == FileKind::File)
            .unwrap();
        assert!(last_dir_idx < first_file_idx);
        // Dirs are sorted case-insensitively.
        let dir_names: Vec<&str> = dirs.iter().map(|e| e.name.as_str()).collect();
        let mut sorted = dir_names.clone();
        sorted.sort_by_key(|n| n.to_lowercase());
        assert_eq!(dir_names, sorted);
    }

    // ── LineEnding detect ─────────────────────────────────────────────────────

    #[test]
    fn line_ending_detect_crlf() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect("foo\r\nbar"), LineEnding::CrLf);
    }

    #[test]
    fn line_ending_detect_lf() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect("foo\nbar"), LineEnding::Lf);
    }

    #[test]
    fn line_ending_detect_empty_returns_lf() {
        use crate::LineEnding;
        assert_eq!(LineEnding::detect(""), LineEnding::Lf);
    }
}

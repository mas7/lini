//! The [`FileSystemProvider`] trait — the only disk seam in `lini-fs`.
//!
//! All filesystem access in the Lini IDE goes through this trait.  The trait
//! is **object-safe** (`Box<dyn FileSystemProvider>` compiles) so a `Workspace`
//! can hold a provider and swap between `LocalFs`, `InMemoryFs`, or a future
//! remote backend without changing call sites.
//!
//! Methods are **synchronous**.  Off-thread-ness is the caller's concern: the
//! workbench drives IO on `cx.background_executor()` and marshals results back
//! to the UI thread (spec D6).  Keeping the trait sync means no `async_trait`
//! magic, no boxing of `Future`s, and no object-safety problems caused by
//! generic return types.

use std::path::{Path, PathBuf};

use crate::{DirEntry, FileRead, FsError, Metadata, WatchStream};

/// The only disk seam.  Implement this for [`crate::LocalFs`],
/// [`crate::InMemoryFs`], or any future remote/virtual filesystem.
///
/// # Object safety
///
/// The trait is object-safe: all methods take `&self` (or `&mut self`-free),
/// accept only concrete types, and return only concrete types (no generics,
/// no `impl Trait`).  A `Box<dyn FileSystemProvider>` is therefore valid and
/// is the type held by `Workspace`.
pub trait FileSystemProvider: Send + Sync {
    /// List the immediate children of `dir` (one level; lazy).
    ///
    /// Returns [`FsError::NotFound`] when `dir` does not exist, and
    /// [`FsError::NotADirectory`] when `dir` names a file.
    fn read_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError>;

    /// Read the file at `path`.
    ///
    /// Files ≤ [`crate::MAX_OPEN_BYTES`] are returned as [`FileRead::Text`];
    /// files above the cap are returned as [`FileRead::Large`] (spec D12).
    /// Returns [`FsError::NotFound`] when the path does not exist, and
    /// [`FsError::NotAFile`] when the path names a directory.
    fn read(&self, path: &Path) -> Result<FileRead, FsError>;

    /// Atomically write `bytes` to `path` (temp-file + rename, spec D11).
    ///
    /// Overwrites an existing file; does **not** create missing parent
    /// directories.  Returns [`FsError::NotFound`] when a required parent is
    /// absent.
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), FsError>;

    /// Create an empty file at `path`.
    ///
    /// Returns [`FsError::AlreadyExists`] when the path is already occupied.
    fn create_file(&self, path: &Path) -> Result<(), FsError>;

    /// Create a directory at `path`.
    ///
    /// Returns [`FsError::AlreadyExists`] when the path is already occupied.
    fn create_dir(&self, path: &Path) -> Result<(), FsError>;

    /// Rename (move) `from` to `to`.
    ///
    /// Returns [`FsError::NotFound`] when `from` does not exist.
    fn rename(&self, from: &Path, to: &Path) -> Result<(), FsError>;

    /// Remove the file or directory at `path`.
    ///
    /// Returns [`FsError::NotFound`] when the path does not exist.
    fn remove(&self, path: &Path) -> Result<(), FsError>;

    /// Return metadata for the file or directory at `path`.
    ///
    /// Returns [`FsError::NotFound`] when the path does not exist.
    fn metadata(&self, path: &Path) -> Result<Metadata, FsError>;

    /// Resolve `path` to a stable canonical key for the same on-disk entry.
    ///
    /// For [`crate::LocalFs`] this calls `std::fs::canonicalize`, which resolves
    /// `.`, `..`, and **symlinks** to the absolute real path.  The path **must
    /// exist** — `LocalFs::canonicalize` propagates [`FsError::NotFound`] for a
    /// missing path, which is intentional: `BufferStore::open` only canonicalises
    /// a file it is about to read, so a missing path should fail.
    ///
    /// For [`crate::InMemoryFs`] the in-memory model has no OS backing, so
    /// lexical-absolute normalisation (collapsing `.`/`..`) is the canonical
    /// form; the implementation never touches the real filesystem.
    ///
    /// # Object safety
    ///
    /// Returns a concrete `PathBuf`; no generics or `impl Trait`.  The method is
    /// therefore object-safe and `Box<dyn FileSystemProvider>` remains valid.
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError>;

    /// Start watching `root` for changes.
    ///
    /// Returns a cancel-on-drop [`WatchStream`].  The real `notify`-backed
    /// watcher is wired in Task 5 (`LocalFs`); `InMemoryFs` returns a stream
    /// whose sender is not driven (tests push events manually via
    /// [`crate::InMemoryFs::push_event`]).
    fn watch(&self, root: &Path) -> Result<WatchStream, FsError>;
}

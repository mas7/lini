//! Typed filesystem errors for `lini-fs`.
//!
//! Every IO failure in this crate surfaces as a [`FsError`] variant — callers
//! can match on the specific kind without unwrapping a raw `std::io::Error`.
//! Raw `std::io::Error` values are mapped to named variants at the adapter
//! boundary (`LocalFs`) and never escape as opaque blobs.

use std::path::PathBuf;

/// All filesystem errors produced by [`FileSystemProvider`] implementations.
///
/// [`FileSystemProvider`]: crate::FileSystemProvider
#[derive(Debug, thiserror::Error)]
pub enum FsError {
    /// The path does not exist.
    #[error("not found: {0}")]
    NotFound(PathBuf),

    /// The caller lacks permission to access the path.
    #[error("permission denied: {0}")]
    PermissionDenied(PathBuf),

    /// A file or directory already exists at the target path.
    #[error("already exists: {0}")]
    AlreadyExists(PathBuf),

    /// The path is a file, but a directory was expected.
    #[error("not a directory: {0}")]
    NotADirectory(PathBuf),

    /// The path is a directory, but a file was expected.
    #[error("not a file: {0}")]
    NotAFile(PathBuf),

    /// The path is syntactically invalid (e.g. non-UTF-8, embedded NUL).
    #[error("invalid path: {0}")]
    InvalidPath(PathBuf),

    /// A generic IO failure with the affected path and error context.
    ///
    /// Used by the `LocalFs` adapter to carry `std::io::ErrorKind`s that do
    /// not map to a more specific variant.  The inner `kind` is stored as a
    /// string so this type remains `Send + Sync + 'static` without holding a
    /// raw `std::io::Error`.
    #[error("io error at {path}: {message}")]
    Io {
        /// The path involved in the IO operation.
        path: PathBuf,
        /// A human-readable description of the underlying error.
        message: String,
    },
}

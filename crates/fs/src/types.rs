//! Shared value types for `lini-fs`.
//!
//! This module defines the pure data types exchanged between the
//! [`FileSystemProvider`] trait and its callers. None of these types touch
//! `std::fs`, GPUI, or `lini-text`.
//!
//! [`FileSystemProvider`]: crate::FileSystemProvider

use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::SystemTime,
};

// ── File-kind discriminant ────────────────────────────────────────────────────

/// Whether a filesystem entry is a regular file or a directory.
///
/// Symlinks are intentionally omitted from the v1 surface; the provider
/// resolves them at the boundary so callers never observe a symlink kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileKind {
    /// A regular file.
    File,
    /// A directory.
    Dir,
}

// ── Directory entry ───────────────────────────────────────────────────────────

/// A single row returned by [`FileSystemProvider::read_dir`].
///
/// [`FileSystemProvider::read_dir`]: crate::FileSystemProvider::read_dir
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// The bare entry name (not a full path).
    pub name: String,
    /// Whether this entry is a file or a directory.
    pub kind: FileKind,
}

// ── Metadata ─────────────────────────────────────────────────────────────────

/// File or directory metadata returned by [`FileSystemProvider::metadata`].
///
/// [`FileSystemProvider::metadata`]: crate::FileSystemProvider::metadata
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    /// Byte length of the file; `0` for directories.
    pub len: u64,
    /// Last-modified time; `None` when the platform does not expose it.
    pub modified: Option<SystemTime>,
    /// Whether this entry is a file or directory.
    pub kind: FileKind,
}

// ── Large-file cap ────────────────────────────────────────────────────────────

/// Files above this byte threshold are returned as [`FileRead::Large`] rather
/// than being slurped into a single `String` (spec D12).
///
/// 4 MiB — reconciled with the editor's Phase-3 degraded-mode constant.
pub const MAX_OPEN_BYTES: u64 = 4 * 1024 * 1024;

// ── Read result ───────────────────────────────────────────────────────────────

/// The result of [`FileSystemProvider::read`], honouring the large-file cap (D12).
///
/// [`FileSystemProvider::read`]: crate::FileSystemProvider::read
#[derive(Debug)]
pub enum FileRead {
    /// The complete file contents as a UTF-8 string (file ≤ [`MAX_OPEN_BYTES`]).
    Text(String),
    /// The file is above [`MAX_OPEN_BYTES`]; the caller should stream it
    /// in chunks.  The `size` field is the file's byte length so the caller can
    /// allocate appropriately.  The real chunked reader is wired in Task 3
    /// (`LocalFs`); this variant carries the size as a placeholder shape so
    /// callers can `match` on it.
    Large {
        /// Total byte length of the file.
        size: u64,
    },
}

// ── Line-ending detection ─────────────────────────────────────────────────────

/// The line-ending style detected at read time, round-tripped on write (D11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// Unix-style `\n`.
    Lf,
    /// Windows-style `\r\n`.
    CrLf,
}

impl LineEnding {
    /// Detect the line ending used by `text`, based on the **first** line break.
    ///
    /// Returns [`LineEnding::CrLf`] when the first line-break character (`\n`)
    /// is preceded by `\r`; otherwise returns [`LineEnding::Lf`].  For text
    /// that contains no line break at all (including empty strings) the default
    /// is [`LineEnding::Lf`].
    ///
    /// Using the *first* line break rather than a majority vote is a simple,
    /// total heuristic that handles the common mixed-file edge case predictably:
    /// the file's stated convention (however the first line ends) determines
    /// the round-trip style.
    pub fn detect(text: &str) -> Self {
        match text.find('\n') {
            Some(0) => LineEnding::Lf,
            Some(pos) => {
                // Safety: `pos > 0` so `pos - 1` does not underflow.
                if text.as_bytes()[pos - 1] == b'\r' {
                    LineEnding::CrLf
                } else {
                    LineEnding::Lf
                }
            }
            None => LineEnding::Lf,
        }
    }

    /// The literal byte string for this line ending.
    ///
    /// Useful for Task 10 (buffer-store serialisation) where the buffer is
    /// written with the original file's detected line ending.
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
        }
    }
}

// ── Watch events ─────────────────────────────────────────────────────────────

/// A filesystem change event delivered by [`WatchStream`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    /// The affected path.
    pub path: PathBuf,
    /// What happened.
    pub kind: WatchKind,
}

/// The specific kind of change recorded in a [`WatchEvent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchKind {
    /// A new path was created.
    Created,
    /// An existing path's content or metadata changed.
    Modified,
    /// A path was removed.
    Removed,
    /// A path was renamed or moved.
    Renamed {
        /// The original path before the rename.
        from: PathBuf,
        /// The new path after the rename.
        to: PathBuf,
    },
}

// ── Watch stream ──────────────────────────────────────────────────────────────

/// A cancel-on-drop stream of [`WatchEvent`]s from [`FileSystemProvider::watch`].
///
/// The consumer side of an `mpsc` channel.  When this value is dropped the
/// channel is closed, which signals the producer (the watcher thread in
/// `LocalFs`, or the test harness in `InMemoryFs`) to stop.
///
/// [`FileSystemProvider::watch`]: crate::FileSystemProvider::watch
pub struct WatchStream {
    rx: Receiver<WatchEvent>,
}

impl WatchStream {
    /// Create a `(WatchStream, Sender<WatchEvent>)` pair.
    ///
    /// The [`Sender`] can be cloned and driven by a watcher thread or a test
    /// harness.  Dropping the `WatchStream` closes the receiver; subsequent
    /// sends on the `Sender` return `Err(SendError)`, which the producer
    /// interprets as a shutdown signal.
    pub fn channel() -> (Self, Sender<WatchEvent>) {
        let (tx, rx) = mpsc::channel();
        (WatchStream { rx }, tx)
    }

    /// Block until the next event arrives, returning `None` when the sender
    /// has been dropped (the watcher has shut down).
    pub fn recv(&self) -> Option<WatchEvent> {
        self.rx.recv().ok()
    }

    /// Non-blocking receive: returns `Some(event)` if one is ready, `None`
    /// otherwise.
    pub fn try_recv(&self) -> Option<WatchEvent> {
        self.rx.try_recv().ok()
    }

    /// Blocking receive with a timeout.
    ///
    /// Returns `Some(event)` if an event arrives within `timeout`, or `None`
    /// if the timeout elapses or the sender has been dropped.
    pub fn recv_timeout(&self, timeout: std::time::Duration) -> Option<WatchEvent> {
        self.rx.recv_timeout(timeout).ok()
    }
}

impl std::fmt::Debug for WatchStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchStream").finish_non_exhaustive()
    }
}

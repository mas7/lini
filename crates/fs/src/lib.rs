//! `lini-fs` — the filesystem seam for the Lini IDE.
//!
//! See [`AGENTS.md`](../AGENTS.md) for this crate's charter, invariants, and
//! anti-patterns.
//!
//! # Quick start
//!
//! ```rust
//! use lini_fs::{InMemoryFs, FileSystemProvider};
//! use std::path::Path;
//!
//! let fs = InMemoryFs::new();
//! fs.write(Path::new("/hello.txt"), b"hello").unwrap();
//!
//! let _: Box<dyn FileSystemProvider> = Box::new(InMemoryFs::new());
//! ```

pub mod error;
pub mod local;
pub mod memory;
pub mod provider;
pub mod tree;
pub mod types;

pub use error::FsError;
pub use local::LocalFs;
pub use memory::InMemoryFs;
pub use provider::FileSystemProvider;
pub use tree::{
    Children, GitignoreMatcher, IgnoreMatcher, NoIgnore, Node, NodeId, RowDelta, VisibleRow,
    Workspace,
};
pub use types::{
    DirEntry, FileKind, FileRead, LineEnding, Metadata, WatchEvent, WatchKind, WatchStream,
    MAX_OPEN_BYTES,
};

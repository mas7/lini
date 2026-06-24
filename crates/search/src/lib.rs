//! `lini-search` — headless content-search engine and pure fuzzy matcher.
//!
//! This crate provides three capabilities for Lini:
//!
//! 1. **Content search** via the ripgrep crate-set (`grep`, `grep-searcher`, `grep-regex`,
//!    `ignore`).  [`ContentSearch::run`] walks a project root natively — gitignore-aware, with a
//!    sequential single-threaded walk (`ignore::Walk`, not `WalkParallel`) and a literal SIMD
//!    prefilter — and streams batched [`Match`] results to the caller.
//!    The caller is responsible for spawning this blocking call off-thread (spec D2/D3).
//!
//! 2. **Fuzzy matching** via `nucleo`.  [`FuzzyMatcher`] ranks opaque [`Candidate`] strings
//!    (file paths, symbol names, command titles) entirely in-memory, deterministically, with no
//!    disk access (spec D2).
//!
//! 3. **Candidate enumeration** from the [`lini_fs::Workspace`] tree.  [`file_candidates`] walks
//!    the currently-loaded in-memory file tree and emits one [`Candidate`] per file node, using
//!    the workspace-root-relative path as the display text (spec D2, `search → fs` arrow).
//!
//! This crate owns **no GPUI state**, **no scheduling**, and **no debouncing** — those belong to
//! `lini-workbench`.  See `crates/search/AGENTS.md` for the full charter.

pub mod candidates;
pub mod content;
pub mod fuzzy;
pub mod types;

pub use candidates::file_candidates;
pub use content::ContentSearch;
pub use fuzzy::FuzzyMatcher;
pub use types::{Candidate, Match, Query, QueryKind, Scored, SearchError, SearchOpts, SearchToken};

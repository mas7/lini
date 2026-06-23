//! `lini-search` — headless content-search engine and pure fuzzy matcher.
//!
//! This crate provides two capabilities for Lini:
//!
//! 1. **Content search** via the ripgrep crate-set (`grep`, `grep-searcher`, `grep-regex`,
//!    `ignore`).  [`ContentSearch::run`] walks a project root natively — gitignore-aware, parallel,
//!    with literal SIMD prefilter and mmap — and streams batched [`Match`] results to the caller.
//!    The caller is responsible for spawning this blocking call off-thread (spec D2/D3).
//!
//! 2. **Fuzzy matching** via `nucleo`.  [`FuzzyMatcher`] ranks opaque [`Candidate`] strings
//!    (file paths, symbol names, command titles) entirely in-memory, deterministically, with no
//!    disk access (spec D2).
//!
//! This crate owns **no GPUI state**, **no scheduling**, and **no debouncing** — those belong to
//! `lini-workbench`.  See `crates/search/AGENTS.md` for the full charter.

pub mod content;
pub mod fuzzy;
pub mod types;

pub use content::ContentSearch;
pub use fuzzy::FuzzyMatcher;
pub use types::{Candidate, Match, Query, QueryKind, Scored, SearchError, SearchOpts, SearchToken};

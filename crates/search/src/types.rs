//! Shared public API types for `lini-search`.
//!
//! These types are used verbatim by all downstream workstreams (content search,
//! fuzzy matching, candidate enumeration, and `lini-workbench` surfaces).  Keep
//! the names and field names exact — downstream tasks reference them by name.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use thiserror::Error;

// ── Query ────────────────────────────────────────────────────────────────────

/// The kind of match algorithm to apply during a content search.
///
/// `ContentSearch::run` maps each variant to the appropriate ripgrep
/// matcher strategy (spec D2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryKind {
    /// Treat `pattern` as a plain substring; no special characters.
    Literal,
    /// Match whole words only (word-boundary wrapping of the literal).
    Word,
    /// Treat `pattern` as a regular expression (`regex` crate syntax).
    Regex,
}

/// A search query issued by the workbench.
///
/// `kind` controls which ripgrep strategy `ContentSearch::run` selects.
/// `FuzzyMatcher::match_candidates` ignores `kind` — it operates on the raw
/// `pattern` string via nucleo's fuzzy algorithm regardless of kind.
#[derive(Debug, Clone)]
pub struct Query {
    /// The raw pattern string (user input).
    pub pattern: String,
    /// How `pattern` should be interpreted during content search.
    pub kind: QueryKind,
}

// ── SearchOpts ───────────────────────────────────────────────────────────────

/// Options that control how a content search is performed.
///
/// The default honours `.gitignore` (spec D9: search is gitignore-aware by
/// default, which intentionally diverges from the Phase-4 explorer).
#[derive(Debug, Clone)]
pub struct SearchOpts {
    /// When `true`, the pattern match is case-sensitive.
    pub case_sensitive: bool,
    /// When `true` (the default), the walk honours `.gitignore` files (spec D9).
    pub gitignore: bool,
    /// Only files matching at least one of these glob patterns are searched.
    /// An empty vec means "include everything".
    pub include_globs: Vec<String>,
    /// Files matching any of these glob patterns are excluded from the walk.
    pub exclude_globs: Vec<String>,
}

impl Default for SearchOpts {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            // D9: gitignore-aware by default.
            gitignore: true,
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
        }
    }
}

// ── Match ────────────────────────────────────────────────────────────────────

/// A single content-search hit produced by `ContentSearch::run`.
///
/// `line` and `col` are 1-based (matching the convention used by ripgrep and
/// most editor UIs).  `byte_range` is the half-open byte range of the match
/// within the original file, used by the workbench to highlight the hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// Path to the file that contains the hit.
    pub path: PathBuf,
    /// 1-based line number of the match.
    pub line: u32,
    /// 1-based column byte offset of the match start within `line_text`.
    pub col: u32,
    /// Half-open byte range of the match within the file.
    pub byte_range: Range<usize>,
    /// The full text of the matching line (UTF-8, no trailing newline).
    pub line_text: String,
}

// ── Fuzzy candidates ─────────────────────────────────────────────────────────

/// An opaque candidate fed into `FuzzyMatcher::match_candidates`.
///
/// Candidates represent file paths, symbol names, or command titles — the
/// matcher never interprets `text` semantically (spec D2).  `id` is assigned
/// by the caller and must be unique and stable within a candidate set so that
/// tie-breaking and UI stability are reproducible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Caller-assigned stable identifier.  Must be unique within a set.
    pub id: u32,
    /// The string the fuzzy matcher operates on.
    pub text: String,
}

/// A ranked fuzzy-match result produced by `FuzzyMatcher::match_candidates`.
///
/// Results are sorted in **descending** score order; ties are broken by
/// `candidate_id` ascending (spec §5: deterministic, id-ordered).
/// `match_indices` are the UTF-32 character positions in `Candidate::text`
/// that contributed to the match — they are in-range and **strictly
/// increasing**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scored {
    /// The `Candidate::id` of the matched candidate.
    pub candidate_id: u32,
    /// Fuzzy ranking score (higher is better).
    pub score: u32,
    /// Positions within `Candidate::text` (UTF-32 indices) matched by the
    /// pattern, strictly increasing and in-range.
    pub match_indices: Vec<u32>,
}

// ── Cancellation / epoch token ───────────────────────────────────────────────

/// Monotonic epoch counter used to supersede stale queries (spec D3).
///
/// The workbench constructs a `SearchToken` per query, passes a clone to the
/// background task, and calls `cancel()` on a new keystroke or drop.
/// `ContentSearch::run` polls `is_cancelled()` between files/batches and
/// returns early once the token is cancelled — ensuring a superseded query
/// never installs stale results.
///
/// The token is cheap to clone: it is an `Arc<AtomicBool>` plus an immutable
/// `u64` epoch.  Two clones share the same cancellation flag so either side
/// can cancel.
#[derive(Debug, Clone)]
pub struct SearchToken {
    /// Shared cancellation flag.  `true` means the query has been superseded.
    cancelled: Arc<AtomicBool>,
    /// Monotonically increasing epoch assigned at construction.  The workbench
    /// compares epochs to decide whether an arrived result is still current.
    pub epoch: u64,
}

impl SearchToken {
    /// Create a fresh, non-cancelled token with the given `epoch`.
    pub fn new(epoch: u64) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            epoch,
        }
    }

    /// Signal that this query has been superseded.
    ///
    /// All clones of the token will observe `is_cancelled() == true` after
    /// this call.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Returns `true` if `cancel()` has been called on any clone of this token.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

// ── SearchError ───────────────────────────────────────────────────────────────

/// Errors produced by `lini-search` operations.
///
/// Every error path in this crate returns a typed `SearchError` variant —
/// the crate never panics in production code (spec Invariant 1).
#[derive(Debug, Error)]
pub enum SearchError {
    /// The pattern string is not a valid regular expression.
    #[error("invalid regex pattern: {0}")]
    Regex(#[from] regex::Error),

    /// A glob pattern in `SearchOpts::include_globs` or `exclude_globs` is
    /// malformed.
    #[error("invalid glob pattern: {0}")]
    Glob(String),

    /// The directory walk produced an error (e.g. permission denied).
    #[error("directory walk error: {0}")]
    Walk(String),

    /// An underlying I/O error occurred.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

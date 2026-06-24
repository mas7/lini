//! Native ripgrep content search — streamed, cancellable, gitignore/glob-aware.
//!
//! [`ContentSearch::run`] walks a project root with the `ignore` crate's
//! `WalkBuilder` and searches each regular file with `grep_searcher`, driving a
//! `grep_regex` matcher built from the [`Query`].  Matches are buffered
//! **per file** and flushed to the caller's `sink` as a batch, so the workbench
//! can install results incrementally and peak memory stays bounded (spec D3).
//!
//! # Design decisions
//!
//! - **Sequential walk.**  We use the *single-threaded* `ignore::Walk` (not the
//!   parallel `WalkParallel`).  The public sink is `&mut dyn FnMut(Vec<Match>)`
//!   — a non-`Sync` mutable closure — and the per-file batch ordering must be
//!   deterministic so the oracle proptests can compare against a synchronous
//!   `std::fs` re-walk.  A parallel walk would require an internal channel and
//!   non-deterministic batch interleaving for no correctness gain at this layer;
//!   the workbench already runs the whole call off the UI thread (spec D2/D3).
//!
//! - **`byte_range` is an ABSOLUTE file offset.**  `Match::byte_range` is the
//!   half-open byte range of the match *within the whole file* (line-start
//!   absolute offset + the in-line match span), not an offset within
//!   `line_text`.  The workbench (T14) needs absolute offsets to open the file
//!   and select the hit.
//!
//! - **Glob semantics.**  Include/exclude globs are threaded through
//!   `ignore::overrides::Override`.  If *any* whitelist (non-`!`) glob is
//!   present, only files matching a whitelist glob are searched; `!`-prefixed
//!   globs are excludes.  When both `include_globs` and `exclude_globs` are
//!   empty we attach **no** override so every file passes.

use std::io;
use std::ops::Range;
use std::path::Path;

use grep::matcher::Matcher as _;
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use ignore::overrides::OverrideBuilder;
use ignore::WalkBuilder;

use crate::types::{Match, Query, QueryKind, SearchError, SearchOpts};

/// Maximum number of buffered matches before an intra-file flush to the sink.
///
/// Matches are normally flushed once per file, but a single very large file
/// could accumulate an unbounded `Vec<Match>`; this caps the buffer so peak
/// memory stays bounded even on a pathological file (spec D3 / AGENTS.md
/// "Batch streaming").
const MAX_BATCH: usize = 1024;

/// Upper bound on the compiled regex (NFA) size for a single content-search pattern.
///
/// `grep_regex::RegexMatcherBuilder` defaults to 100 MiB; an explicit cap here
/// pins the limit so a future dep bump cannot silently raise it.  10 MiB is
/// ample for any human-authored search pattern while reliably rejecting
/// bounded-repetition bombs (e.g. `a{1000}{1000}{1000}`) before they consume
/// significant memory.  The cap is enforced at compile time (matcher build),
/// not at match time, so the rejection is instantaneous and memory-safe.
const MAX_REGEX_SIZE_BYTES: usize = 10 * (1 << 20); // 10 MiB

/// Upper bound on the lazy-DFA cache a single content-search may build.
///
/// Analogous to [`MAX_REGEX_SIZE_BYTES`] but for the hybrid (lazy) DFA that
/// `grep_regex` constructs at search time.  The `grep_regex` 0.1 default is
/// 1 000 MiB; pinning to 10 MiB ensures the search layer never allocates a
/// multi-GiB DFA regardless of future default changes.
const MAX_REGEX_DFA_BYTES: usize = 10 * (1 << 20); // 10 MiB

/// Native ripgrep content search over a project root.
///
/// This is a zero-sized handle: all state lives in [`ContentSearch::run`]'s
/// stack frame.  It owns no GPUI state, no scheduling, and no debouncing — the
/// workbench spawns the blocking `run` call on a background executor and
/// epoch-supersedes stale results via the [`SearchToken`](crate::SearchToken).
pub struct ContentSearch;

impl ContentSearch {
    /// Search `root` for `query` under `opts`, streaming batches of [`Match`]es
    /// to `sink`.
    ///
    /// The walk is sequential and gitignore/glob/case/word/regex aware (see the
    /// module docs).  Matches are buffered per file and flushed to `sink` as a
    /// `Vec<Match>` batch; `sink` is never called with an empty batch.
    ///
    /// Zero-width hits are **skipped**: a nullable `Regex` pattern (e.g. `x*`)
    /// that matches the empty string emits no `Match`, so consumers never
    /// receive a degenerate empty `byte_range`.
    ///
    /// `token` is polled between files and between intra-file flushes: once it
    /// is cancelled, `run` stops searching and returns `Ok(())` without
    /// emitting any further batch (spec D3 / AGENTS.md Invariant 4).  A token
    /// cancelled *before* the walk begins yields **zero** batches.
    ///
    /// # Errors
    ///
    /// - [`SearchError::Regex`] if `query` cannot be compiled into a matcher
    ///   (e.g. a malformed `Regex` pattern).
    /// - [`SearchError::Glob`] if an include/exclude glob is malformed.
    /// - [`SearchError::Walk`] if the directory walk fails fatally.
    /// - [`SearchError::Io`] if reading a file fails fatally.
    ///
    /// This function never panics on bad input — every failure path returns a
    /// typed `SearchError` (AGENTS.md Invariant 1).
    pub fn run(
        root: &Path,
        query: &Query,
        opts: &SearchOpts,
        token: &crate::SearchToken,
        sink: &mut dyn FnMut(Vec<Match>),
    ) -> Result<(), SearchError> {
        // A token cancelled before we start does no work and emits no batches.
        if token.is_cancelled() {
            return Ok(());
        }

        let matcher = build_matcher(query, opts)?;
        let mut walker = WalkBuilder::new(root);
        walker
            .git_ignore(opts.gitignore)
            .git_global(opts.gitignore)
            .git_exclude(opts.gitignore)
            // By default `ignore` only applies a directory's `.gitignore` when
            // that directory sits inside a real git repository (`require_git`
            // defaults to true).  An IDE "search in folder" must honour
            // `.gitignore` even in a plain (non-git) project root (spec D9), so
            // when gitignore is requested we drop the git-repo requirement.
            .require_git(!opts.gitignore)
            // Hidden files (dotfiles) are always searched; gitignore handling is
            // controlled solely by `opts.gitignore`.
            .hidden(false);

        // Only attach an override when at least one glob is present.  With both
        // lists empty, no override means every file passes (the `ignore` crate
        // treats an empty whitelist as "match nothing", which is the opposite of
        // what we want).
        if !opts.include_globs.is_empty() || !opts.exclude_globs.is_empty() {
            walker.overrides(build_overrides(root, opts)?);
        }

        let mut searcher = SearcherBuilder::new().line_number(true).build();

        for result in walker.build() {
            if token.is_cancelled() {
                return Ok(());
            }

            // A single unreadable entry (permission, broken symlink, race with a
            // delete) is skipped, matching ripgrep's resilience; only a fatal
            // non-I/O walk error aborts the whole walk.
            let entry = match classify_walk_entry(result)? {
                Some(entry) => entry,
                // Transient/per-entry I/O — skip and keep walking.
                None => continue,
            };

            // Skip directories, symlinks-to-dirs, and anything that is not a
            // regular file.
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }

            let mut collector = MatchCollector {
                matcher: &matcher,
                path: entry.path(),
                token,
                sink,
                buf: Vec::new(),
            };

            // `search_path` opens and reads the file (mmap or incremental).  A
            // per-file I/O error (file deleted mid-walk, encoding issue) is
            // skipped so one bad file never aborts the search.
            if searcher
                .search_path(&matcher, entry.path(), &mut collector)
                .is_err()
            {
                continue;
            }

            // Flush whatever this file produced.  `flush` is a no-op on an
            // empty buffer, so `sink` is never invoked with `[]`.
            collector.flush();

            if token.is_cancelled() {
                return Ok(());
            }
        }

        Ok(())
    }
}

/// Classify one entry yielded by the `ignore` walk.
///
/// - `Ok(Some(entry))` — a usable directory entry to examine.
/// - `Ok(None)` — a per-entry **I/O** error (permission, broken symlink, race
///   with a delete); the caller skips it and keeps walking, matching ripgrep's
///   resilience.
/// - `Err(SearchError::Walk)` — a fatal **non-I/O** walk error (e.g. a symlink
///   loop); the whole walk aborts.
fn classify_walk_entry(
    result: Result<ignore::DirEntry, ignore::Error>,
) -> Result<Option<ignore::DirEntry>, SearchError> {
    match result {
        Ok(entry) => Ok(Some(entry)),
        Err(err) if err.is_io() => Ok(None),
        Err(err) => Err(SearchError::Walk(err.to_string())),
    }
}

/// Build the `grep_regex` matcher for `query`, mapping its `kind` to the right
/// strategy: literals are regex-escaped, `Word` enables word boundaries, and
/// `Regex` passes the pattern through verbatim.  Case sensitivity comes from
/// `opts`.  A build failure is reported as [`SearchError::Regex`].
///
/// **Word semantics (ripgrep `-w`).**  `.word(true)` wraps the pattern in
/// `grep_regex`'s *half* word-boundary look-arounds
/// (`WordStart/EndHalfUnicode`), NOT the symmetric `\b…\b`.  A half boundary
/// only asserts that the adjacent *haystack* character is a non-word character
/// (or a text edge); it imposes no requirement that the *pattern* edge be a
/// word character.  So a pattern whose edge is a non-word char (e.g. `-2`)
/// still matches `"abc -2 foo"` — `\b(?:-2)\b` would not.  The oracle in the
/// tests reproduces this with `\b{start-half}…\b{end-half}`.
fn build_matcher(
    query: &Query,
    opts: &SearchOpts,
) -> Result<grep_regex::RegexMatcher, SearchError> {
    let pattern = match query.kind {
        QueryKind::Literal => regex::escape(&query.pattern),
        QueryKind::Word | QueryKind::Regex => query.pattern.clone(),
    };

    RegexMatcherBuilder::new()
        .case_insensitive(!opts.case_sensitive)
        .word(matches!(query.kind, QueryKind::Word))
        .size_limit(MAX_REGEX_SIZE_BYTES)
        .dfa_size_limit(MAX_REGEX_DFA_BYTES)
        .build(&pattern)
        .map_err(|e| SearchError::Regex(regex_error_from(e)))
}

/// Build the `ignore` override set from the include/exclude globs.
///
/// Each include glob is added as a whitelist entry; each exclude glob is added
/// as a `!`-prefixed negation.  A malformed glob is reported as
/// [`SearchError::Glob`].
fn build_overrides(
    root: &Path,
    opts: &SearchOpts,
) -> Result<ignore::overrides::Override, SearchError> {
    let mut builder = OverrideBuilder::new(root);
    for glob in &opts.include_globs {
        builder
            .add(glob)
            .map_err(|e| SearchError::Glob(e.to_string()))?;
    }
    for glob in &opts.exclude_globs {
        builder
            .add(&format!("!{glob}"))
            .map_err(|e| SearchError::Glob(e.to_string()))?;
    }
    builder
        .build()
        .map_err(|e| SearchError::Glob(e.to_string()))
}

/// Per-file sink that accumulates matches and flushes them as batches.
struct MatchCollector<'a> {
    matcher: &'a grep_regex::RegexMatcher,
    /// Path of the file currently being searched; stamped onto every `Match`.
    path: &'a Path,
    token: &'a crate::SearchToken,
    sink: &'a mut dyn FnMut(Vec<Match>),
    buf: Vec<Match>,
}

impl MatchCollector<'_> {
    /// Flush the buffered matches to the sink, if any.  Never calls `sink` with
    /// an empty batch.
    fn flush(&mut self) {
        if !self.buf.is_empty() {
            (self.sink)(std::mem::take(&mut self.buf));
        }
    }
}

impl Sink for MatchCollector<'_> {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, m: &SinkMatch<'_>) -> Result<bool, io::Error> {
        // Stop the per-file search immediately if the token was cancelled.
        if self.token.is_cancelled() {
            return Ok(false);
        }

        let line_bytes = m.bytes();
        // `line_number(true)` guarantees `Some`; fall back to 0 defensively
        // rather than unwrap (governance: no `unwrap`/`expect`).
        let line = m.line_number().unwrap_or(0) as u32;
        let abs_offset = m.absolute_byte_offset() as usize;

        // Locate the in-line match span by re-running the matcher over the line
        // bytes.  `find` returns a byte range within `line_bytes`.
        let span = self
            .matcher
            .find(line_bytes)
            .map_err(io::Error::other)?
            .map(|mat| mat.start()..mat.end());

        let Some(Range { start, end }) = span else {
            // The searcher reported a line as matching but `find` located no
            // span; skip it rather than emit a degenerate match.
            return Ok(!self.token.is_cancelled());
        };

        // Skip zero-width hits (`start == end`).  A nullable regex such as `x*`
        // matches the empty string at the line start, yielding an empty
        // `byte_range` (`N..N`).  Emitting such a `Match` would hand a
        // downstream consumer (T14 open-and-select) an empty selection, so we
        // drop it here — only spans with real content are surfaced.
        if start == end {
            return Ok(!self.token.is_cancelled());
        }

        // `col` is the 1-based byte offset of the match start within the line.
        let col = (start as u32).saturating_add(1);
        // `byte_range` is ABSOLUTE: line-start offset + in-line span.
        let byte_range = (abs_offset + start)..(abs_offset + end);
        let line_text = strip_line_ending(line_bytes);

        self.buf.push(Match {
            path: self.path.to_path_buf(),
            line,
            col,
            byte_range,
            line_text,
        });

        // Cap the in-file buffer so a single huge file cannot grow it without
        // bound; flush a partial batch when the cap is hit.
        if self.buf.len() >= MAX_BATCH {
            self.flush();
        }

        Ok(!self.token.is_cancelled())
    }
}

/// Strip a single trailing `\n` (and a preceding `\r`, if present) from a line
/// and decode it as lossy UTF-8.
fn strip_line_ending(bytes: &[u8]) -> String {
    let mut end = bytes.len();
    if end > 0 && bytes[end - 1] == b'\n' {
        end -= 1;
        if end > 0 && bytes[end - 1] == b'\r' {
            end -= 1;
        }
    }
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

// ── grep-regex error bridging ──────────────────────────────────────────────────
//
// `grep_regex::Error` does not expose its inner `regex::Error`, so we cannot
// build a `SearchError::Regex(regex::Error)` directly from it.  We carry the
// diagnostic forward by wrapping `err.to_string()` in `regex::Error::Syntax`,
// keeping the variant `SearchError::Regex` as the contract promises.

/// Wrap a `grep_regex` build failure as a typed [`regex::Error`].
fn regex_error_from(err: grep_regex::Error) -> regex::Error {
    // `err.to_string()` carries the regex-syntax diagnostic; the inner typed
    // error is not exposed, so we forward the message via `Syntax`.
    regex::Error::Syntax(err.to_string())
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeSet;
    use std::fs;
    use std::path::PathBuf;

    use proptest::prelude::*;
    use tempfile::TempDir;

    use super::*;
    use crate::SearchToken;

    // ── fixture + run helpers ─────────────────────────────────────────────────

    /// Write `files` (relative-path → contents) under a fresh temp dir.
    fn fixture(files: &[(&str, &str)]) -> TempDir {
        let dir = tempfile::tempdir().expect("create temp dir");
        for (rel, contents) in files {
            let path = dir.path().join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent dirs");
            }
            fs::write(&path, contents).expect("write fixture file");
        }
        dir
    }

    /// Run a content search to completion, returning all batches flattened and
    /// sorted into a stable canonical order for comparison.
    fn run_collect(
        root: &Path,
        query: &Query,
        opts: &SearchOpts,
        token: &SearchToken,
    ) -> Result<Vec<Match>, SearchError> {
        let mut all = Vec::new();
        ContentSearch::run(root, query, opts, token, &mut |batch| {
            // The sink contract: never an empty batch.
            assert!(!batch.is_empty(), "sink must never receive an empty batch");
            all.extend(batch);
        })?;
        all.sort_by(sort_key);
        Ok(all)
    }

    /// Canonical ordering used to normalise both the engine output and the
    /// oracle output before comparison.
    fn sort_key(a: &Match, b: &Match) -> std::cmp::Ordering {
        a.path
            .cmp(&b.path)
            .then(a.line.cmp(&b.line))
            .then(a.col.cmp(&b.col))
            .then(a.byte_range.start.cmp(&b.byte_range.start))
    }

    // ── synchronous oracle ────────────────────────────────────────────────────

    /// Compile the same `regex::Regex` that `ContentSearch::run` drives.
    ///
    /// The `Word` branch reproduces ripgrep's `-w` semantics exactly: the
    /// engine's `.word(true)` wraps the pattern in *half* word-boundary
    /// look-arounds (`WordStart/EndHalfUnicode`), which the `regex` crate spells
    /// `\b{start-half}` / `\b{end-half}`.  This is NOT the same as the symmetric
    /// `\b(?:…)\b`: a half boundary only requires the adjacent *haystack* byte
    /// to be a non-word character, so a pattern with a non-word edge (e.g. `-2`)
    /// still matches `"abc -2 foo"` — `\b…\b` would reject it.  Using the half
    /// form keeps the oracle and engine in lock-step under the widened pattern
    /// strategy (which now emits non-word edge chars like `-` / `.`).
    fn oracle_regex(query: &Query, opts: &SearchOpts) -> regex::Regex {
        let body = match query.kind {
            QueryKind::Literal => regex::escape(&query.pattern),
            QueryKind::Word => {
                format!(r"\b{{start-half}}(?:{})\b{{end-half}}", query.pattern)
            }
            QueryKind::Regex => query.pattern.clone(),
        };
        regex::RegexBuilder::new(&body)
            .case_insensitive(!opts.case_sensitive)
            .build()
            .expect("oracle regex compiles")
    }

    /// A simple, fully-independent gitignore: each line is a bare filename or
    /// `*.ext` pattern matched against a path's file name.  Sufficient for the
    /// flat proptest fixtures (no nested ignore files).
    fn ignored_by(gitignore: &str, file_name: &str) -> bool {
        gitignore.lines().map(str::trim).any(|pat| {
            if pat.is_empty() || pat.starts_with('#') {
                false
            } else if let Some(ext) = pat.strip_prefix("*.") {
                file_name.rsplit_once('.').is_some_and(|(_, e)| e == ext)
            } else {
                file_name == pat
            }
        })
    }

    /// Independent glob test mirroring `ignore`'s override semantics on file
    /// names: if any include glob is present, the file must match one; any
    /// matched exclude glob removes it.  Globs here are `*.ext` or bare names.
    fn glob_matches(glob: &str, file_name: &str) -> bool {
        if let Some(ext) = glob.strip_prefix("*.") {
            file_name.rsplit_once('.').is_some_and(|(_, e)| e == ext)
        } else {
            file_name == glob
        }
    }

    /// Whether the file matches at least one include (whitelist) glob.  An
    /// empty include list whitelists nothing explicitly.
    fn on_include_whitelist(opts: &SearchOpts, file_name: &str) -> bool {
        opts.include_globs
            .iter()
            .any(|g| glob_matches(g, file_name))
    }

    fn passes_globs(opts: &SearchOpts, file_name: &str) -> bool {
        if !opts.include_globs.is_empty() && !on_include_whitelist(opts, file_name) {
            return false;
        }
        !opts
            .exclude_globs
            .iter()
            .any(|g| glob_matches(g, file_name))
    }

    /// The oracle: independently walk `root` with `std::fs`, select files by the
    /// same gitignore/glob rules, and re-scan each line with `regex`, emitting
    /// the **first** match per line (mirroring the engine's one-`find`-per-line
    /// behaviour).  Returns the canonical, sorted match set.
    fn oracle(root: &Path, query: &Query, opts: &SearchOpts) -> Vec<Match> {
        let re = oracle_regex(query, opts);
        let gitignore = if opts.gitignore {
            fs::read_to_string(root.join(".gitignore")).unwrap_or_default()
        } else {
            String::new()
        };

        let mut files: Vec<PathBuf> = Vec::new();
        collect_files(root, &mut files);
        files.sort();

        let mut out = Vec::new();
        for path in files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            // Glob selection first: an exclude glob drops the file outright; a
            // missing include-whitelist match drops it too.
            if !passes_globs(opts, &name) {
                continue;
            }
            // Gitignore exclusion is OVERRIDDEN by an explicit include
            // whitelist (ripgrep semantics: `-g` overrides re-include a
            // gitignored file).  Only apply gitignore to files NOT whitelisted.
            let whitelisted = on_include_whitelist(opts, &name);
            if opts.gitignore && !whitelisted && ignored_by(&gitignore, &name) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else { continue };
            scan_file(&re, &path, &bytes, &mut out);
        }
        out.sort_by(sort_key);
        out
    }

    /// Recursively collect regular files under `dir` (the `.git` dir, were it
    /// present, would be skipped — fixtures never create one).
    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => collect_files(&path, out),
                Ok(t) if t.is_file() => out.push(path),
                _ => {}
            }
        }
    }

    /// Re-scan `bytes` line-by-line, emitting the first regex match per line
    /// with absolute byte offsets — the oracle counterpart of `MatchCollector`.
    fn scan_file(re: &regex::Regex, path: &Path, bytes: &[u8], out: &mut Vec<Match>) {
        let mut line_start = 0usize; // absolute byte offset of the current line
        let mut line_no = 0u32;
        let mut idx = 0usize;
        while idx <= bytes.len() {
            // Find the end of the current line (the index just past `\n`, or EOF).
            let nl = bytes[idx..].iter().position(|&b| b == b'\n');
            let (line_end_incl, next) = match nl {
                Some(rel) => (idx + rel + 1, idx + rel + 1),
                None => (bytes.len(), bytes.len() + 1),
            };
            // A trailing empty segment after a final `\n` is not a line.
            if line_start == bytes.len() && nl.is_none() {
                break;
            }
            line_no += 1;
            let line_bytes = &bytes[line_start..line_end_incl];
            // grep counts a line only if it has content or a terminator; an
            // empty final line (no terminator) still counts as scanned but never
            // matches a non-empty pattern.
            let Ok(line_str) = std::str::from_utf8(line_bytes) else {
                line_start = line_end_incl;
                idx = next;
                continue;
            };
            if let Some(m) = re.find(line_str) {
                let start = m.start();
                let end = m.end();
                out.push(Match {
                    path: path.to_path_buf(),
                    line: line_no,
                    col: (start as u32) + 1,
                    byte_range: (line_start + start)..(line_start + end),
                    line_text: strip_line_ending(line_bytes),
                });
            }
            if nl.is_none() {
                break;
            }
            line_start = line_end_incl;
            idx = next;
        }
    }

    // ── targeted unit tests ───────────────────────────────────────────────────

    fn lit(p: &str) -> Query {
        Query {
            pattern: p.to_owned(),
            kind: QueryKind::Literal,
        }
    }

    #[test]
    fn literal_match_basic_offsets() {
        let dir = fixture(&[("a.txt", "hello world\nfoo bar\nhello again\n")]);
        let opts = SearchOpts::default();
        let token = SearchToken::new(1);
        let got = run_collect(dir.path(), &lit("hello"), &opts, &token).expect("ok");
        assert_eq!(got.len(), 2, "two lines contain 'hello'");
        // First hit: line 1, col 1, bytes 0..5.
        assert_eq!(got[0].line, 1);
        assert_eq!(got[0].col, 1);
        assert_eq!(got[0].byte_range, 0..5);
        assert_eq!(got[0].line_text, "hello world");
        // Second hit: line 3. "hello world\n" = 12 bytes, "foo bar\n" = 8 → 20.
        assert_eq!(got[1].line, 3);
        assert_eq!(got[1].col, 1);
        assert_eq!(got[1].byte_range, 20..25);
        assert_eq!(got[1].line_text, "hello again");
    }

    #[test]
    fn match_on_final_line_without_trailing_newline() {
        // The last line has content but NO terminating '\n' — the terminal-line branch.
        let dir = fixture(&[("a.txt", "alpha\nbeta")]); // no trailing newline
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("beta"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "the unterminated final line must still match");
        assert_eq!(got[0].line, 2, "match is on line 2");
        // "alpha\n" = 6 bytes → "beta" occupies bytes 6..10.
        assert_eq!(got[0].byte_range, 6..10);
        assert_eq!(got[0].line_text, "beta");
    }

    #[test]
    fn col_is_one_based_byte_offset_within_line() {
        let dir = fixture(&[("a.txt", "xx hello\n")]);
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("hello"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].col, 4, "match starts at byte 3 → col 4 (1-based)");
        assert_eq!(got[0].byte_range, 3..8);
    }

    #[test]
    fn first_match_per_line_only() {
        // Two occurrences on one line → exactly one Match (the first).
        let dir = fixture(&[("a.txt", "ab ab ab\n")]);
        let token = SearchToken::new(1);
        let got = run_collect(dir.path(), &lit("ab"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "only the first match on a line is emitted");
        assert_eq!(got[0].byte_range, 0..2);
    }

    #[test]
    fn crlf_line_ending_stripped() {
        let dir = fixture(&[("a.txt", "hello\r\nworld\r\n")]);
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("hello"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].line_text, "hello", "CR and LF both stripped");
    }

    #[test]
    fn case_insensitive_by_default() {
        let dir = fixture(&[("a.txt", "Hello HELLO hello\n")]);
        let token = SearchToken::new(1);
        let opts = SearchOpts::default();
        assert!(!opts.case_sensitive);
        let got = run_collect(dir.path(), &lit("hello"), &opts, &token).expect("ok");
        assert_eq!(
            got.len(),
            1,
            "case-insensitive: first occurrence on the line"
        );
        assert_eq!(got[0].byte_range, 0..5, "matches 'Hello' at offset 0");
    }

    #[test]
    fn case_sensitive_when_requested() {
        let dir = fixture(&[("a.txt", "Hello hello\n")]);
        let token = SearchToken::new(1);
        let opts = SearchOpts {
            case_sensitive: true,
            ..SearchOpts::default()
        };
        let got = run_collect(dir.path(), &lit("hello"), &opts, &token).expect("ok");
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].byte_range,
            6..11,
            "skips capital 'Hello', matches lowercase"
        );
    }

    #[test]
    fn word_query_respects_boundaries() {
        let dir = fixture(&[("a.txt", "foobar foo barfoo\n")]);
        let token = SearchToken::new(1);
        let q = Query {
            pattern: "foo".to_owned(),
            kind: QueryKind::Word,
        };
        let got = run_collect(dir.path(), &q, &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "only the standalone 'foo' word matches");
        assert_eq!(got[0].byte_range, 7..10);
    }

    #[test]
    fn regex_query_metacharacters() {
        let dir = fixture(&[("a.txt", "cat cot cut\n")]);
        let token = SearchToken::new(1);
        let q = Query {
            pattern: "c.t".to_owned(),
            kind: QueryKind::Regex,
        };
        let got = run_collect(dir.path(), &q, &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "first of three 'c.t' matches on the line");
        assert_eq!(got[0].byte_range, 0..3);
    }

    #[test]
    fn zero_width_regex_emits_no_matches() {
        // A nullable pattern (`x*`) matches the empty string at the start of
        // every line.  `find` returns an EMPTY span (`N..N`), which must be
        // skipped rather than emitted as a degenerate `Match` with an empty
        // `byte_range` (would hand T14 an empty selection).
        let dir = fixture(&[("a.txt", "abc\n\ndef\n")]);
        let token = SearchToken::new(1);
        let q = Query {
            pattern: "x*".to_owned(),
            kind: QueryKind::Regex,
        };
        let got = run_collect(dir.path(), &q, &SearchOpts::default(), &token).expect("ok");
        assert!(
            got.is_empty(),
            "a nullable regex must emit no zero-width matches, got {got:?}"
        );
    }

    #[test]
    fn zero_width_alternation_skips_empty_branch() {
        // `foo|` can match either `foo` (width 3) or the empty string.  Only the
        // non-empty branch should surface; the empty match on the second line
        // must be skipped.
        let dir = fixture(&[("a.txt", "foo\nbar\n")]);
        let token = SearchToken::new(1);
        let q = Query {
            pattern: "foo|".to_owned(),
            kind: QueryKind::Regex,
        };
        let got = run_collect(dir.path(), &q, &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "only the non-empty 'foo' branch matches");
        assert_eq!(got[0].byte_range, 0..3);
        assert!(
            got.iter().all(|m| m.byte_range.start != m.byte_range.end),
            "no emitted match may have an empty byte_range"
        );
    }

    #[test]
    fn literal_query_treats_metacharacters_verbatim() {
        // 'c.t' as a LITERAL must not match 'cat'; only a literal 'c.t' matches.
        let dir = fixture(&[("a.txt", "cat\nc.t\n")]);
        let token = SearchToken::new(1);
        let got = run_collect(dir.path(), &lit("c.t"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "literal dot is not a wildcard");
        assert_eq!(got[0].line, 2);
    }

    #[test]
    fn gitignore_excludes_when_on() {
        let dir = fixture(&[
            (".gitignore", "ignored.txt\n"),
            ("ignored.txt", "needle\n"),
            ("kept.txt", "needle\n"),
        ]);
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("needle"), &SearchOpts::default(), &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert!(paths.contains(&dir.path().join("kept.txt")));
        assert!(
            !paths.contains(&dir.path().join("ignored.txt")),
            "gitignored file must be skipped when gitignore is on"
        );
    }

    #[test]
    fn gitignore_disabled_searches_ignored_files() {
        let dir = fixture(&[(".gitignore", "ignored.txt\n"), ("ignored.txt", "needle\n")]);
        let token = SearchToken::new(1);
        let opts = SearchOpts {
            gitignore: false,
            ..SearchOpts::default()
        };
        let got = run_collect(dir.path(), &lit("needle"), &opts, &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert!(
            paths.contains(&dir.path().join("ignored.txt")),
            "with gitignore off, the ignored file is searched"
        );
    }

    #[test]
    fn nested_gitignore_excludes_in_subdirectory() {
        // A `.gitignore` inside `sub/` must exclude `sub/ignored.txt` while
        // leaving `sub/kept.txt` and the root file searchable.  The engine
        // honours per-directory ignore files; this guards that the subdir
        // `.gitignore` (not just the root one) is applied.
        let dir = fixture(&[
            ("root.txt", "needle\n"),
            ("sub/.gitignore", "ignored.txt\n"),
            ("sub/ignored.txt", "needle\n"),
            ("sub/kept.txt", "needle\n"),
        ]);
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("needle"), &SearchOpts::default(), &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert!(paths.contains(&dir.path().join("root.txt")));
        assert!(paths.contains(&dir.path().join("sub/kept.txt")));
        assert!(
            !paths.contains(&dir.path().join("sub/ignored.txt")),
            "a file ignored by a nested sub/.gitignore must be skipped"
        );
    }

    #[test]
    fn nested_gitignore_inert_when_gitignore_off() {
        // With gitignore disabled, even a nested `.gitignore` is ignored and
        // the otherwise-excluded file is searched.
        let dir = fixture(&[
            ("sub/.gitignore", "ignored.txt\n"),
            ("sub/ignored.txt", "needle\n"),
        ]);
        let token = SearchToken::new(1);
        let opts = SearchOpts {
            gitignore: false,
            ..SearchOpts::default()
        };
        let got = run_collect(dir.path(), &lit("needle"), &opts, &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert!(
            paths.contains(&dir.path().join("sub/ignored.txt")),
            "nested gitignore is inert when gitignore is off"
        );
    }

    #[test]
    fn include_glob_whitelists() {
        let dir = fixture(&[("a.rs", "needle\n"), ("b.txt", "needle\n")]);
        let token = SearchToken::new(1);
        let opts = SearchOpts {
            include_globs: vec!["*.rs".to_owned()],
            ..SearchOpts::default()
        };
        let got = run_collect(dir.path(), &lit("needle"), &opts, &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert_eq!(paths.len(), 1);
        assert!(paths.contains(&dir.path().join("a.rs")));
    }

    #[test]
    fn exclude_glob_removes() {
        let dir = fixture(&[("a.rs", "needle\n"), ("b.log", "needle\n")]);
        let token = SearchToken::new(1);
        let opts = SearchOpts {
            exclude_globs: vec!["*.log".to_owned()],
            ..SearchOpts::default()
        };
        let got = run_collect(dir.path(), &lit("needle"), &opts, &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert!(paths.contains(&dir.path().join("a.rs")));
        assert!(!paths.contains(&dir.path().join("b.log")));
    }

    #[test]
    fn no_globs_searches_everything() {
        let dir = fixture(&[("a.rs", "needle\n"), ("b.txt", "needle\n")]);
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("needle"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 2, "empty include+exclude searches all files");
    }

    #[test]
    fn nested_directories_are_walked() {
        let dir = fixture(&[("deep/nested/x.txt", "needle\n")]);
        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("needle"), &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, dir.path().join("deep/nested/x.txt"));
    }

    // ── cancellation ──────────────────────────────────────────────────────────

    #[test]
    fn cancel_before_walk_yields_zero_batches() {
        let dir = fixture(&[("a.txt", "needle\nneedle\n")]);
        let token = SearchToken::new(1);
        token.cancel();
        let mut batches = 0usize;
        ContentSearch::run(
            dir.path(),
            &lit("needle"),
            &SearchOpts::default(),
            &token,
            &mut |_| {
                batches += 1;
            },
        )
        .expect("ok");
        assert_eq!(batches, 0, "a pre-cancelled token does no work");
    }

    #[test]
    fn cancel_inside_first_batch_stops_further_emission() {
        // Many files so there is a second file to potentially emit.
        let files: Vec<(String, String)> = (0..50)
            .map(|i| (format!("f{i:03}.txt"), "needle\n".to_owned()))
            .collect();
        let dir = tempfile::tempdir().expect("temp");
        for (name, body) in &files {
            fs::write(dir.path().join(name), body).expect("write");
        }
        let token = SearchToken::new(1);
        let mut batches = 0usize;
        ContentSearch::run(
            dir.path(),
            &lit("needle"),
            &SearchOpts::default(),
            &token,
            &mut |_| {
                batches += 1;
                // Cancel from inside the sink, after the very first batch arrives.
                token.cancel();
            },
        )
        .expect("ok");
        assert_eq!(
            batches, 1,
            "after cancelling inside the first batch, no further batch is emitted"
        );
    }

    #[test]
    fn large_file_flushes_in_max_batch_chunks() {
        // A single file with MAX_BATCH + 1 matching lines forces ONE intra-file
        // flush at the cap plus a final flush of the remainder, exercising the
        // `if self.buf.len() >= MAX_BATCH { self.flush() }` streaming path.
        let line_count = MAX_BATCH + 1;
        let body = "needle\n".repeat(line_count);
        let dir = fixture(&[("big.txt", &body)]);
        let token = SearchToken::new(1);
        let mut sizes: Vec<usize> = Vec::new();
        ContentSearch::run(
            dir.path(),
            &lit("needle"),
            &SearchOpts::default(),
            &token,
            &mut |batch| sizes.push(batch.len()),
        )
        .expect("ok");
        assert!(
            sizes.len() >= 2,
            "a file over the cap must produce at least two batches, got {sizes:?}"
        );
        assert_eq!(
            sizes[0], MAX_BATCH,
            "the first intra-file batch is exactly MAX_BATCH"
        );
        assert_eq!(
            sizes.iter().sum::<usize>(),
            line_count,
            "every matching line is emitted exactly once across the batches"
        );
    }

    #[test]
    fn cancel_after_first_intra_file_flush_stops_mid_file() {
        // One large file (> MAX_BATCH matching lines).  Cancelling from inside
        // the sink at the first intra-file flush must stop the per-file scan via
        // the `is_cancelled()` check at the top of `matched()`, so no further
        // batch (intra-file or final) is emitted.
        let body = "needle\n".repeat(MAX_BATCH * 3);
        let dir = fixture(&[("big.txt", &body)]);
        let token = SearchToken::new(1);
        let mut batches = 0usize;
        ContentSearch::run(
            dir.path(),
            &lit("needle"),
            &SearchOpts::default(),
            &token,
            &mut |_| {
                batches += 1;
                // Cancel mid-file, at the first intra-file flush.
                token.cancel();
            },
        )
        .expect("ok");
        assert_eq!(
            batches, 1,
            "cancelling at the first intra-file flush emits no further batch"
        );
    }

    // ── error handling ────────────────────────────────────────────────────────

    // ── regex size-limit enforcement ──────────────────────────────────────────

    #[test]
    fn pathological_pattern_fails_fast_not_oom() {
        // A bounded-repetition bomb compiles to a huge NFA automaton.  The
        // explicit `size_limit` / `dfa_size_limit` caps must turn the build
        // into a typed `SearchError::Regex` rather than a multi-GiB alloc or
        // a silent success that degrades to OOM at search time.
        let query = Query {
            pattern: "a{1000}{1000}{1000}".to_owned(),
            kind: QueryKind::Regex,
        };
        let err = build_matcher(&query, &SearchOpts::default())
            .expect_err("pathological pattern must error");
        assert!(
            matches!(err, SearchError::Regex(_)),
            "expected SearchError::Regex, got {err:?}"
        );
    }

    #[test]
    fn normal_pattern_compiles_and_matches_within_size_limit() {
        // A typical human-authored search pattern must still compile cleanly
        // and find matches, proving the 10 MiB cap is not too tight.
        let dir = fixture(&[("a.txt", "hello world\n")]);
        let token = SearchToken::new(1);
        let q = Query {
            pattern: r"hel+o".to_owned(),
            kind: QueryKind::Regex,
        };
        let got = run_collect(dir.path(), &q, &SearchOpts::default(), &token).expect("ok");
        assert_eq!(got.len(), 1, "normal regex must still match");
        assert_eq!(got[0].byte_range, 0..5);
    }

    #[test]
    fn malformed_regex_is_error_not_panic() {
        let dir = fixture(&[("a.txt", "x\n")]);
        let token = SearchToken::new(1);
        let q = Query {
            pattern: "(unterminated".to_owned(),
            kind: QueryKind::Regex,
        };
        let err = ContentSearch::run(dir.path(), &q, &SearchOpts::default(), &token, &mut |_| {})
            .expect_err("malformed regex must error");
        assert!(matches!(err, SearchError::Regex(_)), "got {err:?}");
    }

    #[test]
    fn malformed_glob_is_error() {
        let dir = fixture(&[("a.txt", "needle\n")]);
        let token = SearchToken::new(1);
        let opts = SearchOpts {
            include_globs: vec!["[".to_owned()],
            ..SearchOpts::default()
        };
        let err = ContentSearch::run(dir.path(), &lit("needle"), &opts, &token, &mut |_| {})
            .expect_err("malformed glob must error");
        assert!(matches!(err, SearchError::Glob(_)), "got {err:?}");
    }

    #[test]
    fn no_matches_emits_no_batches() {
        let dir = fixture(&[("a.txt", "nothing here\n")]);
        let token = SearchToken::new(1);
        let mut batches = 0usize;
        ContentSearch::run(
            dir.path(),
            &lit("zzz"),
            &SearchOpts::default(),
            &token,
            &mut |_| {
                batches += 1;
            },
        )
        .expect("ok");
        assert_eq!(batches, 0);
    }

    #[test]
    fn classify_walk_entry_skips_io_errors() {
        // A per-entry I/O error (the common transient case) classifies as
        // `Ok(None)` — the caller skips it and keeps walking.
        let io = ignore::Error::Io(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
        assert!(io.is_io(), "precondition: this is an I/O error");
        let out = classify_walk_entry(Err(io)).expect("io error must not abort the walk");
        assert!(out.is_none(), "an I/O walk error is skipped, not surfaced");
    }

    #[test]
    fn classify_walk_entry_surfaces_non_io_as_walk_error() {
        // A non-I/O walk error (here a symlink-loop) is FATAL: it aborts the
        // whole walk as `SearchError::Walk`.  This is the branch the engine's
        // default builder cannot reach on its own (it never follows links), so
        // we drive the classifier directly to prove the resilience contract.
        let loop_err = ignore::Error::Loop {
            ancestor: PathBuf::from("/a"),
            child: PathBuf::from("/a/b"),
        };
        assert!(
            !loop_err.is_io(),
            "precondition: a loop is not an I/O error"
        );
        let err = classify_walk_entry(Err(loop_err))
            .expect_err("a non-I/O walk error must abort the walk");
        assert!(matches!(err, SearchError::Walk(_)), "got {err:?}");
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_file_is_skipped_not_fatal() {
        // A file the searcher cannot open (mode `0o000`) drives the per-file
        // `search_path(...).is_err() => continue` skip: the walk keeps going and
        // the readable sibling is still searched.  Running as root bypasses the
        // permission check, so the strict "absent" assertion is gated on the
        // mode actually denying reads (detected by trying to read it).
        use std::os::unix::fs::PermissionsExt as _;

        let dir = fixture(&[("readable.txt", "needle\n"), ("locked.txt", "needle\n")]);
        let locked = dir.path().join("locked.txt");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod 000");

        // If we can still read the `0o000` file we are privileged (root); the
        // engine would then find it too, so skip the strict-absence check.
        let perm_actually_denies = fs::read(&locked).is_err();

        let token = SearchToken::new(1);
        let got =
            run_collect(dir.path(), &lit("needle"), &SearchOpts::default(), &token).expect("ok");
        let paths: BTreeSet<_> = got.iter().map(|m| m.path.clone()).collect();
        assert!(
            paths.contains(&dir.path().join("readable.txt")),
            "the readable sibling must still be searched after a per-file skip"
        );

        // Restore perms so the TempDir can clean up.
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o644));

        if perm_actually_denies {
            assert!(
                !paths.contains(&locked),
                "an unreadable file must be skipped, not surfaced"
            );
        }
    }

    // ── proptest oracle ───────────────────────────────────────────────────────

    /// A line of fixture content: lowercase words / spaces, no newlines.
    fn line_strategy() -> impl Strategy<Value = String> {
        proptest::string::string_regex("[a-z ]{0,20}").expect("valid regex strategy")
    }

    /// File contents: several lines, all newline-terminated EXCEPT (sometimes) the
    /// last one — so the terminal-line-without-trailing-newline branch is exercised
    /// against the oracle, not just a targeted unit test.
    fn contents_strategy() -> impl Strategy<Value = String> {
        (prop::collection::vec(line_strategy(), 0..6), any::<bool>()).prop_map(
            |(lines, terminate_last)| {
                let n = lines.len();
                lines
                    .into_iter()
                    .enumerate()
                    .map(|(i, l)| {
                        if !terminate_last && i + 1 == n {
                            l // final line: no trailing '\n'
                        } else {
                            format!("{l}\n")
                        }
                    })
                    .collect()
            },
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]

        /// The streamed match set equals the synchronous oracle across query
        /// kinds, gitignore on/off, and include/exclude globs.
        #[test]
        fn prop_streamed_equals_oracle(
            // a/b/c .txt|.rs files, plus a .gitignore that may name one of them.
            a in contents_strategy(),
            b in contents_strategy(),
            c in contents_strategy(),
            // Widened to include non-word edge chars (`-`, `.`, `_`, digits) so
            // the Word-mode half-boundary semantics are actually exercised: a
            // `\b(?:…)\b` oracle would diverge on a pattern like `-2`, which the
            // engine's `-w` matches.  As a Regex these stay non-nullable, so the
            // Regex arm remains well-defined (zero-width is covered separately).
            pattern in r"[a-z0-9_.\-]{1,4}",
            kind_sel in 0u8..3,
            case_sensitive in any::<bool>(),
            gitignore in any::<bool>(),
            ignore_a in any::<bool>(),
            include_rs in any::<bool>(),
            exclude_log in any::<bool>(),
        ) {
            let kind = match kind_sel {
                0 => QueryKind::Literal,
                1 => QueryKind::Word,
                _ => QueryKind::Regex,
            };
            let gi = if ignore_a { "a.rs\n" } else { "" };
            let dir = fixture(&[
                (".gitignore", gi),
                ("a.rs", &a),
                ("b.txt", &b),
                ("sub/c.log", &c),
            ]);

            let query = Query { pattern: pattern.clone(), kind };
            let mut opts = SearchOpts {
                case_sensitive,
                gitignore,
                include_globs: Vec::new(),
                exclude_globs: Vec::new(),
            };
            if include_rs {
                opts.include_globs.push("*.rs".to_owned());
            }
            if exclude_log {
                opts.exclude_globs.push("*.log".to_owned());
            }

            let token = SearchToken::new(1);
            let got = run_collect(dir.path(), &query, &opts, &token)
                .expect("search succeeds for a valid pattern");
            let want = oracle(dir.path(), &query, &opts);
            prop_assert_eq!(got, want);
        }

        /// Like `prop_streamed_equals_oracle`, but every file is guaranteed to
        /// CONTAIN the pattern, so gitignore/glob *file selection* is the
        /// discriminating variable (the previous property could pass vacuously
        /// when random content happened not to match the excluded file).
        #[test]
        fn prop_selection_matches_oracle_with_guaranteed_hits(
            // Widened identically to `prop_streamed_equals_oracle` so the
            // Word-mode half-boundary path is exercised here too.
            pattern in r"[a-z0-9_.\-]{1,4}",
            kind_sel in 0u8..3,
            case_sensitive in any::<bool>(),
            gitignore in any::<bool>(),
            ignore_a in any::<bool>(),
            include_rs in any::<bool>(),
            exclude_log in any::<bool>(),
            pad_a in "[a-z ]{0,8}",
            pad_b in "[a-z ]{0,8}",
            pad_c in "[a-z ]{0,8}",
        ) {
            let kind = match kind_sel {
                0 => QueryKind::Literal,
                1 => QueryKind::Word,
                _ => QueryKind::Regex,
            };
            // Embed the pattern as a standalone word so Literal/Word/Regex all
            // match it. `pad` words are separated so word boundaries are clean.
            let a = format!("{pad_a} {pattern} tail\n");
            let b = format!("{pad_b} {pattern} tail\n");
            let c = format!("{pad_c} {pattern} tail\n");
            let gi = if ignore_a { "a.rs\n" } else { "" };
            let dir = fixture(&[
                (".gitignore", gi),
                ("a.rs", &a),
                ("b.txt", &b),
                ("sub/c.log", &c),
            ]);

            let query = Query { pattern: pattern.clone(), kind };
            let mut opts = SearchOpts {
                case_sensitive,
                gitignore,
                include_globs: Vec::new(),
                exclude_globs: Vec::new(),
            };
            if include_rs {
                opts.include_globs.push("*.rs".to_owned());
            }
            if exclude_log {
                opts.exclude_globs.push("*.log".to_owned());
            }

            let token = SearchToken::new(1);
            let got = run_collect(dir.path(), &query, &opts, &token)
                .expect("search succeeds");
            let want = oracle(dir.path(), &query, &opts);
            prop_assert_eq!(got, want);
        }

        /// Cancellation prefix property: a pre-cancelled token always yields an
        /// empty result set, regardless of fixture content.
        #[test]
        fn prop_precancelled_is_empty(
            a in contents_strategy(),
            pattern in "[a-z]{1,4}",
        ) {
            let dir = fixture(&[("a.txt", &a)]);
            let token = SearchToken::new(1);
            token.cancel();
            let mut batches = 0usize;
            ContentSearch::run(
                dir.path(),
                &lit(&pattern),
                &SearchOpts::default(),
                &token,
                &mut |_| batches += 1,
            )
            .expect("ok");
            prop_assert_eq!(batches, 0);
        }
    }
}

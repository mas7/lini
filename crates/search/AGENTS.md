# `lini-search` — Charter (AGENTS.md)

## Purpose

`lini-search` is the **headless content-search engine** for Lini.  It owns two capabilities:

1. **Content search** — drives the ripgrep crate-set (`grep`, `grep-searcher`, `grep-regex`,
   `ignore`, `regex`) natively to walk a project root, apply gitignore/glob/case/word/regex
   filters, and stream batched `Match` results to the caller.  The bulk content scan is
   deliberately native ripgrep (parallel walk, literal SIMD prefilter, mmap) — routing it through
   the object-safe single-file `FileSystemProvider` would sacrifice the exact performance this
   phase exists to deliver (spec D2).

2. **Fuzzy matching** — wraps `nucleo` into a pure `FuzzyMatcher` that ranks opaque
   `Candidate` strings (file paths, symbol names, command titles) entirely in-memory with no disk
   access.

This crate owns **no GPUI state**, **no scheduling**, and **no debouncing**.  Those concerns belong
to `lini-workbench`: it spawns the blocking `ContentSearch::run` call on a background executor,
debounces keystrokes, and epoch-supersedes stale results via the `SearchToken` (spec D3).

## Public API contract

*(Tasks 2–4 LANDED — types, FuzzyMatcher, ContentSearch, and file_candidates shipped.
This section MUST be updated in the same commit as each new public item.)*

### Task 2 — shipped (`crates/search/src/{types.rs, fuzzy.rs}`)

- `Query { pattern: String, kind: QueryKind }` / `QueryKind::{Literal, Word, Regex}`
- `SearchOpts { case_sensitive: bool, gitignore: bool /* default true — D9 */, include_globs: Vec<String>, exclude_globs: Vec<String> }` — `Default` impl sets `gitignore: true`
- `Match { path: PathBuf, line: u32, col: u32, byte_range: Range<usize>, line_text: String }` — `line`/`col` are 1-based
- `Candidate { id: u32, text: String }` — opaque; ids must be unique and stable within a set
- `Scored { candidate_id: u32, score: u32, match_indices: Vec<u32> }` — `match_indices` are UTF-32 char positions, in-range and strictly increasing
- `SearchToken { epoch: u64 }` — cheap clonable cancel/epoch token (`Arc<AtomicBool>` + `epoch: u64`); `SearchToken::new(epoch)`, `cancel()`, `is_cancelled()`
- `SearchError` — `thiserror` enum: `Regex(regex::Error)`, `Glob(String)`, `Walk(String)`, `Io(std::io::Error)`; never panics
- **`FuzzyMatcher::match_candidates(candidates: &[Candidate], pattern: &str) -> Vec<Scored>`** — pure, no disk; empty pattern returns all in input order; non-empty returns matches sorted descending score then ascending `candidate_id`; `match_indices` strictly increasing and in-range

### Task 3 — shipped (`crates/search/src/content.rs`)

- **`ContentSearch` (ZST)** with
  **`ContentSearch::run(root: &Path, query: &Query, opts: &SearchOpts, token: &SearchToken, sink: &mut dyn FnMut(Vec<Match>)) -> Result<(), SearchError>`** — blocking; the workbench spawns it off-thread.  Buffers matches **per file** and flushes a non-empty `Vec<Match>` batch to `sink` (capped at 1024 matches per intra-file flush so a pathological file stays bounded); `sink` is never called with an empty batch.

  Decided semantics (load-bearing for downstream consumers):
  - **`Match::byte_range` is an ABSOLUTE file offset** — line-start byte offset + the in-line match span — NOT an offset within `line_text`.  T14 needs absolute offsets to open the file and select the hit.  `col` stays 1-based **within the line**.
  - **One match per line** — the first match on each line is emitted (mirrors ripgrep's one-`find`-per-`SinkMatch`); additional occurrences on the same line are not surfaced.
  - **Zero-width matches are skipped** — a nullable `Regex` (e.g. `x*` or `foo|`) that locates an empty span (`start == end`) emits NO `Match`, so a downstream consumer (T14 open-and-select) never receives a degenerate empty `byte_range`.
  - **Word mode is ripgrep `-w`** — `.word(true)` wraps the pattern in *half* word-boundary look-arounds (`WordStart/EndHalfUnicode`), NOT the symmetric `\b…\b`: a pattern with a non-word edge (e.g. `-2`) still matches `"abc -2 foo"`. The oracle reproduces this with `\b{start-half}…\b{end-half}`.
  - **Sequential walk** — uses the single-threaded `ignore::Walk`, not `WalkParallel`.  The sink is a non-`Sync` `&mut FnMut` and batch ordering must be deterministic for the oracle proptests; the workbench already runs the whole call off the UI thread.
  - **Gitignore in a non-git root** — when `opts.gitignore` is true the walk sets `require_git(false)` so a plain (non-`.git`) project root still honours `.gitignore` (spec D9).
  - **Override precedence** — include/exclude globs are `ignore::overrides`; a non-`!` include whitelist re-includes a gitignored file (ripgrep `-g` semantics).  With both glob lists empty, NO override is attached (every file passes).
  - **Resilience** — a single unreadable entry / per-file I/O error is skipped (the walk continues); only a fatal non-I/O walk error becomes `SearchError::Walk`.  A matcher build failure → `SearchError::Regex`; a malformed glob → `SearchError::Glob`.
  - **Cancellation** — `token.is_cancelled()` is polled before the walk, between files, and inside the per-file sink; a pre-cancelled token yields **zero** batches and a mid-search cancel emits nothing past the cancel point (Invariant 4).

### Task 4 — shipped (`crates/search/src/candidates.rs`)

- **`file_candidates(ws: &lini_fs::Workspace) -> Vec<Candidate>`** — pure over the
  in-memory `Workspace` tree (no disk I/O).  Walks [`Workspace::flatten`] in
  deterministic dirs-first / case-insensitive-name order, filters to
  [`FileKind::File`] nodes, assigns 0-based sequential `Candidate::id`s, and uses
  the **root-relative** path string as `Candidate::text`.  Only the *currently-loaded*
  file set is enumerated — unloaded directories contribute no candidates (see module
  docs for the future-enhancement note).  An empty or fully-collapsed workspace
  yields `[]`.

## Allowed dependencies

Internal (workspace) crates — strictly lower-layer per the Constitution's layering law:

- `lini-core` (L0) — shared primitives and error helpers
- `lini-fs` (L1) — candidate enumeration from `fs::Workspace`; shared path/error types.
  **NOT** used for the bulk content read (spec D2: the ripgrep walk replaces single-file
  `FileSystemProvider` calls for project-wide scanning — see Invariants).

External crates (all pinned as ONE locked unit in `[workspace.dependencies]`):

- `grep` — ripgrep search-pattern abstraction
- `grep-searcher` — file searcher driving `Searcher` + `Sink`
- `grep-regex` — `RegexMatcher` bridging `grep` ↔ Rust `regex`
- `ignore` — gitignore-aware parallel directory walk (shared with `lini-fs`)
- `regex` — regular expression engine (underlying `grep-regex`)
- `nucleo` — pure fuzzy matcher (powers `FuzzyMatcher`)
- `thiserror` — structured `SearchError` enum (library error convention)

Dev-only:

- `proptest` — ranking invariant proptests (Task 2) and content-search oracle proptests (Task 3)
- `tempfile` — temp-dir fixtures for content-search oracle tests (Task 3)

## Invariants

1. **Never panic in production code.**  Every error is a typed `SearchError` variant returned as
   `Err(…)`.  No `unwrap()`/`expect()` outside `#[cfg(test)]`.

2. **Content scan is the ONLY disk seam and is deliberately native ripgrep.**  `ContentSearch::run`
   builds its own `ignore::WalkBuilder` and `grep_searcher::Searcher` from the root `&Path`;
   it does NOT call `fs::FileSystemProvider` for file content reads.  The `search → fs` arrow is
   used ONLY for candidate enumeration (`file_candidates`) + shared path/error types (spec D2).

3. **Fuzzy matcher is pure over injected strings.**  `FuzzyMatcher::match` never reads from disk,
   never allocates beyond the result `Vec<Scored>`, and is safe to call from any thread.

4. **Epoch cancellation is respected.**  `ContentSearch::run` checks `token.is_cancelled()` between
   batches and files; once cancelled it returns early and installs nothing further.  A superseded
   `SearchToken` epoch never causes stale results to be painted.

5. **Deterministic output.**  Given the same inputs, `FuzzyMatcher::match` always returns the same
   ranked `Vec<Scored>` — ties broken by `Candidate.id` ascending — so UI stability tests are
   reproducible without seed injection.

6. **`missing_docs` is denied.**  Every `pub` item has a rustdoc comment explaining the *why*.

## Patterns

- **Batch streaming for content search**: `ContentSearch::run` calls `sink(&mut dyn FnMut(Vec<Match>))`
  with chunks of results rather than collecting a single giant `Vec<Match>`.  This enables
  incremental UI install (spec D3) and keeps peak memory bounded on large projects.

- **`SearchToken` for cancel/epoch**: construct a `SearchToken` per query; the workbench passes a
  clone to the background task and calls `token.cancel()` on a new keystroke or drop.  Check
  `token.is_cancelled()` between each file / batch.

- **Oracle proptests for content correctness** (Task 3): the streamed `Match` set is verified
  against a synchronous in-test re-walk + `regex::Regex` over the same temp-dir tree (the oracle
  pattern mirrors `lini-fs`'s tree-diff oracle tests).

- **`FuzzyMatcher` ranking proptests** (Task 2): assert exact-prefix beats pure-subsequence,
  empty pattern returns all candidates in input order, ties are deterministically id-ordered.

## Anti-patterns

- **No GPUI anywhere in this crate.**  Not even `#[cfg(test)]`.  Use `lini-workbench` for all
  rendering and scheduling.
- **No `lini-syntax` dependency.**  Symbols are fed into `FuzzyMatcher` as plain `Candidate`
  strings by the workbench (spec D4); this crate never imports tree-sitter types.
- **No async in this crate.**  `ContentSearch::run` is a synchronous blocking call.  The workbench
  spawns it on a background executor.
- **No `unwrap()`/`expect()` outside `#[cfg(test)]`.**  Covered by the workspace `deny` lint.
- **Do not route content reads through `fs::FileSystemProvider`.**  The bulk content scan MUST use
  `ignore::WalkBuilder` + `grep_searcher::Searcher` directly (spec D2).

## How to extend

- **Add a new query kind** (e.g., glob-only): add a variant to `QueryKind`, update
  `ContentSearch::run`'s matcher-construction logic, add a proptest oracle case.
- **Add a new filter** (e.g., file-size limit): add a field to `SearchOpts`, thread it through
  `WalkBuilder`.
- **Change scoring / ranking**: implement in `FuzzyMatcher`; update the ranking proptests in
  `fuzzy.rs` to assert the new invariant.
- See `docs/workflows/add-a-crate.md` for general crate conventions.

## Tests

- **`crates/search/src/fuzzy.rs` (Task 2):** proptest ranking invariants — exact-prefix outscores
  subsequence, empty pattern → all in input order, ties broken by id, scores are deterministic.
  ≥90% coverage (pure crate; the coverage gate is active — see `xtask/src/coverage.rs`
  `PURE_CRATES`).

- **`crates/search/src/content.rs` (Task 3):** temp-dir oracle proptests — streamed match set
  equals a synchronous re-walk + `regex` over the same tree; cancellation prefix property;
  malformed regex → `SearchError` not panic.  ≥90% coverage.

- **`crates/search/src/candidates.rs` (Task 4):** headless over `fs::InMemoryFs` — file paths
  round-trip, dirs excluded, ids unique and stable.  ≥90% coverage.

- All tests are deterministic (no unseeded random), headless (no GPUI, no watcher threads), and
  run under `cargo xtask check` without requiring a display server.

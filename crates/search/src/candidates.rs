//! Candidate enumeration from the `fs` [`Workspace`] tree (Quick-Open seam, spec D2).
//!
//! This module owns the **`search → fs`** arrow: it bridges the in-memory file tree
//! maintained by [`lini_fs::Workspace`] into the opaque [`Candidate`] list consumed
//! by [`crate::FuzzyMatcher::match_candidates`].
//!
//! # Scope and intentional limitations
//!
//! The [`lini_fs::Workspace`] tree is **lazy** — only directories that have been
//! explicitly expanded have their children loaded in memory.  Accordingly,
//! [`file_candidates`] enumerates **only the currently-loaded file set**: it
//! produces candidates for every file node reachable through the loaded subtree and
//! nothing more.  A full-tree eager walk (reading every unloaded directory from disk
//! on demand) is a documented future enhancement and is intentionally **out of scope**
//! for this task.
//!
//! This means the candidate list grows incrementally as the user expands directories
//! in the explorer.  The workbench is responsible for re-calling [`file_candidates`]
//! whenever the workspace tree changes (after an expand, after a watch event, etc.)
//! to keep the Quick-Open list fresh.
//!
//! # Determinism
//!
//! Traversal order follows [`lini_fs::Workspace::flatten`], which already produces a
//! deterministic, dirs-first / case-insensitive-name walk of the loaded visible rows.
//! Candidates are assigned 0-based sequential [`Candidate::id`]s in that order, so
//! the same workspace state always yields the same `(id, text)` pairs.
//!
//! [`lini_fs::Workspace`]: lini_fs::Workspace

use lini_fs::{FileKind, Workspace};

use crate::types::Candidate;

// ── Named constant ─────────────────────────────────────────────────────────────

/// The starting value for the sequential `Candidate::id` counter.
///
/// Using a named constant (rather than an inline `0_u32`) makes the intent
/// explicit and centralises any future change to the id-allocation scheme.
const FIRST_CANDIDATE_ID: u32 = 0;

// ── Public API ─────────────────────────────────────────────────────────────────

/// Enumerate **file** candidates from the currently-loaded `fs` [`Workspace`] tree.
///
/// Walks the loaded rows produced by [`Workspace::flatten`], filters to nodes with
/// [`FileKind::File`], and returns a [`Vec<Candidate>`] where each entry carries:
///
/// - `id` — a 0-based running index in deterministic traversal order (dirs-first,
///   case-insensitive name, matching the explorer sort).  Ids are stable within a
///   single call and unique within the returned set.
/// - `text` — the **relative** path of the file with respect to the workspace root,
///   using the platform's native path separator (e.g. `"src/main.rs"` or
///   `"src\\main.rs"` on Windows).  Relative paths are stable under workspace
///   relocation and are the canonical display strings shown in the Quick-Open UI.
///
/// # Loaded-only guarantee
///
/// Only nodes whose ancestor directories have been expanded (and therefore have
/// loaded children in memory) appear in the output.  See the [module-level docs] for
/// the rationale and the future-enhancement note.
///
/// [module-level docs]: self
///
/// # Pure over the in-memory tree
///
/// This function does **not** perform any disk I/O.  It operates entirely on the
/// in-memory arena maintained by [`Workspace`].  The content read that powers
/// project-wide search lives in [`crate::content::ContentSearch::run`] and is
/// deliberately separate (spec D2).
///
/// # Example
///
/// ```ignore
/// // (Requires a seeded InMemoryFs — see the unit tests in this module.)
/// let candidates = file_candidates(&workspace);
/// assert!(candidates.iter().all(|c| !c.text.is_empty()));
/// ```
pub fn file_candidates(ws: &Workspace) -> Vec<Candidate> {
    let root_path = match ws.get(ws.root_id()) {
        Some(root) => root.path.clone(),
        // An empty / invalid workspace yields no candidates.
        None => return Vec::new(),
    };

    let rows = ws.flatten();

    let mut candidates = Vec::new();
    let mut next_id: u32 = FIRST_CANDIDATE_ID;

    for row in &rows {
        if row.kind != FileKind::File {
            // Directories are not candidates — they are never opened as file buffers.
            continue;
        }

        let node = match ws.get(row.id) {
            Some(n) => n,
            // Should not happen: flatten only emits live arena slots.
            None => continue,
        };

        // Compute the relative path: strip the root prefix so the display string
        // is stable under workspace relocation and readable in the Quick-Open UI.
        let relative = match node.path.strip_prefix(&root_path) {
            Ok(rel) => rel.to_string_lossy().into_owned(),
            Err(_) => {
                // Fallback: use the absolute path string.  This can only happen
                // when a node's path does not start with the root, which should
                // be structurally impossible in a well-formed Workspace.
                node.path.to_string_lossy().into_owned()
            }
        };

        candidates.push(Candidate {
            id: next_id,
            text: relative,
        });
        next_id = next_id.saturating_add(1);
    }

    candidates
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::{
        path::{Path, PathBuf},
        sync::Arc,
    };

    use lini_fs::{FileSystemProvider, InMemoryFs, NoIgnore, Workspace};

    use super::*;

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// Seed a typical project tree:
    /// ```text
    /// /root/
    ///   src/          (dir)
    ///     main.rs     (file)
    ///     lib.rs      (file)
    ///   tests/        (dir)
    ///     integration.rs (file)
    ///   Cargo.toml    (file)
    ///   README.md     (file)
    /// ```
    fn seeded_fs() -> InMemoryFs {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.create_dir(Path::new("/root/src")).unwrap();
        fs.create_dir(Path::new("/root/tests")).unwrap();
        fs.write(Path::new("/root/src/main.rs"), b"fn main(){}")
            .unwrap();
        fs.write(Path::new("/root/src/lib.rs"), b"// lib").unwrap();
        fs.write(Path::new("/root/tests/integration.rs"), b"// tests")
            .unwrap();
        fs.write(Path::new("/root/Cargo.toml"), b"[package]")
            .unwrap();
        fs.write(Path::new("/root/README.md"), b"# lini").unwrap();
        fs
    }

    fn open_ws(fs: InMemoryFs) -> Workspace {
        Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore))
    }

    /// Expand root then all immediate child directories via `flatten()` rows
    /// (the only public API available outside `lini-fs`).
    fn expand_all(ws: &mut Workspace) {
        ws.expand(ws.root_id()).unwrap();
        // Collect all dir-kind rows visible after expanding root and expand them.
        // We iterate by collecting ids first to avoid borrowing ws while mutating.
        let dir_ids: Vec<_> = ws
            .flatten()
            .into_iter()
            .filter(|r| r.kind == FileKind::Dir)
            .map(|r| r.id)
            .collect();
        for id in dir_ids {
            ws.expand(id).unwrap();
        }
    }

    // ── Empty workspace (no directories expanded) ─────────────────────────────

    #[test]
    fn empty_workspace_yields_no_candidates() {
        // Root is Unloaded → flatten() is empty → no candidates.
        let ws = open_ws(seeded_fs());
        assert!(file_candidates(&ws).is_empty());
    }

    // ── Partial expansion: only root expanded ─────────────────────────────────

    #[test]
    fn root_only_expanded_yields_only_top_level_files() {
        let mut ws = open_ws(seeded_fs());
        ws.expand(ws.root_id()).unwrap();

        let candidates = file_candidates(&ws);

        // Only the two top-level files (Cargo.toml, README.md) are loaded at this
        // depth; src/ and tests/ are dirs and their children are unloaded.
        let texts: Vec<&str> = candidates.iter().map(|c| c.text.as_str()).collect();
        assert!(
            texts.contains(&"Cargo.toml"),
            "missing Cargo.toml: {texts:?}"
        );
        assert!(texts.contains(&"README.md"), "missing README.md: {texts:?}");
        // No directory names in candidates.
        assert!(
            !texts.contains(&"src"),
            "directory 'src' must not be a candidate"
        );
        assert!(
            !texts.contains(&"tests"),
            "directory 'tests' must not be a candidate"
        );
        // Sub-files not yet loaded.
        assert!(
            !texts.iter().any(|t| t.contains("main.rs")),
            "main.rs should not be loaded yet"
        );
    }

    // ── Full expansion: all dirs expanded ─────────────────────────────────────

    #[test]
    fn all_dirs_expanded_yields_all_file_candidates() {
        let mut ws = open_ws(seeded_fs());
        expand_all(&mut ws);

        let candidates = file_candidates(&ws);
        let texts: Vec<&str> = candidates.iter().map(|c| c.text.as_str()).collect();

        // All five files must be present.
        let expected = [
            "Cargo.toml",
            "README.md",
            "src/main.rs",
            "src/lib.rs",
            "tests/integration.rs",
        ];
        for exp in expected {
            // Use a contains check for path separator portability.
            let normalised = exp.replace('/', std::path::MAIN_SEPARATOR_STR);
            assert!(
                texts.iter().any(|t| *t == normalised),
                "missing expected candidate '{normalised}' in {texts:?}"
            );
        }
        // Exactly five — no directory entries leaked in.
        assert_eq!(
            candidates.len(),
            5,
            "unexpected candidate count: {candidates:?}"
        );
    }

    // ── Directories are excluded ───────────────────────────────────────────────

    #[test]
    fn directories_are_never_candidates() {
        let mut ws = open_ws(seeded_fs());
        expand_all(&mut ws);

        let candidates = file_candidates(&ws);
        let root_path = ws.get(ws.root_id()).unwrap().path.clone();
        for c in &candidates {
            let abs = root_path.join(&c.text);
            let node = ws.node_at_path(&abs).and_then(|id| ws.get(id));
            if let Some(n) = node {
                assert_eq!(
                    n.kind,
                    FileKind::File,
                    "candidate '{}' resolves to a non-file node",
                    c.text
                );
            }
        }
    }

    // ── Id uniqueness and stability ───────────────────────────────────────────

    #[test]
    fn ids_are_unique_within_a_call() {
        let mut ws = open_ws(seeded_fs());
        expand_all(&mut ws);

        let candidates = file_candidates(&ws);
        let mut ids: Vec<u32> = candidates.iter().map(|c| c.id).collect();
        let original_len = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), original_len, "duplicate ids found");
    }

    #[test]
    fn ids_are_stable_across_consecutive_calls() {
        let mut ws = open_ws(seeded_fs());
        ws.expand(ws.root_id()).unwrap();

        let first = file_candidates(&ws);
        let second = file_candidates(&ws);

        assert_eq!(
            first, second,
            "consecutive calls must return identical candidates"
        );
    }

    // ── Relative paths resolve back to real nodes ─────────────────────────────

    #[test]
    fn relative_text_resolves_to_node_under_root() {
        let mut ws = open_ws(seeded_fs());
        expand_all(&mut ws);

        let root_path = ws.get(ws.root_id()).unwrap().path.clone();
        let candidates = file_candidates(&ws);

        for c in &candidates {
            let abs = root_path.join(&c.text);
            assert!(
                ws.node_at_path(&abs).is_some(),
                "candidate '{}' does not resolve to a known node (abs = {abs:?})",
                c.text
            );
        }
    }

    // ── Starting id is 0 ─────────────────────────────────────────────────────

    #[test]
    fn first_candidate_id_is_zero() {
        let mut ws = open_ws(seeded_fs());
        ws.expand(ws.root_id()).unwrap();

        let candidates = file_candidates(&ws);
        assert!(!candidates.is_empty(), "expected at least one candidate");
        assert_eq!(candidates[0].id, 0, "first candidate id must be 0");
    }

    // ── Ids are sequential ────────────────────────────────────────────────────

    #[test]
    fn ids_are_sequential_from_zero() {
        let mut ws = open_ws(seeded_fs());
        expand_all(&mut ws);

        let candidates = file_candidates(&ws);
        for (i, c) in candidates.iter().enumerate() {
            assert_eq!(
                c.id, i as u32,
                "id at index {i} must equal {i}, got {}",
                c.id
            );
        }
    }

    // ── Expanded vs collapsed yields deterministic loaded set ─────────────────

    #[test]
    fn collapsed_dir_children_not_included() {
        let mut ws = open_ws(seeded_fs());
        ws.expand(ws.root_id()).unwrap();

        // Find src/ via node_at_path (public API) — dirs-first so it exists.
        let src_id = ws.node_at_path(Path::new("/root/src")).unwrap();
        ws.expand(src_id).unwrap();
        ws.collapse(src_id);

        let candidates = file_candidates(&ws);
        let texts: Vec<&str> = candidates.iter().map(|c| c.text.as_str()).collect();

        // Top-level files appear (root is expanded).
        assert!(texts.contains(&"Cargo.toml"));
        assert!(texts.contains(&"README.md"));
        // src/ children are not in flatten() (src is collapsed).
        assert!(
            !texts
                .iter()
                .any(|t| t.contains("main.rs") || t.contains("lib.rs")),
            "collapsed dir children must not appear in candidates: {texts:?}"
        );
    }

    // ── Workspace with only a root dir and no children ────────────────────────

    #[test]
    fn empty_dir_workspace_yields_no_candidates() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/empty")).unwrap();
        let mut ws = Workspace::open(PathBuf::from("/empty"), Arc::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();

        assert!(file_candidates(&ws).is_empty());
    }
}

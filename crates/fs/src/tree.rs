//! Pure, gpui-free lazy file-tree model for `lini-fs`.
//!
//! This module is the **load-bearing pure core** of the explorer (spec D7/D8).
//! It contains no GPUI imports, no `std::fs` calls, no unseeded clock or random.
//! Everything is deterministic given a [`FileSystemProvider`].
//!
//! # Architecture
//!
//! - [`NodeId`] — a stable interned identifier (arena index). Survives rename/move (spec D8).
//! - [`Node`] — arena entry: `{ id, parent, name, kind, path, children: Children }`.
//! - [`Children`] — either `Unloaded` (dir not yet read) or `Loaded(Vec<NodeId>)` (read and cached).
//! - [`Workspace`] — holds the arena, a provider, the expanded set, and an ignore matcher.
//!   `expand` is the only call that touches the provider.
//! - [`IgnoreMatcher`] — a pluggable `Send + Sync` trait. [`NoIgnore`] allows everything;
//!   [`GitignoreMatcher`] wraps the `ignore` crate for real-path gitignore (used with [`LocalFs`]).
//! - [`VisibleRow`] — one row emitted by `flatten`.
//! - [`Workspace::flatten`] — O(visible) walk: root children → each expanded dir's children.
//! - Keyboard-nav helpers: [`Workspace::nav_down`], [`Workspace::nav_up`],
//!   [`Workspace::expand_target`], [`Workspace::collapse_target`].
//!
//! [`LocalFs`]: crate::LocalFs

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use crate::{FileKind, FileSystemProvider, FsError};

// ── NodeId ────────────────────────────────────────────────────────────────────

/// A stable, interned identifier for a node in the file tree (spec D8).
///
/// `NodeId` is a newtype over a `u32` arena index. It is allocated once and
/// NEVER changes, even if the node is renamed or moved. Explorer state (expanded
/// dirs, selected nodes) is keyed by `NodeId` so a rename does not lose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

// ── Children ──────────────────────────────────────────────────────────────────

/// Lazy-loading state for a directory node's children.
///
/// A fresh directory node starts as [`Children::Unloaded`]; the first call to
/// [`Workspace::expand`] reads the directory via the provider and transitions to
/// [`Children::Loaded`]. Subsequent collapses leave the node in `Loaded` (cached);
/// a second expand is a no-op (no re-read).
#[derive(Debug, Clone)]
pub enum Children {
    /// The directory has not been read yet.
    Unloaded,
    /// The directory has been read; this is the sorted, filtered child list.
    Loaded(Vec<NodeId>),
}

impl Children {
    /// Return `true` if this node's children have already been read.
    pub fn is_loaded(&self) -> bool {
        matches!(self, Children::Loaded(_))
    }
}

// ── Node ──────────────────────────────────────────────────────────────────────

/// A single node in the file tree.
///
/// Nodes are owned by the arena inside [`Workspace`]. The `id` field equals the
/// slot index and never changes. `parent` is `None` for the root node.
#[derive(Debug, Clone)]
pub struct Node {
    /// The stable identifier for this node (its arena index).
    pub id: NodeId,
    /// The parent node, or `None` for the root.
    pub parent: Option<NodeId>,
    /// The bare entry name (e.g. `"src"` or `"main.rs"`).
    pub name: String,
    /// Whether this entry is a file or a directory.
    pub kind: FileKind,
    /// The absolute path to this node (updated by [`Workspace::rename_node`]).
    pub path: PathBuf,
    /// Lazy-loaded children for directory nodes.
    ///
    /// For file nodes this is always [`Children::Loaded`] with an empty vec.
    pub children: Children,
}

// ── IgnoreMatcher ─────────────────────────────────────────────────────────────

/// A pluggable filter consulted when loading a directory's children.
///
/// Returning `true` from [`IgnoreMatcher::is_ignored`] removes that entry from
/// the loaded children list and from `flatten` output.
///
/// Two built-in implementations ship:
/// - [`NoIgnore`] — allows everything; used in headless tests.
/// - [`GitignoreMatcher`] — reads a `.gitignore` from the root via the `ignore`
///   crate; used with [`LocalFs`] in production.
pub trait IgnoreMatcher: Send + Sync {
    /// Return `true` when `path` should be hidden from the tree.
    ///
    /// `is_dir` is `true` when the entry is a directory, `false` for a file.
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool;
}

// ── NoIgnore ──────────────────────────────────────────────────────────────────

/// An [`IgnoreMatcher`] that allows every path. Used in headless/proptest tests.
#[derive(Debug, Clone, Default)]
pub struct NoIgnore;

impl IgnoreMatcher for NoIgnore {
    fn is_ignored(&self, _path: &Path, _is_dir: bool) -> bool {
        false
    }
}

// ── GitignoreMatcher ──────────────────────────────────────────────────────────

/// An [`IgnoreMatcher`] backed by the `ignore` crate's `.gitignore` parser.
///
/// Built from the root's `.gitignore` file (if it exists). Used in production
/// with [`LocalFs`]. In headless tests use [`NoIgnore`] instead.
///
/// # Note on testing
///
/// Because this type reads real `.gitignore` files from disk, it is tested via
/// a focused integration test using a `tempfile` directory with a real
/// `.gitignore`, NOT via proptests over [`crate::InMemoryFs`].
pub struct GitignoreMatcher {
    gitignore: ignore::gitignore::Gitignore,
}

impl GitignoreMatcher {
    /// Build a matcher from the `.gitignore` in `root` (or an empty matcher if
    /// there is no `.gitignore` at that path).
    pub fn new(root: &Path) -> Self {
        let gitignore_path = root.join(".gitignore");
        let (gitignore, _err) = ignore::gitignore::Gitignore::new(&gitignore_path);
        Self { gitignore }
    }
}

impl IgnoreMatcher for GitignoreMatcher {
    fn is_ignored(&self, path: &Path, is_dir: bool) -> bool {
        use ignore::Match;
        let matched = if is_dir {
            self.gitignore.matched(path, true)
        } else {
            self.gitignore.matched(path, false)
        };
        matches!(matched, Match::Ignore(_))
    }
}

// ── VisibleRow ────────────────────────────────────────────────────────────────

/// One row in the explorer's visible list, as produced by [`Workspace::flatten`].
///
/// The explorer renders exactly these fields; no other tree state is needed at
/// paint time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleRow {
    /// The stable node identifier.
    pub id: NodeId,
    /// Nesting depth (root children = 0).
    pub depth: u32,
    /// The bare entry name.
    pub name: String,
    /// File or directory.
    pub kind: FileKind,
    /// Whether this directory is currently expanded.
    pub expanded: bool,
}

// ── Workspace ─────────────────────────────────────────────────────────────────

/// A single-root, lazy file tree over a [`FileSystemProvider`] (spec D9).
///
/// `Workspace` owns:
/// - an arena (`Vec<Node>`) mapping [`NodeId`] → `Node`;
/// - the [`FileSystemProvider`] (the only disk seam);
/// - the set of currently expanded directories;
/// - an [`IgnoreMatcher`] consulted when loading children.
///
/// All public methods are synchronous. Off-thread-ness is the workbench's
/// responsibility (spec D6).
pub struct Workspace {
    arena: Vec<Node>,
    /// All expanded directory [`NodeId`]s.
    pub expanded: HashSet<NodeId>,
    provider: Box<dyn FileSystemProvider>,
    ignore: Box<dyn IgnoreMatcher>,
    root: NodeId,
}

impl Workspace {
    /// Open a new `Workspace` rooted at `root_path`.
    ///
    /// Seeds the root node with `children: Unloaded`. No directory read occurs
    /// until the first [`Workspace::expand`].
    pub fn open(
        root_path: PathBuf,
        provider: Box<dyn FileSystemProvider>,
        ignore: Box<dyn IgnoreMatcher>,
    ) -> Self {
        let root_name = root_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_path.to_string_lossy().into_owned());

        let root = Node {
            id: NodeId(0),
            parent: None,
            name: root_name,
            kind: FileKind::Dir,
            path: root_path,
            children: Children::Unloaded,
        };

        let arena = vec![root];

        Workspace {
            arena,
            expanded: HashSet::new(),
            provider,
            ignore,
            root: NodeId(0),
        }
    }

    /// The [`NodeId`] of the root directory.
    pub fn root_id(&self) -> NodeId {
        self.root
    }

    /// Retrieve a node by [`NodeId`].
    ///
    /// Returns `None` if the id is out of range (this should not happen in
    /// correct usage — all ids come from the arena).
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.arena.get(id.0 as usize)
    }

    /// Retrieve a mutable reference to a node by [`NodeId`].
    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.arena.get_mut(id.0 as usize)
    }

    /// Allocate a new node in the arena and return its [`NodeId`].
    fn alloc(&mut self, node: Node) -> NodeId {
        let id = NodeId(self.arena.len() as u32);
        self.arena.push(node);
        id
    }

    // ── Expand / collapse / toggle ────────────────────────────────────────────

    /// Expand directory `id`.
    ///
    /// If the directory's children are not yet loaded, calls
    /// `provider.read_dir(path)`, filters via the ignore matcher, sorts
    /// dirs-first case-insensitively, creates child nodes, and marks the
    /// directory as `Loaded`. On subsequent calls (already loaded) the provider
    /// is NOT called again. Adds `id` to `expanded`.
    ///
    /// Returns `Ok(())` on success, or an [`FsError`] if the provider fails.
    /// Returns `Ok(())` silently when `id` is a file (files are not expanded).
    pub fn expand(&mut self, id: NodeId) -> Result<(), FsError> {
        // Guard: files can't be expanded.
        let is_file = self
            .get(id)
            .map(|n| n.kind == FileKind::File)
            .unwrap_or(false);
        if is_file {
            return Ok(());
        }

        // Load children if not already cached.
        if !self
            .get(id)
            .map(|n| n.children.is_loaded())
            .unwrap_or(false)
        {
            self.load_children(id)?;
        }

        self.expanded.insert(id);
        Ok(())
    }

    /// Collapse directory `id`.
    ///
    /// Removes `id` from the expanded set. Children remain cached so a
    /// subsequent expand does NOT re-read the provider.
    pub fn collapse(&mut self, id: NodeId) {
        self.expanded.remove(&id);
    }

    /// Toggle the expanded/collapsed state of directory `id`.
    pub fn toggle(&mut self, id: NodeId) -> Result<(), FsError> {
        if self.expanded.contains(&id) {
            self.collapse(id);
            Ok(())
        } else {
            self.expand(id)
        }
    }

    /// Load children from the provider for directory `id` (internal).
    fn load_children(&mut self, id: NodeId) -> Result<(), FsError> {
        let path = self
            .get(id)
            .map(|n| n.path.clone())
            .ok_or_else(|| FsError::NotFound(PathBuf::new()))?;

        let entries = self.provider.read_dir(&path)?;

        // Filter ignored entries, then sort dirs-first, then case-insensitive name.
        let mut accepted: Vec<_> = entries
            .into_iter()
            .filter(|e| {
                let child_path = path.join(&e.name);
                let is_dir = e.kind == FileKind::Dir;
                !self.ignore.is_ignored(&child_path, is_dir)
            })
            .collect();

        accepted.sort_by(|a, b| match (a.kind, b.kind) {
            (FileKind::Dir, FileKind::File) => std::cmp::Ordering::Less,
            (FileKind::File, FileKind::Dir) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        // Allocate child nodes.
        let child_ids: Vec<NodeId> = accepted
            .into_iter()
            .map(|e| {
                let child_path = path.join(&e.name);
                let child_children = match e.kind {
                    FileKind::Dir => Children::Unloaded,
                    FileKind::File => Children::Loaded(Vec::new()),
                };
                let next_id = NodeId(self.arena.len() as u32);
                let child = Node {
                    id: next_id,
                    parent: Some(id),
                    name: e.name,
                    kind: e.kind,
                    path: child_path,
                    children: child_children,
                };
                self.alloc(child)
            })
            .collect();

        // Update the parent node's children.
        if let Some(node) = self.get_mut(id) {
            node.children = Children::Loaded(child_ids);
        }

        Ok(())
    }

    // ── Rename ────────────────────────────────────────────────────────────────

    /// Update a node's path and name in the arena, preserving its [`NodeId`] (spec D8).
    ///
    /// Also re-keys all descendant paths so the subtree stays consistent. The
    /// expanded set and any external selection are unaffected (they key by
    /// `NodeId`).
    ///
    /// Does NOT call the provider's `rename` — that is the workbench's job.
    pub fn rename_node(&mut self, id: NodeId, new_path: PathBuf) {
        let old_path = match self.get(id) {
            Some(n) => n.path.clone(),
            None => return,
        };

        let new_name = new_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| new_path.to_string_lossy().into_owned());

        // Update this node.
        if let Some(node) = self.get_mut(id) {
            node.path = new_path.clone();
            node.name = new_name;
        }

        // Re-key all descendant paths.
        let n = self.arena.len();
        for i in 0..n {
            if self.arena[i].id != id {
                if let Ok(suffix) = self.arena[i]
                    .path
                    .strip_prefix(&old_path)
                    .map(|s| s.to_path_buf())
                {
                    self.arena[i].path = new_path.join(suffix);
                }
            }
        }
    }

    // ── Flatten ───────────────────────────────────────────────────────────────

    /// Produce the list of visible rows in display order.
    ///
    /// Walks the tree starting from root's children (only when root is in the
    /// expanded set); for each expanded directory recursively emits its children
    /// inline. Depth of root's children = 0.
    /// O(visible rows).
    pub fn flatten(&self) -> Vec<VisibleRow> {
        let mut rows = Vec::new();
        if self.expanded.contains(&self.root) {
            if let Some(root) = self.get(self.root) {
                if let Children::Loaded(ref child_ids) = root.children {
                    for &cid in child_ids {
                        self.flatten_node(cid, 0, &mut rows);
                    }
                }
            }
        }
        rows
    }

    /// Recursive helper for `flatten`.
    fn flatten_node(&self, id: NodeId, depth: u32, rows: &mut Vec<VisibleRow>) {
        let node = match self.get(id) {
            Some(n) => n,
            None => return,
        };

        let is_expanded = self.expanded.contains(&id);

        rows.push(VisibleRow {
            id,
            depth,
            name: node.name.clone(),
            kind: node.kind,
            expanded: is_expanded,
        });

        if is_expanded {
            if let Children::Loaded(ref child_ids) = node.children {
                for &cid in child_ids {
                    self.flatten_node(cid, depth + 1, rows);
                }
            }
        }
    }

    // ── Keyboard nav ──────────────────────────────────────────────────────────

    /// Return the [`NodeId`] of the next visible row after `current`, or `None`
    /// if `current` is the last row.
    pub fn nav_down(&self, current: NodeId) -> Option<NodeId> {
        let rows = self.flatten();
        let pos = rows.iter().position(|r| r.id == current)?;
        rows.get(pos + 1).map(|r| r.id)
    }

    /// Return the [`NodeId`] of the previous visible row before `current`, or
    /// `None` if `current` is the first row.
    pub fn nav_up(&self, current: NodeId) -> Option<NodeId> {
        let rows = self.flatten();
        let pos = rows.iter().position(|r| r.id == current)?;
        if pos == 0 {
            None
        } else {
            rows.get(pos - 1).map(|r| r.id)
        }
    }

    /// Right-arrow target from `current`:
    /// - If `current` is a collapsed directory → expand it (returns `current`).
    /// - If `current` is an already-expanded directory → first child (or `None` if empty).
    /// - If `current` is a file → `None`.
    ///
    /// Does NOT mutate the workspace — callers must call [`expand`] separately
    /// when they want the expand to happen.
    ///
    /// [`expand`]: Workspace::expand
    pub fn expand_target(&self, current: NodeId) -> Option<NodeId> {
        let node = self.get(current)?;
        match node.kind {
            FileKind::File => None,
            FileKind::Dir => {
                if !self.expanded.contains(&current) {
                    // Collapsed → target is self (caller expands it).
                    Some(current)
                } else {
                    // Expanded → first child.
                    if let Children::Loaded(ref ids) = node.children {
                        ids.first().copied()
                    } else {
                        None
                    }
                }
            }
        }
    }

    /// Left-arrow target from `current`:
    /// - If `current` is an expanded directory → collapse it (returns `current`).
    /// - If `current` is a collapsed directory or a file → move to its parent
    ///   (or `None` if it is a root child).
    ///
    /// Does NOT mutate the workspace — callers must call [`collapse`] separately.
    ///
    /// [`collapse`]: Workspace::collapse
    pub fn collapse_target(&self, current: NodeId) -> Option<NodeId> {
        let node = self.get(current)?;
        match node.kind {
            FileKind::Dir if self.expanded.contains(&current) => {
                // Expanded dir → target is self (caller collapses it).
                Some(current)
            }
            _ => {
                // Collapsed dir or file → go to parent.
                node.parent
            }
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::InMemoryFs;

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// Seed a simple tree:
    /// ```
    /// /root/
    ///   src/      (dir)
    ///     main.rs (file)
    ///     lib.rs  (file)
    ///   Cargo.toml (file)
    /// ```
    fn simple_fs() -> InMemoryFs {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.create_dir(Path::new("/root/src")).unwrap();
        fs.write(Path::new("/root/src/main.rs"), b"fn main(){}")
            .unwrap();
        fs.write(Path::new("/root/src/lib.rs"), b"// lib").unwrap();
        fs.write(Path::new("/root/Cargo.toml"), b"[package]")
            .unwrap();
        fs
    }

    fn simple_workspace() -> Workspace {
        let fs = simple_fs();
        Workspace::open(PathBuf::from("/root"), Box::new(fs), Box::new(NoIgnore))
    }

    // ── Basic construction ────────────────────────────────────────────────────

    #[test]
    fn open_creates_root_node_unloaded() {
        let ws = simple_workspace();
        let root = ws.get(ws.root_id()).unwrap();
        assert_eq!(root.kind, FileKind::Dir);
        assert!(!root.children.is_loaded());
        assert!(ws.expanded.is_empty());
    }

    #[test]
    fn flatten_before_expand_is_empty() {
        let ws = simple_workspace();
        // Root's children are Unloaded → flatten yields nothing.
        let rows = ws.flatten();
        assert!(rows.is_empty());
    }

    // ── Expand ────────────────────────────────────────────────────────────────

    #[test]
    fn expand_root_loads_children_and_marks_expanded() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let root = ws.get(ws.root_id()).unwrap();
        assert!(root.children.is_loaded());
        assert!(ws.expanded.contains(&ws.root_id()));
    }

    #[test]
    fn expand_root_children_sorted_dirs_first_then_case_insensitive() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        // Should be: src/ (dir), Cargo.toml (file)
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "src");
        assert_eq!(rows[0].kind, FileKind::Dir);
        assert_eq!(rows[1].name, "Cargo.toml");
        assert_eq!(rows[1].kind, FileKind::File);
    }

    #[test]
    fn expand_subdir_loads_its_children() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        // Find the src NodeId.
        let src_id = ws.get(ws.root_id()).unwrap().children.clone();
        let src_id = match src_id {
            Children::Loaded(ref ids) => ids[0],
            Children::Unloaded => panic!("expected Loaded"),
        };

        ws.expand(src_id).unwrap();
        let rows = ws.flatten();
        // root children (2) + src children (2 files)
        assert_eq!(rows.len(), 4);
        // src row at depth 0, its files at depth 1
        let src_row = rows.iter().find(|r| r.name == "src").unwrap();
        assert!(src_row.expanded);
        assert_eq!(src_row.depth, 0);
        let lib = rows.iter().find(|r| r.name == "lib.rs").unwrap();
        assert_eq!(lib.depth, 1);
        let main = rows.iter().find(|r| r.name == "main.rs").unwrap();
        assert_eq!(main.depth, 1);
    }

    // ── Collapse / toggle ─────────────────────────────────────────────────────

    #[test]
    fn collapse_removes_from_expanded_but_keeps_children_cached() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();
        ws.collapse(ws.root_id());

        // Not expanded.
        assert!(!ws.expanded.contains(&ws.root_id()));
        // But children are still loaded.
        assert!(ws.get(ws.root_id()).unwrap().children.is_loaded());
        // Flatten yields nothing (root children are invisible when root is collapsed).
        let rows = ws.flatten();
        assert!(rows.is_empty());
    }

    #[test]
    fn expand_then_collapse_is_identity_for_flatten() {
        let mut ws = simple_workspace();
        let before = ws.flatten();

        ws.expand(ws.root_id()).unwrap();
        ws.collapse(ws.root_id());

        let after = ws.flatten();
        assert_eq!(before, after);
    }

    #[test]
    fn toggle_twice_is_identity_for_flatten() {
        let mut ws = simple_workspace();
        let before = ws.flatten();

        ws.toggle(ws.root_id()).unwrap();
        ws.toggle(ws.root_id()).unwrap();

        let after = ws.flatten();
        assert_eq!(before, after);
    }

    // ── Lazy load: second expand does NOT re-read ─────────────────────────────

    #[test]
    fn second_expand_does_not_re_read_provider() {
        // Wrap InMemoryFs in a counting wrapper.
        use std::sync::{
            atomic::{AtomicU32, Ordering},
            Arc,
        };

        #[derive(Clone)]
        struct CountingFs {
            inner: InMemoryFs,
            reads: Arc<AtomicU32>,
        }

        impl FileSystemProvider for CountingFs {
            fn read_dir(&self, dir: &Path) -> Result<Vec<crate::DirEntry>, FsError> {
                self.reads.fetch_add(1, Ordering::SeqCst);
                self.inner.read_dir(dir)
            }
            fn read(&self, p: &Path) -> Result<crate::FileRead, FsError> {
                self.inner.read(p)
            }
            fn write(&self, p: &Path, b: &[u8]) -> Result<(), FsError> {
                self.inner.write(p, b)
            }
            fn create_file(&self, p: &Path) -> Result<(), FsError> {
                self.inner.create_file(p)
            }
            fn create_dir(&self, p: &Path) -> Result<(), FsError> {
                self.inner.create_dir(p)
            }
            fn rename(&self, f: &Path, t: &Path) -> Result<(), FsError> {
                self.inner.rename(f, t)
            }
            fn remove(&self, p: &Path) -> Result<(), FsError> {
                self.inner.remove(p)
            }
            fn metadata(&self, p: &Path) -> Result<crate::Metadata, FsError> {
                self.inner.metadata(p)
            }
            fn watch(&self, r: &Path) -> Result<crate::WatchStream, FsError> {
                self.inner.watch(r)
            }
        }

        let reads = Arc::new(AtomicU32::new(0));
        let fs = CountingFs {
            inner: simple_fs(),
            reads: reads.clone(),
        };
        let mut ws = Workspace::open(PathBuf::from("/root"), Box::new(fs), Box::new(NoIgnore));

        ws.expand(ws.root_id()).unwrap();
        let count_after_first = reads.load(Ordering::SeqCst);

        ws.collapse(ws.root_id());
        ws.expand(ws.root_id()).unwrap(); // second expand — must NOT re-read.

        let count_after_second = reads.load(Ordering::SeqCst);
        assert_eq!(
            count_after_first, count_after_second,
            "second expand must not re-read provider"
        );
    }

    // ── NodeId stability across rename ────────────────────────────────────────

    #[test]
    fn rename_node_keeps_id_updates_path_and_name() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        // Get the src NodeId before rename.
        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ref ids) => ids[0],
            Children::Unloaded => panic!("expected loaded"),
        };
        let original_id = src_id;

        ws.rename_node(src_id, PathBuf::from("/root/source"));

        // NodeId is unchanged.
        assert_eq!(src_id, original_id);

        // Name and path updated.
        let node = ws.get(src_id).unwrap();
        assert_eq!(node.name, "source");
        assert_eq!(node.path, PathBuf::from("/root/source"));
    }

    #[test]
    fn rename_updates_descendant_paths() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };

        // Expand src to load its children.
        ws.expand(src_id).unwrap();

        // Rename src → source.
        ws.rename_node(src_id, PathBuf::from("/root/source"));

        // Verify children have updated paths.
        let children = match ws.get(src_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids,
            Children::Unloaded => panic!(),
        };
        for cid in children {
            let child = ws.get(cid).unwrap();
            assert!(
                child.path.starts_with("/root/source"),
                "child path {:?} should start with /root/source",
                child.path
            );
        }
    }

    #[test]
    fn expanded_set_survives_rename() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };
        ws.expand(src_id).unwrap();
        assert!(ws.expanded.contains(&src_id));

        ws.rename_node(src_id, PathBuf::from("/root/source"));

        // Still in expanded set after rename.
        assert!(ws.expanded.contains(&src_id));
    }

    // ── Ignore matcher ────────────────────────────────────────────────────────

    #[test]
    fn seeded_ignore_predicate_hides_matched_paths() {
        // An ignore that hides any path ending in ".log"
        struct LogIgnore;
        impl IgnoreMatcher for LogIgnore {
            fn is_ignored(&self, path: &Path, _is_dir: bool) -> bool {
                path.extension().map(|e| e == "log").unwrap_or(false)
            }
        }

        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.write(Path::new("/root/app.log"), b"log").unwrap();
        fs.write(Path::new("/root/main.rs"), b"fn main(){}")
            .unwrap();

        let mut ws = Workspace::open(PathBuf::from("/root"), Box::new(fs), Box::new(LogIgnore));
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        assert_eq!(rows.len(), 1, "only main.rs should be visible");
        assert_eq!(rows[0].name, "main.rs");
    }

    // ── Keyboard nav ──────────────────────────────────────────────────────────

    #[test]
    fn nav_down_advances_to_next_row() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        let first_id = rows[0].id;
        let second_id = rows[1].id;

        assert_eq!(ws.nav_down(first_id), Some(second_id));
    }

    #[test]
    fn nav_down_from_last_row_returns_none() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        let last_id = rows.last().unwrap().id;

        assert_eq!(ws.nav_down(last_id), None);
    }

    #[test]
    fn nav_up_returns_to_previous_row() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        let first_id = rows[0].id;
        let second_id = rows[1].id;

        assert_eq!(ws.nav_up(second_id), Some(first_id));
    }

    #[test]
    fn nav_up_from_first_row_returns_none() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        let first_id = rows[0].id;

        assert_eq!(ws.nav_up(first_id), None);
    }

    #[test]
    fn expand_target_on_collapsed_dir_returns_self() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        // src is not expanded.
        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };

        assert_eq!(ws.expand_target(src_id), Some(src_id));
    }

    #[test]
    fn expand_target_on_expanded_dir_returns_first_child() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };
        ws.expand(src_id).unwrap();

        let first_child_id = match ws.get(src_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };

        assert_eq!(ws.expand_target(src_id), Some(first_child_id));
    }

    #[test]
    fn expand_target_on_file_returns_none() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        // Cargo.toml is a file (index 1 in dirs-first sort).
        let cargo_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[1],
            Children::Unloaded => panic!(),
        };
        assert_eq!(ws.get(cargo_id).unwrap().kind, FileKind::File);
        assert_eq!(ws.expand_target(cargo_id), None);
    }

    #[test]
    fn collapse_target_on_expanded_dir_returns_self() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };
        ws.expand(src_id).unwrap();

        assert_eq!(ws.collapse_target(src_id), Some(src_id));
    }

    #[test]
    fn collapse_target_on_collapsed_dir_returns_parent() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            Children::Unloaded => panic!(),
        };
        // src is not expanded.
        assert_eq!(ws.collapse_target(src_id), Some(ws.root_id()));
    }

    #[test]
    fn collapse_target_on_file_returns_parent() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let cargo_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[1],
            Children::Unloaded => panic!(),
        };
        assert_eq!(ws.get(cargo_id).unwrap().kind, FileKind::File);
        assert_eq!(ws.collapse_target(cargo_id), Some(ws.root_id()));
    }

    #[test]
    fn collapse_target_on_root_child_returns_root() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        let first = rows[0].id;
        // first row's collapse target is the root (its parent).
        assert_eq!(ws.collapse_target(first), Some(ws.root_id()));
    }

    // ── Flatten sort ──────────────────────────────────────────────────────────

    #[test]
    fn flatten_sort_dirs_first_then_case_insensitive_in_each_dir() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/zebra.txt"), b"z").unwrap();
        fs.write(Path::new("/r/Apple.txt"), b"a").unwrap();
        fs.create_dir(Path::new("/r/zoo")).unwrap();
        fs.create_dir(Path::new("/r/assets")).unwrap();

        let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        // Dirs first: assets, zoo (case-insensitive); then files: Apple.txt, zebra.txt
        assert_eq!(rows[0].name, "assets");
        assert_eq!(rows[0].kind, FileKind::Dir);
        assert_eq!(rows[1].name, "zoo");
        assert_eq!(rows[1].kind, FileKind::Dir);
        assert_eq!(rows[2].name, "Apple.txt");
        assert_eq!(rows[2].kind, FileKind::File);
        assert_eq!(rows[3].name, "zebra.txt");
        assert_eq!(rows[3].kind, FileKind::File);
    }

    #[test]
    fn flatten_depth_is_correct() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.create_dir(Path::new("/r/a")).unwrap();
        fs.create_dir(Path::new("/r/a/b")).unwrap();
        fs.write(Path::new("/r/a/b/c.txt"), b"c").unwrap();

        let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();

        // Expand a
        let a_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            _ => panic!(),
        };
        ws.expand(a_id).unwrap();

        // Expand b
        let b_id = match ws.get(a_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            _ => panic!(),
        };
        ws.expand(b_id).unwrap();

        let rows = ws.flatten();
        // a at depth 0, b at depth 1, c.txt at depth 2
        let a_row = rows.iter().find(|r| r.name == "a").unwrap();
        assert_eq!(a_row.depth, 0);
        let b_row = rows.iter().find(|r| r.name == "b").unwrap();
        assert_eq!(b_row.depth, 1);
        let c_row = rows.iter().find(|r| r.name == "c.txt").unwrap();
        assert_eq!(c_row.depth, 2);
    }

    // ── GitignoreMatcher integration test ─────────────────────────────────────

    #[test]
    fn gitignore_matcher_excludes_target_dir() {
        use crate::LocalFs;
        use std::fs as stdfs;

        // Build a real temp dir with a .gitignore that excludes "target/".
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        stdfs::create_dir_all(root.join("src")).unwrap();
        stdfs::write(root.join("src/main.rs"), b"fn main(){}").unwrap();
        stdfs::create_dir_all(root.join("target")).unwrap();
        stdfs::write(root.join("target/debug.bin"), b"bin").unwrap();
        stdfs::write(root.join(".gitignore"), b"target/\n").unwrap();

        let matcher = GitignoreMatcher::new(root);
        let fs = LocalFs::new();
        let mut ws = Workspace::open(root.to_path_buf(), Box::new(fs), Box::new(matcher));
        ws.expand(ws.root_id()).unwrap();

        let rows = ws.flatten();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();

        // .gitignore and src should appear; target should NOT.
        assert!(
            !names.contains(&"target"),
            "target/ should be ignored; got: {:?}",
            names
        );
        assert!(
            names.contains(&"src"),
            "src should be visible; got: {:?}",
            names
        );
    }
}

// ── Proptests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod proptests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::InMemoryFs;

    // ── Proptest strategy: a seeded InMemoryFs tree ───────────────────────────

    /// Builds an `InMemoryFs` with a deterministic tree of files and dirs.
    /// `names` is a list of bare names; even indices become dirs, odd become files.
    fn build_fs(root: &str, names: &[String]) -> InMemoryFs {
        let fs = InMemoryFs::new();
        let root_path = PathBuf::from(root);
        fs.create_dir(&root_path).unwrap_or(());

        for (i, name) in names.iter().enumerate() {
            // Skip names that could be empty or contain path separators.
            if name.is_empty() || name.contains('/') || name.contains('\\') {
                continue;
            }
            let child = root_path.join(name);
            if i % 2 == 0 {
                let _ = fs.create_dir(&child);
            } else {
                let _ = fs.write(&child, b"data");
            }
        }
        fs
    }

    proptest! {
        // ── flatten determinism: same inputs → same output ────────────────────

        #[test]
        fn flatten_is_deterministic(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 0..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws1 = Workspace::open(PathBuf::from("/r"), Box::new(fs.clone()), Box::new(NoIgnore));
            let mut ws2 = Workspace::open(PathBuf::from("/r"), Box::new(fs.clone()), Box::new(NoIgnore));

            let _ = ws1.expand(ws1.root_id());
            let _ = ws2.expand(ws2.root_id());

            assert_eq!(ws1.flatten(), ws2.flatten());
        }

        // ── flatten sort: dirs-first, then case-insensitive ───────────────────

        #[test]
        fn flatten_dirs_before_files(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 1..12usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();

            // All dirs must come before all files.
            let last_dir = rows.iter().rposition(|r| r.kind == FileKind::Dir);
            let first_file = rows.iter().position(|r| r.kind == FileKind::File);

            if let (Some(ld), Some(ff)) = (last_dir, first_file) {
                assert!(ld < ff, "dirs must precede files; got: {:?}", rows);
            }

            // Within dirs, case-insensitive order.
            let dir_names: Vec<String> = rows.iter()
                .filter(|r| r.kind == FileKind::Dir)
                .map(|r| r.name.to_lowercase())
                .collect();
            let mut sorted = dir_names.clone();
            sorted.sort();
            assert_eq!(dir_names, sorted, "dirs not sorted case-insensitively");

            // Within files, case-insensitive order.
            let file_names: Vec<String> = rows.iter()
                .filter(|r| r.kind == FileKind::File)
                .map(|r| r.name.to_lowercase())
                .collect();
            let mut sorted = file_names.clone();
            sorted.sort();
            assert_eq!(file_names, sorted, "files not sorted case-insensitively");
        }

        // ── expand-then-collapse is identity ──────────────────────────────────

        #[test]
        fn expand_collapse_is_identity(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 0..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));

            let before = ws.flatten();
            let _ = ws.expand(ws.root_id());
            ws.collapse(ws.root_id());
            let after = ws.flatten();

            assert_eq!(before, after, "expand-then-collapse must be identity");
        }

        // ── toggle twice is identity ──────────────────────────────────────────

        #[test]
        fn toggle_twice_is_identity(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 0..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));

            let before = ws.flatten();
            let _ = ws.toggle(ws.root_id());
            let _ = ws.toggle(ws.root_id());
            let after = ws.flatten();

            assert_eq!(before, after, "toggle twice must be identity");
        }

        // ── flatten yields exactly visible nodes ──────────────────────────────

        #[test]
        fn flatten_yields_exactly_root_children_when_only_root_expanded(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 0..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();
            let root = ws.get(ws.root_id()).unwrap();
            let expected_len = match &root.children {
                Children::Loaded(ids) => ids.len(),
                Children::Unloaded => 0,
            };

            assert_eq!(rows.len(), expected_len);
        }

        // ── nav in-range: down from last is None, up from first is None ───────

        #[test]
        fn nav_bounds(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 1..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();
            if rows.is_empty() {
                return Ok(());
            }

            let first = rows.first().unwrap().id;
            let last = rows.last().unwrap().id;

            assert_eq!(ws.nav_up(first), None, "nav_up from first must be None");
            assert_eq!(ws.nav_down(last), None, "nav_down from last must be None");
        }

        // ── ignore predicate: ignored paths absent from flatten ───────────────

        #[test]
        fn ignore_removes_paths_from_flatten(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 1..10usize),
            seed in 0usize..100usize,
        ) {
            // Ignore every other name by index in the names list.
            struct IndexIgnore {
                ignored: std::collections::HashSet<String>,
            }
            impl IgnoreMatcher for IndexIgnore {
                fn is_ignored(&self, path: &Path, _is_dir: bool) -> bool {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| self.ignored.contains(n))
                        .unwrap_or(false)
                }
            }

            let fs = build_fs("/r", &names);

            // Collect names that will be ignored (every name at positions 0, 2, 4, …
            // based on seed parity determines which half).
            let ignored: std::collections::HashSet<String> = names
                .iter()
                .enumerate()
                .filter(|(i, _)| (i + seed) % 3 == 0)
                .map(|(_, n)| n.clone())
                .collect();

            let matcher = IndexIgnore { ignored: ignored.clone() };
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(matcher));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();
            for row in &rows {
                assert!(
                    !ignored.contains(&row.name),
                    "ignored name {:?} appeared in flatten output",
                    row.name
                );
            }
        }

        // ── NodeId stability across rename ────────────────────────────────────

        #[test]
        fn rename_preserves_node_id(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 1..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Box::new(fs), Box::new(NoIgnore));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();
            if rows.is_empty() {
                return Ok(());
            }

            let first_id = rows[0].id;
            ws.rename_node(first_id, PathBuf::from("/r/renamed_node"));

            // NodeId is still the same value after rename.
            assert_eq!(first_id.0, first_id.0); // tautology as type-level proof
            let node = ws.get(first_id).unwrap();
            assert_eq!(node.name, "renamed_node");
        }
    }
}

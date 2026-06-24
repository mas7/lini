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
//! - [`Workspace`] — holds the arena, a provider, the expanded set, an ignore matcher,
//!   and a path→[`NodeId`] index for O(1) lookup by path.
//! - [`IgnoreMatcher`] — a pluggable `Send + Sync` trait. [`NoIgnore`] allows everything;
//!   [`GitignoreMatcher`] wraps the `ignore` crate for real-path gitignore (used with [`LocalFs`]).
//! - [`VisibleRow`] — one row emitted by `flatten`.
//! - [`RowDelta`] — coarse changed/unchanged signal returned by [`Workspace::apply_events`].
//! - [`Workspace::flatten`] — O(visible) walk: root children → each expanded dir children.
//! - Keyboard-nav helpers: [`Workspace::nav_down`], [`Workspace::nav_up`],
//!   [`Workspace::expand_target`], [`Workspace::collapse_target`].
//!
//! [`LocalFs`]: crate::LocalFs

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{FileKind, FileSystemProvider, FsError, WatchEvent, WatchKind};

// ── NodeId ────────────────────────────────────────────────────────────────────

/// A stable, interned identifier for a node in the file tree (spec D8).
///
/// `NodeId` is a newtype over a `u32` arena index. It is allocated once and
/// NEVER changes, even if the node is renamed or moved. Explorer state (expanded
/// dirs, selected nodes) is keyed by `NodeId` so a rename does not lose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub(crate) u32);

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
    /// Lazy-loaded children for directory nodes (`Loaded`/`Unloaded`).
    ///
    /// **Private on purpose:** the loaded/unloaded mechanism is an internal invariant maintained by
    /// `load_children`/`expand`/`apply_events` alongside `path_index`. External mutation could
    /// desync them, so callers read structure through [`Workspace`] methods, not this field. For
    /// file nodes this is always [`Children::Loaded`] with an empty vec.
    children: Children,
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
    ///
    /// A missing `.gitignore` is **not** an error: the matcher is simply empty.
    /// A present-but-malformed `.gitignore` is silently degraded by the `ignore`
    /// crate; any parse diagnostic is logged to stderr with the `[lini-fs]` prefix
    /// (mirroring `read_dir`'s skipped-entry convention) rather than silently
    /// discarded.
    pub fn new(root: &Path) -> Self {
        let (matcher, gitignore_err) = Self::new_with_error(root);
        if let Some(e) = gitignore_err {
            eprintln!("[lini-fs] GitignoreMatcher: .gitignore parse error in {root:?}: {e}");
        }
        matcher
    }

    /// Build a matcher from the `.gitignore` in `root`, returning any parse
    /// error to the caller.
    ///
    /// The `ignore` crate degrades gracefully on a malformed `.gitignore` —
    /// the returned matcher still works for the rules it could parse.  The
    /// `Option<ignore::Error>` is `None` when the file is absent or valid.
    pub fn new_with_error(root: &Path) -> (Self, Option<ignore::Error>) {
        let gitignore_path = root.join(".gitignore");
        let (gitignore, err) = ignore::gitignore::Gitignore::new(&gitignore_path);
        (Self { gitignore }, err)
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

// ── RowDelta ──────────────────────────────────────────────────────────────────

/// A coarse delta returned by [`Workspace::apply_events`].
///
/// When `changed` is `true`, callers should re-invoke [`Workspace::flatten`]
/// to rebuild their display list. A coarse signal is sufficient for v1; a
/// precise per-row delta can be derived from before/after `flatten` by the
/// explorer if needed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RowDelta {
    /// `true` when the tree changed structurally (nodes added or removed).
    pub changed: bool,
}

// ── Workspace ─────────────────────────────────────────────────────────────────

/// A single-root, lazy file tree over a [`FileSystemProvider`] (spec D9).
///
/// `Workspace` owns:
/// - an arena (`Vec<Option<Node>>`) mapping [`NodeId`] → `Node` (tombstone slots are `None`);
/// - the [`FileSystemProvider`] (the only disk seam);
/// - the set of currently expanded directories;
/// - an [`IgnoreMatcher`] consulted when loading children;
/// - a path→[`NodeId`] index for O(1) lookup by absolute path.
///
/// All public methods are synchronous. Off-thread-ness is the workbench's
/// responsibility (spec D6).
pub struct Workspace {
    /// Arena of nodes. Slots can be `None` (tombstoned by `remove_subtree`).
    /// The `NodeId(i).0` maps directly to `arena[i]`. Indices are NEVER reused.
    arena: Vec<Option<Node>>,
    /// The set of expanded directory [`NodeId`]s.
    ///
    /// **Private on purpose:** `expand` maintains the load-bearing invariant *expanded ⇒ children
    /// `Loaded`* that `flatten` relies on. A public field would let a caller insert an unloaded
    /// dir's id and render it open with no children. Mutate via [`expand`]/[`collapse`]/[`toggle`];
    /// read via [`is_expanded`].
    ///
    /// [`expand`]: Workspace::expand
    /// [`collapse`]: Workspace::collapse
    /// [`toggle`]: Workspace::toggle
    /// [`is_expanded`]: Workspace::is_expanded
    expanded: HashSet<NodeId>,
    provider: Arc<dyn FileSystemProvider>,
    ignore: Box<dyn IgnoreMatcher>,
    root: NodeId,
    /// Reverse map: absolute path → [`NodeId`].
    path_index: HashMap<PathBuf, NodeId>,
}

impl Workspace {
    /// Open a new `Workspace` rooted at `root_path`.
    ///
    /// Seeds the root node with `children: Unloaded`. No directory read occurs
    /// until the first [`Workspace::expand`].
    pub fn open(
        root_path: PathBuf,
        provider: Arc<dyn FileSystemProvider>,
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
            path: root_path.clone(),
            children: Children::Unloaded,
        };

        let mut path_index = HashMap::new();
        path_index.insert(root_path, NodeId(0));

        Workspace {
            arena: vec![Some(root)],
            expanded: HashSet::new(),
            provider,
            ignore,
            root: NodeId(0),
            path_index,
        }
    }

    /// A cheap clone of the underlying [`FileSystemProvider`] handle.
    ///
    /// The provider is `Send + Sync`, so the returned `Arc` can be moved into a
    /// background task to perform a blocking `read_dir` off the UI thread (B5). The
    /// caller then installs the pre-read entries on the UI thread via
    /// [`expand_with_entries`](Self::expand_with_entries) — so NO `read_dir` runs on
    /// the UI thread, only the cheap, in-memory tree mutation.
    pub fn provider(&self) -> Arc<dyn FileSystemProvider> {
        Arc::clone(&self.provider)
    }

    /// The [`NodeId`] of the root directory.
    pub fn root_id(&self) -> NodeId {
        self.root
    }

    /// Whether the directory `id` is currently expanded (read-only view of the expanded set).
    ///
    /// Mutating the expanded set is only possible through [`expand`](Self::expand) /
    /// [`collapse`](Self::collapse) / [`toggle`](Self::toggle), which preserve the
    /// *expanded ⇒ children loaded* invariant.
    pub fn is_expanded(&self, id: NodeId) -> bool {
        self.expanded.contains(&id)
    }

    /// Retrieve a node by [`NodeId`].
    ///
    /// Returns `None` if the id is out of range or the slot is tombstoned.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.arena.get(id.0 as usize).and_then(|slot| slot.as_ref())
    }

    /// Retrieve a mutable reference to a node by [`NodeId`].
    fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.arena
            .get_mut(id.0 as usize)
            .and_then(|slot| slot.as_mut())
    }

    /// Allocate a new node in the arena and return its [`NodeId`].
    ///
    /// # Arena growth bound
    ///
    /// [`NodeId`] is a `u32` index into the append-only `arena` (tombstoned slots
    /// are never reclaimed, so the arena only grows). The cast below is guarded:
    /// allocating a `u32::MAX`-th node panics rather than silently wrapping a
    /// `NodeId` back to an in-use slot. That bound (4.29 billion nodes) is far
    /// beyond any real project, so the panic is a documented unreachable invariant,
    /// not a user-input path.
    fn alloc(&mut self, node: Node) -> NodeId {
        // INVARIANT: arena length never reaches u32::MAX (4.29B nodes) — see doc above.
        // The `expect` is a documented unreachable invariant, not a user-input path.
        #[allow(clippy::expect_used)]
        let raw = u32::try_from(self.arena.len())
            .expect("fs arena exceeded u32::MAX nodes — workspace far beyond any real project");
        let id = NodeId(raw);
        self.arena.push(Some(node));
        id
    }

    // ── path_index ────────────────────────────────────────────────────────────

    /// Look up a [`NodeId`] by its absolute path.
    ///
    /// Returns `None` if the path is not in the tree (never loaded, removed, or
    /// not yet seen).
    pub fn node_at_path(&self, path: &Path) -> Option<NodeId> {
        self.path_index.get(path).copied()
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
    ///
    /// # Off-thread expand
    ///
    /// This is the **synchronous** path: the `read_dir` runs inline. A caller that
    /// must keep the disk read off a UI thread reads the directory itself (off-thread)
    /// and installs the children via [`expand_with_entries`](Self::expand_with_entries),
    /// which is exactly `expand`'s tree-mutation half with the read already done.
    pub fn expand(&mut self, id: NodeId) -> Result<(), FsError> {
        // Guard: files can't be expanded.
        let is_file = self
            .get(id)
            .map(|n| n.kind == FileKind::File)
            .unwrap_or(false);
        if is_file {
            return Ok(());
        }

        // Load children if not already cached (the read happens here, inline).
        if !self
            .get(id)
            .map(|n| n.children.is_loaded())
            .unwrap_or(false)
        {
            let path = self
                .get(id)
                .map(|n| n.path.clone())
                .ok_or_else(|| FsError::NotFound(PathBuf::new()))?;
            let entries = self.provider.read_dir(&path)?;
            self.install_children(id, path, entries);
        }

        self.expanded.insert(id);
        Ok(())
    }

    /// Expand directory `id` from **pre-read** entries (off-thread-read variant of [`expand`]).
    ///
    /// This is the tree-mutation half of [`expand`](Self::expand) with the `read_dir`
    /// already performed by the caller (so a slow/networked directory read can run on a
    /// background executor, never on the UI thread — spec D6). It filters `entries` via the
    /// ignore matcher, sorts dirs-first case-insensitively, allocates child nodes, marks the
    /// directory `Loaded`, and adds `id` to `expanded`. On a node whose children are *already*
    /// loaded it does NOT re-install (matching `expand`'s lazy-load short-circuit), so a
    /// duplicate install is a no-op. A file node is silently ignored (files are not expanded).
    ///
    /// # Equivalence
    ///
    /// `expand_with_entries(id, provider.read_dir(path)?)` produces exactly the same tree,
    /// `flatten`, and `expanded` state as `expand(id)` — the only difference is *where* the
    /// read ran. There is ONE mutation path: both `expand` and `expand_with_entries` funnel
    /// through the private `install_children`.
    pub fn expand_with_entries(
        &mut self,
        id: NodeId,
        entries: Vec<crate::DirEntry>,
    ) -> Result<(), FsError> {
        // Guard: files can't be expanded.
        let is_file = self
            .get(id)
            .map(|n| n.kind == FileKind::File)
            .unwrap_or(false);
        if is_file {
            return Ok(());
        }

        // Install only if not already cached — mirrors `expand`'s lazy-load short-circuit so a
        // duplicate (e.g. superseded-then-retried) install never re-allocates child nodes.
        if !self
            .get(id)
            .map(|n| n.children.is_loaded())
            .unwrap_or(false)
        {
            let path = self
                .get(id)
                .map(|n| n.path.clone())
                .ok_or_else(|| FsError::NotFound(PathBuf::new()))?;
            self.install_children(id, path, entries);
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

    /// Install pre-read `entries` as the children of directory `id` (internal).
    ///
    /// This is the **single tree-mutation path** shared by both the synchronous
    /// [`expand`](Self::expand) (which reads inline) and the off-thread
    /// [`expand_with_entries`](Self::expand_with_entries) (which takes a read done on a
    /// background executor). It filters ignored entries, sorts dirs-first then
    /// case-insensitively, allocates child nodes (keeping `path_index` in sync), and marks
    /// the directory `Loaded`. `path` is `id`'s path, passed in to avoid re-borrowing.
    fn install_children(&mut self, id: NodeId, path: PathBuf, entries: Vec<crate::DirEntry>) {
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
                // INVARIANT: arena length never reaches u32::MAX — see `alloc`'s doc.
                // Predicts the id `alloc` will assign; both sites share the same guard.
                #[allow(clippy::expect_used)]
                let raw = u32::try_from(self.arena.len()).expect(
                    "fs arena exceeded u32::MAX nodes — workspace far beyond any real project",
                );
                let next_id = NodeId(raw);
                let child = Node {
                    id: next_id,
                    parent: Some(id),
                    name: e.name,
                    kind: e.kind,
                    path: child_path.clone(),
                    children: child_children,
                };
                let allocated_id = self.alloc(child);
                self.path_index.insert(child_path, allocated_id);
                allocated_id
            })
            .collect();

        // Update the parent node's children.
        if let Some(node) = self.get_mut(id) {
            node.children = Children::Loaded(child_ids);
        }
    }

    // ── Rename ────────────────────────────────────────────────────────────────

    /// Update a node's path and name in the arena, preserving its [`NodeId`] (spec D8).
    ///
    /// Also re-keys all descendant paths and the path index so the subtree stays
    /// consistent. The expanded set and any external selection are unaffected
    /// (they key by `NodeId`).
    ///
    /// # Rename-onto-existing (collision semantics)
    ///
    /// If `new_path` is already occupied by a live node (a victim), that victim's
    /// subtree is removed first — consistent with POSIX rename(2), which atomically
    /// replaces the destination.  After this call the victim's [`NodeId`] is gone
    /// from the arena/index; the renamed node takes the path.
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

        // Collision guard: if new_path already names a LIVE node (other than
        // `id` itself), remove that victim's subtree first so the path_index
        // and arena stay consistent (overwrite semantics, matching the fs).
        if let Some(victim_id) = self.path_index.get(&new_path).copied() {
            if victim_id != id {
                self.remove_subtree(victim_id);
            }
        }

        // Update path_index: remove old, insert new for renamed node.
        self.path_index.remove(&old_path);
        self.path_index.insert(new_path.clone(), id);

        // Update this node.
        if let Some(node) = self.get_mut(id) {
            node.path = new_path.clone();
            node.name = new_name;
        }

        // Re-key all descendant paths.
        let n = self.arena.len();
        for i in 0..n {
            if let Some(ref mut node) = self.arena[i] {
                if node.id != id {
                    if let Ok(suffix) = node.path.strip_prefix(&old_path).map(|s| s.to_path_buf()) {
                        let new_descendant_path = new_path.join(&suffix);
                        self.path_index.remove(&node.path);
                        self.path_index.insert(new_descendant_path.clone(), node.id);
                        node.path = new_descendant_path;
                    }
                }
            }
        }

        // Re-parent on a CROSS-DIRECTORY move (M1): a same-dir rename keeps the parent, but a move
        // to another directory must detach `id` from its old parent and attach it to the new one —
        // otherwise it renders nested under the old directory at the wrong depth while `node_at_path`
        // resolves it at the new path (incremental apply != fresh rebuild). Same-dir renames (the
        // common case, and the only in-app one) skip this block entirely.
        if old_path.parent() != new_path.parent() {
            // Detach from the old parent's children.
            if let Some(old_parent_id) = self.get(id).and_then(|node| node.parent) {
                if let Some(parent) = self.get_mut(old_parent_id) {
                    if let Children::Loaded(ref mut ch) = parent.children {
                        ch.retain(|&c| c != id);
                    }
                }
            }
            // Attach to the new parent when it is a known, loaded directory; otherwise the node has
            // moved out of the visible tree — tombstone it (it reappears when that dir is expanded).
            let new_parent = new_path
                .parent()
                .and_then(|p| self.node_at_path(p))
                .filter(|np| self.get(*np).is_some_and(|n| n.children.is_loaded()));
            match new_parent {
                Some(np) => {
                    if let Some(node) = self.get_mut(id) {
                        node.parent = Some(np);
                    }
                    if let Some(parent) = self.get_mut(np) {
                        if let Children::Loaded(ref mut ch) = parent.children {
                            ch.push(id);
                        }
                    }
                    self.sort_children(np);
                }
                None => self.remove_subtree(id),
            }
        }
    }

    // ── Remove subtree ────────────────────────────────────────────────────────

    /// Remove the node at `id` and its entire subtree using tombstones.
    ///
    /// - Tombstones the arena slots (sets `None`)
    /// - Removes ids from parent's `children` vec
    /// - Removes all affected ids from `expanded`
    /// - Removes all affected paths from `path_index`
    ///
    /// Other `NodeId`s are NOT affected (no index shifting).
    pub fn remove_subtree(&mut self, id: NodeId) {
        // Collect all nodes in the subtree via DFS.
        let mut stack = vec![id];
        let mut to_remove = vec![];
        while let Some(cur) = stack.pop() {
            to_remove.push(cur);
            if let Some(node) = self.get(cur) {
                if let Children::Loaded(ref children) = node.children {
                    stack.extend_from_slice(children);
                }
            }
        }

        // Find parent before tombstoning.
        let parent_id = self.get(id).and_then(|n| n.parent);

        // Tombstone each node: remove from path_index, expanded, and arena slot.
        for cur in &to_remove {
            if let Some(node) = self.get(*cur) {
                self.path_index.remove(&node.path.clone());
            }
            self.expanded.remove(cur);
            if let Some(slot) = self.arena.get_mut(cur.0 as usize) {
                *slot = None;
            }
        }

        // Remove from parent's children vec.
        if let Some(pid) = parent_id {
            if let Some(parent) = self.get_mut(pid) {
                if let Children::Loaded(ref mut ch) = parent.children {
                    ch.retain(|&c| c != id);
                }
            }
        }
    }

    // ── apply_events ─────────────────────────────────────────────────────────

    /// Apply a batch of filesystem watch events to the tree, returning a [`RowDelta`].
    ///
    /// This is the **pure diff** (spec D6/D8): it is deterministic given the tree
    /// state and the event list. It does NOT call the provider — it only mutates
    /// the arena based on what the events report.
    ///
    /// Per-event behavior:
    /// - `Created { path }`: if the parent is a known, loaded *directory* and the
    ///   path can be `stat`ed, insert a new child at the sorted position (respecting
    ///   the ignore matcher). If the parent is unknown/unloaded/not a directory, or
    ///   the path cannot be `stat`ed (a stale/racing event), ignore.
    /// - `Removed { path }`: `node_at_path(path)` → `remove_subtree`.
    /// - `Renamed { from, to }`: `node_at_path(from)` → `rename_node(to)` + re-sort
    ///   parent's children. If `from` is unknown but `to`'s parent is loaded, treat
    ///   as `Created { path: to }`.
    /// - `Modified { path }`: no-op for the tree.
    pub fn apply_events(&mut self, events: &[WatchEvent]) -> RowDelta {
        let mut delta = RowDelta { changed: false };

        for event in events {
            match &event.kind {
                WatchKind::Created => {
                    if self.apply_create(&event.path) {
                        delta.changed = true;
                    }
                }
                WatchKind::Removed => {
                    // M2: a delayed/duplicate `Removed` echo for a path that was removed-then-
                    // recreated would otherwise tombstone the NEW node (unlike `Created`/`Renamed`,
                    // a path-only `Removed` is not self-idempotent). Validate against disk truth:
                    // only remove when the path is genuinely gone (a recreated file still `stat`s OK,
                    // so the stale echo is a no-op and the new node survives).
                    if self.provider.metadata(&event.path).is_err() {
                        if let Some(node_id) = self.node_at_path(&event.path) {
                            self.remove_subtree(node_id);
                            delta.changed = true;
                        }
                    }
                }
                WatchKind::Renamed { from, to } => {
                    if let Some(node_id) = self.node_at_path(from) {
                        self.rename_node(node_id, to.clone());
                        // Re-sort parent's children after rename.
                        let parent_id = self.get(node_id).and_then(|n| n.parent);
                        if let Some(pid) = parent_id {
                            self.sort_children(pid);
                        }
                        delta.changed = true;
                    } else {
                        // from is unknown — treat as Created{to} if parent is loaded.
                        if self.apply_create(to) {
                            delta.changed = true;
                        }
                    }
                }
                WatchKind::Modified => {
                    // No-op: content changes don't affect tree structure.
                }
            }
        }

        delta
    }

    /// Internal helper: insert a newly created path into the tree.
    ///
    /// Returns `true` if the tree changed.
    fn apply_create(&mut self, path: &Path) -> bool {
        let parent_path = match path.parent() {
            Some(p) => p.to_path_buf(),
            None => return false,
        };

        // Parent must be known and loaded.
        let parent_id = match self.node_at_path(&parent_path) {
            Some(id) => id,
            None => return false,
        };

        // Parent must be a *directory* whose children are loaded. A file node is stored as
        // `Children::Loaded(empty)`, so the loaded-check alone would let a malformed
        // `Created{/file/child}` event push a child into a file; the `Dir` guard rejects it.
        let parent_ready = match self.get(parent_id) {
            Some(n) => n.kind == FileKind::Dir && n.children.is_loaded(),
            None => false,
        };
        if !parent_ready {
            return false;
        }

        // Probe the kind via metadata. A `Created` event whose path we cannot stat is a stale
        // or racing event (e.g. the entry already vanished); do NOT guess a kind and insert a
        // phantom node that doesn't exist on disk — skip and let a later event reconcile.
        let kind = match self.provider.metadata(path) {
            Ok(m) => m.kind,
            Err(_) => return false,
        };
        let is_dir = kind == FileKind::Dir;

        if self.ignore.is_ignored(path, is_dir) {
            return false;
        }

        // If the path is already in the tree, skip.
        if self.node_at_path(path).is_some() {
            return false;
        }

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());

        let child_children = match kind {
            FileKind::Dir => Children::Unloaded,
            FileKind::File => Children::Loaded(Vec::new()),
        };

        // INVARIANT: arena length never reaches u32::MAX — see `alloc`'s doc.
        // Predicts the id `alloc` will assign; both sites share the same guard.
        #[allow(clippy::expect_used)]
        let raw = u32::try_from(self.arena.len())
            .expect("fs arena exceeded u32::MAX nodes — workspace far beyond any real project");
        let next_id = NodeId(raw);
        let child = Node {
            id: next_id,
            parent: Some(parent_id),
            name,
            kind,
            path: path.to_path_buf(),
            children: child_children,
        };
        let new_id = self.alloc(child);
        self.path_index.insert(path.to_path_buf(), new_id);

        // Insert into parent's children vec.
        if let Some(parent_node) = self.get_mut(parent_id) {
            if let Children::Loaded(ref mut ch) = parent_node.children {
                ch.push(new_id);
            }
        }

        // Sort parent's children.
        self.sort_children(parent_id);
        true
    }

    /// Sort a parent node's children vec (dirs-first, case-insensitive name).
    fn sort_children(&mut self, parent_id: NodeId) {
        // Extract children ids.
        let children = match self.get(parent_id) {
            Some(n) => match &n.children {
                Children::Loaded(ids) => ids.clone(),
                Children::Unloaded => return,
            },
            None => return,
        };

        let mut sorted = children;
        sorted.sort_by(|&a, &b| {
            let a_entry = self.arena.get(a.0 as usize).and_then(|s| s.as_ref());
            let b_entry = self.arena.get(b.0 as usize).and_then(|s| s.as_ref());
            match (a_entry, b_entry) {
                (Some(an), Some(bn)) => match (an.kind, bn.kind) {
                    (FileKind::Dir, FileKind::File) => std::cmp::Ordering::Less,
                    (FileKind::File, FileKind::Dir) => std::cmp::Ordering::Greater,
                    _ => an.name.to_lowercase().cmp(&bn.name.to_lowercase()),
                },
                _ => std::cmp::Ordering::Equal,
            }
        });

        if let Some(parent) = self.get_mut(parent_id) {
            if let Children::Loaded(ref mut ch) = parent.children {
                *ch = sorted;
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

    /// Iterative helper for `flatten`: walks the subtree rooted at `id` with an
    /// explicit worklist (pre-order) so a deeply nested tree cannot overflow the
    /// call stack. Mirrors the worklist pattern in [`Workspace::remove_subtree`].
    fn flatten_node(&self, id: NodeId, depth: u32, rows: &mut Vec<VisibleRow>) {
        let mut stack: Vec<(NodeId, u32)> = vec![(id, depth)];
        while let Some((cur, d)) = stack.pop() {
            let node = match self.get(cur) {
                Some(n) => n,
                None => continue,
            };

            let is_expanded = self.expanded.contains(&cur);

            rows.push(VisibleRow {
                id: cur,
                depth: d,
                name: node.name.clone(),
                kind: node.kind,
                expanded: is_expanded,
            });

            if is_expanded {
                if let Children::Loaded(ref child_ids) = node.children {
                    // Push children in reverse so they pop in declaration order
                    // (pre-order, matching the previous recursive output exactly).
                    for &cid in child_ids.iter().rev() {
                        stack.push((cid, d + 1));
                    }
                }
            }
        }
    }

    // ── Keyboard nav ──────────────────────────────────────────────────────────
    //
    // `nav_down`/`nav_up` are O(N): each rebuilds the full `flatten()` to find `current`. They are
    // convenience helpers for one-off navigation, NOT a per-keystroke path — the explorer view
    // navigates over its cached `Vec<VisibleRow>` by index (O(1)) and never calls these. Kept as a
    // small public Workspace API for callers that already hold a `NodeId` but not the flattened rows.

    /// Return the [`NodeId`] of the next visible row after `current`, or `None`
    /// if `current` is the last row. O(N) — see the note above; do not call per keystroke.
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

    // ── Provider-backed mutation methods ──────────────────────────────────────

    /// Reject a child `name` that could escape `parent` at the disk seam.
    ///
    /// This is the **authoritative, non-bypassable gate** for every disk
    /// mutation that joins a caller-supplied name onto a parent path
    /// ([`child_path`](Self::child_path) and [`rename`](Self::rename)). The L5
    /// `lini_workbench::explorer::mutations::validate_name` is a friendly UX
    /// pre-flight; this is the security backstop (defense-in-depth) — `fs` is the
    /// only disk seam, so validation must live here too.
    ///
    /// A valid child name must be a single, ordinary path component: not empty,
    /// not `.` or `..`, containing no path separator (`/` or `\`), no NUL byte,
    /// not absolute, and parsing to exactly one `Normal` component. Anything else
    /// returns [`FsError::InvalidPath`] carrying `parent.join(name)` for context.
    fn validate_child_name(parent: &Path, name: &str) -> Result<(), FsError> {
        let as_path = Path::new(name);
        let invalid = name.is_empty()
            || name == "."
            || name == ".."
            || name.contains('/')
            || name.contains('\\')
            || name.contains('\0')
            || as_path.is_absolute()
            || as_path.components().count() != 1
            || !matches!(
                as_path.components().next(),
                Some(std::path::Component::Normal(_))
            );
        if invalid {
            return Err(FsError::InvalidPath(parent.join(name)));
        }
        Ok(())
    }

    /// Resolve the absolute path for a child named `name` inside directory `parent`.
    ///
    /// Returns [`FsError::NotFound`] when `parent` is not in the arena,
    /// [`FsError::NotADirectory`] when `parent` is a file node, and
    /// [`FsError::InvalidPath`] when `name` is not a single, non-traversing path
    /// component (see [`validate_child_name`](Self::validate_child_name)). The
    /// returned path is therefore always a direct child of `parent`.
    fn child_path(&self, parent: NodeId, name: &str) -> Result<PathBuf, FsError> {
        let node = self
            .get(parent)
            .ok_or_else(|| FsError::NotFound(PathBuf::new()))?;
        if node.kind != FileKind::Dir {
            return Err(FsError::NotADirectory(node.path.clone()));
        }
        Self::validate_child_name(&node.path, name)?;
        Ok(node.path.join(name))
    }

    /// Create a file named `name` inside directory `parent` via the provider, then
    /// reflect the change into the tree via [`apply_events`].
    ///
    /// Returns the new node's [`NodeId`] when the parent's children are already
    /// loaded (i.e. the directory is expanded) so the row is immediately visible.
    /// Returns `None` when the parent has not yet been expanded — the file exists
    /// on disk and will appear once the user expands that directory.
    ///
    /// # Dedup
    ///
    /// The inevitable OS-watcher echo (`WatchKind::Created` for the same path) is
    /// deduped by `apply_events` idempotency: `apply_create` short-circuits on
    /// `node_at_path(path).is_some()`, so the echo is a structural no-op.
    ///
    /// [`apply_events`]: Workspace::apply_events
    pub fn create_file(&mut self, parent: NodeId, name: &str) -> Result<Option<NodeId>, FsError> {
        let path = self.child_path(parent, name)?;
        self.provider.create_file(&path)?;
        self.apply_events(&[WatchEvent {
            path: path.clone(),
            kind: WatchKind::Created,
        }]);
        Ok(self.node_at_path(&path))
    }

    /// Create a directory named `name` inside directory `parent` via the provider,
    /// then reflect the change into the tree via [`apply_events`].
    ///
    /// Returns the new node's [`NodeId`] when the parent's children are already
    /// loaded; `None` when the parent is not yet expanded.
    ///
    /// # Dedup
    ///
    /// The OS-watcher echo (`WatchKind::Created`) is deduped by `apply_events`
    /// idempotency — see [`create_file`](Workspace::create_file).
    pub fn create_dir(&mut self, parent: NodeId, name: &str) -> Result<Option<NodeId>, FsError> {
        let path = self.child_path(parent, name)?;
        self.provider.create_dir(&path)?;
        self.apply_events(&[WatchEvent {
            path: path.clone(),
            kind: WatchKind::Created,
        }]);
        Ok(self.node_at_path(&path))
    }

    /// Rename node `id` to `new_name` (same parent directory) via the provider,
    /// then reflect the change into the tree via [`apply_events`].
    ///
    /// # Dedup
    ///
    /// The OS-watcher echo (`WatchKind::Renamed { from, to }`) is deduped by
    /// `apply_events` idempotency: after `rename_node` the old path is absent from
    /// `path_index`, so the echo's `node_at_path(from)` returns `None` and falls
    /// through to the "unknown from" branch, which calls `apply_create(to)` — which
    /// in turn short-circuits because `node_at_path(to).is_some()`. Net: no-op.
    pub fn rename(&mut self, id: NodeId, new_name: &str) -> Result<(), FsError> {
        let from = self
            .get(id)
            .ok_or_else(|| FsError::NotFound(PathBuf::new()))?
            .path
            .clone();
        let parent = from
            .parent()
            .ok_or_else(|| FsError::InvalidPath(from.clone()))?;
        // Defense-in-depth: validate at the disk seam, not just the L5 caller.
        Self::validate_child_name(parent, new_name)?;
        let to = parent.join(new_name);
        self.provider.rename(&from, &to)?;
        self.apply_events(&[WatchEvent {
            path: from.clone(),
            kind: WatchKind::Renamed {
                from: from.clone(),
                to,
            },
        }]);
        Ok(())
    }

    /// Remove node `id` (file or entire subtree) via the provider — on
    /// [`LocalFs`] this moves the entry to the OS trash (recoverable) — then
    /// reflect the change via [`apply_events`].
    ///
    /// # Dedup
    ///
    /// The OS-watcher echo (`WatchKind::Removed`) is deduped by `apply_events`
    /// idempotency: `node_at_path(path)` returns `None` after `remove_subtree`
    /// has already tombstoned the node, so the echo is a structural no-op.
    ///
    /// [`LocalFs`]: crate::LocalFs
    pub fn remove(&mut self, id: NodeId) -> Result<(), FsError> {
        let path = self
            .get(id)
            .ok_or_else(|| FsError::NotFound(PathBuf::new()))?
            .path
            .clone();
        self.provider.remove(&path)?;
        self.apply_events(&[WatchEvent {
            path: path.clone(),
            kind: WatchKind::Removed,
        }]);
        Ok(())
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
    /// ```text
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
        Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore))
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
            fn canonicalize(&self, p: &Path) -> Result<PathBuf, FsError> {
                self.inner.canonicalize(p)
            }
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
        let mut ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));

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

    // ── expand_with_entries equivalence (B5: off-thread read install) ─────────

    /// `expand_with_entries(id, read_dir(path))` must produce the SAME tree, `flatten`,
    /// and `expanded` state as the synchronous `expand(id)` — only *where* the read ran
    /// differs. This is the load-bearing equivalence the off-thread explorer install relies on.
    #[test]
    fn expand_with_entries_equals_sync_expand() {
        // Two independent workspaces over the same fixture.
        let mut sync_ws = simple_workspace();
        let mut split_ws = simple_workspace();

        // Reference: the synchronous expand reads inline.
        sync_ws.expand(sync_ws.root_id()).unwrap();

        // Under test: read the directory ourselves (this is the off-thread read in production),
        // then install the children via expand_with_entries.
        let root_path = split_ws.get(split_ws.root_id()).unwrap().path.clone();
        let entries = split_ws.provider().read_dir(&root_path).unwrap();
        split_ws
            .expand_with_entries(split_ws.root_id(), entries)
            .unwrap();

        // flatten output is identical.
        assert_eq!(
            sync_ws.flatten(),
            split_ws.flatten(),
            "expand_with_entries must yield the same flatten as sync expand"
        );
        // The directory is marked expanded in both.
        assert!(split_ws.is_expanded(split_ws.root_id()));
        // The same child names, in the same dirs-first / case-insensitive order.
        let sync_names: Vec<_> = sync_ws.flatten().into_iter().map(|r| r.name).collect();
        let split_names: Vec<_> = split_ws.flatten().into_iter().map(|r| r.name).collect();
        assert_eq!(sync_names, split_names);

        // Equivalence holds recursively: expanding a subdir the same way matches too.
        let sync_src = sync_ws.node_at_path(Path::new("/root/src")).unwrap();
        let split_src = split_ws.node_at_path(Path::new("/root/src")).unwrap();
        sync_ws.expand(sync_src).unwrap();
        let src_path = split_ws.get(split_src).unwrap().path.clone();
        let src_entries = split_ws.provider().read_dir(&src_path).unwrap();
        split_ws
            .expand_with_entries(split_src, src_entries)
            .unwrap();
        assert_eq!(sync_ws.flatten(), split_ws.flatten());
    }

    /// `expand_with_entries` honors the ignore matcher exactly as `expand` does — a pre-read
    /// entry that the matcher hides must NOT become a row.
    #[test]
    fn expand_with_entries_respects_ignore_matcher() {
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

        let mut ws = Workspace::open(
            PathBuf::from("/root"),
            Arc::new(fs.clone()),
            Box::new(LogIgnore),
        );
        // Read the directory ourselves (the raw read includes app.log) and install via the
        // off-thread path. The matcher must still strip app.log inside install_children.
        let entries = fs.read_dir(Path::new("/root")).unwrap();
        ws.expand_with_entries(ws.root_id(), entries).unwrap();

        let rows = ws.flatten();
        assert_eq!(rows.len(), 1, "only main.rs should be visible");
        assert_eq!(rows[0].name, "main.rs");
    }

    /// A second `expand_with_entries` on an already-loaded node does NOT re-allocate children —
    /// it mirrors `expand`'s lazy-load short-circuit (so a superseded-then-retried install is safe).
    #[test]
    fn expand_with_entries_second_install_is_noop() {
        let mut ws = simple_workspace();
        let root = ws.root_id();
        let path = ws.get(root).unwrap().path.clone();

        let entries = ws.provider().read_dir(&path).unwrap();
        ws.expand_with_entries(root, entries).unwrap();
        let first = ws.flatten();
        let child_count = match &ws.get(root).unwrap().children {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!("expected loaded"),
        };

        // Collapse and install AGAIN with a fresh read — must be a structural no-op (cached).
        ws.collapse(root);
        let entries2 = ws.provider().read_dir(&path).unwrap();
        ws.expand_with_entries(root, entries2).unwrap();

        let second_count = match &ws.get(root).unwrap().children {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!("expected loaded"),
        };
        assert_eq!(
            child_count, second_count,
            "second install must not re-allocate children"
        );
        assert_eq!(first, ws.flatten(), "flatten unchanged after re-install");
    }

    /// `expand_with_entries` on a file node is a silent no-op (files are not expandable),
    /// matching `expand`'s file guard.
    #[test]
    fn expand_with_entries_on_file_is_noop() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();
        let cargo_id = ws.node_at_path(Path::new("/root/Cargo.toml")).unwrap();
        assert_eq!(ws.get(cargo_id).unwrap().kind, FileKind::File);

        // Installing entries onto a file must not expand it or add children.
        ws.expand_with_entries(cargo_id, vec![]).unwrap();
        assert!(!ws.is_expanded(cargo_id));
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

        let mut ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(LogIgnore));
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

        let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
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

        let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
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

    /// Build a fully-expanded chain of `depth` nested directories
    /// (`/root/d0/d1/.../d{depth-1}`) and return the open, expanded workspace.
    fn seed_deep_chain(depth: usize) -> Workspace {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        let mut path = PathBuf::from("/root");
        for i in 0..depth {
            path.push(format!("d{i}"));
            fs.create_dir(&path).unwrap();
        }
        let mut ws = Workspace::open(PathBuf::from("/root"), Arc::new(fs), Box::new(NoIgnore));
        // Expand the whole chain so every directory is visible in `flatten`.
        ws.expand(ws.root_id()).unwrap();
        let mut cur = ws.root_id();
        for _ in 0..depth {
            let next = match ws.get(cur).unwrap().children.clone() {
                Children::Loaded(ids) if !ids.is_empty() => ids[0],
                _ => break,
            };
            ws.expand(next).unwrap();
            cur = next;
        }
        ws
    }

    #[test]
    fn flatten_handles_deep_chain_without_recursion_overflow() {
        // A long expanded directory chain must not overflow the stack: the
        // iterative worklist walks it on the heap. We run `flatten` on a thread
        // with a deliberately small (128 KiB) stack — the previous recursive
        // `flatten_node` overflowed it at this depth, while the iterative version
        // completes because its worklist lives on the heap. The small stack keeps
        // the chain length modest (the in-memory provider's `read_dir` scan makes
        // the expand-loop setup O(depth²); the walk itself is O(depth)).
        let depth = 2_000;
        let ws = seed_deep_chain(depth);

        let handle = std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || ws.flatten())
            .expect("spawn flatten thread");
        let rows = handle.join().expect("flatten must not overflow the stack");

        assert_eq!(rows.len(), depth);
        // Depth increases monotonically by 1 down the chain (pre-order, top-down).
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.depth as usize, i, "row {i} has wrong depth");
            assert_eq!(row.name, format!("d{i}"));
        }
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
        let mut ws = Workspace::open(root.to_path_buf(), Arc::new(fs), Box::new(matcher));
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

    // ── GitignoreMatcher::new_with_error ──────────────────────────────────────

    #[test]
    fn gitignore_matcher_new_with_error_compiles_and_is_callable() {
        // Pass a non-existent root — no .gitignore → no parse error.
        let (matcher, err) = GitignoreMatcher::new_with_error(&std::path::PathBuf::from(
            "/nonexistent/__lini_no_such_dir",
        ));
        let _ = matcher;
        // A missing .gitignore is not an error per the ignore crate.
        assert!(
            err.is_none(),
            "missing .gitignore must produce None, not an error"
        );
    }

    // ── remove_subtree tests ──────────────────────────────────────────────────

    /// Build: /r/src/ (dir), /r/Cargo.toml (file)
    fn two_child_workspace() -> Workspace {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.create_dir(Path::new("/r/src")).unwrap();
        fs.write(Path::new("/r/Cargo.toml"), b"[package]").unwrap();
        Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore))
    }

    fn get_src_id(ws: &Workspace) -> NodeId {
        match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0], // dirs-first: src comes before Cargo.toml
            Children::Unloaded => panic!("root not loaded"),
        }
    }

    #[test]
    fn remove_subtree_tombstones_node_and_removes_from_parent() {
        let mut ws = two_child_workspace();
        ws.expand(ws.root_id()).unwrap();
        let src_id = get_src_id(&ws);

        ws.remove_subtree(src_id);

        // Arena slot is tombstoned.
        assert!(
            ws.arena[src_id.0 as usize].is_none(),
            "src arena slot should be None"
        );
        // Parent's children no longer contain src_id.
        let root_children = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids,
            _ => panic!(),
        };
        assert!(!root_children.contains(&src_id));
    }

    #[test]
    fn remove_subtree_removes_from_expanded_and_path_index() {
        let mut ws = two_child_workspace();
        ws.expand(ws.root_id()).unwrap();
        let src_id = get_src_id(&ws);
        ws.expand(src_id).unwrap();
        assert!(ws.expanded.contains(&src_id));
        assert!(ws.path_index.contains_key(Path::new("/r/src")));

        ws.remove_subtree(src_id);

        assert!(
            !ws.expanded.contains(&src_id),
            "src should be removed from expanded"
        );
        assert!(
            !ws.path_index.contains_key(Path::new("/r/src")),
            "src should be removed from path_index"
        );
    }

    #[test]
    fn flatten_skips_tombstoned_nodes() {
        let mut ws = two_child_workspace();
        ws.expand(ws.root_id()).unwrap();
        let src_id = get_src_id(&ws);

        ws.remove_subtree(src_id);

        let rows = ws.flatten();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert!(
            !names.contains(&"src"),
            "src should not appear in flatten after removal"
        );
        // Cargo.toml should still be there.
        assert!(names.contains(&"Cargo.toml"));
    }

    #[test]
    fn node_at_path_returns_none_after_removal() {
        let mut ws = two_child_workspace();
        ws.expand(ws.root_id()).unwrap();
        let src_id = get_src_id(&ws);

        ws.remove_subtree(src_id);

        assert_eq!(ws.node_at_path(Path::new("/r/src")), None);
    }

    #[test]
    fn node_ids_of_other_nodes_unchanged_after_removal() {
        let mut ws = two_child_workspace();
        ws.expand(ws.root_id()).unwrap();
        let src_id = get_src_id(&ws);

        // Get Cargo.toml id before removal.
        let cargo_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[1],
            _ => panic!(),
        };
        let cargo_id_before = cargo_id;

        ws.remove_subtree(src_id);

        // Cargo.toml still has the same NodeId.
        let rows = ws.flatten();
        let cargo_row = rows.iter().find(|r| r.name == "Cargo.toml").unwrap();
        assert_eq!(cargo_row.id, cargo_id_before);
    }

    // ── path_index tests ──────────────────────────────────────────────────────

    #[test]
    fn node_at_path_round_trips_after_load() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id_from_children = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            _ => panic!(),
        };

        let src_id_from_index = ws.node_at_path(Path::new("/root/src"));
        assert_eq!(src_id_from_index, Some(src_id_from_children));
    }

    #[test]
    fn node_at_path_updated_after_rename() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            _ => panic!(),
        };

        ws.rename_node(src_id, PathBuf::from("/root/source"));

        assert_eq!(ws.node_at_path(Path::new("/root/src")), None);
        assert_eq!(ws.node_at_path(Path::new("/root/source")), Some(src_id));
    }

    #[test]
    fn node_at_path_updates_descendants_after_rename() {
        let mut ws = simple_workspace();
        ws.expand(ws.root_id()).unwrap();

        let src_id = match ws.get(ws.root_id()).unwrap().children.clone() {
            Children::Loaded(ids) => ids[0],
            _ => panic!(),
        };
        ws.expand(src_id).unwrap();

        // Get main.rs id before rename.
        let main_id = ws.node_at_path(Path::new("/root/src/main.rs")).unwrap();

        ws.rename_node(src_id, PathBuf::from("/root/source"));

        // Old path gone.
        assert_eq!(ws.node_at_path(Path::new("/root/src/main.rs")), None);
        // New path works.
        assert_eq!(
            ws.node_at_path(Path::new("/root/source/main.rs")),
            Some(main_id)
        );
    }

    // ── Rename-collision guard ────────────────────────────────────────────────

    /// Rename `a` onto an existing `b`:
    /// - `b`'s old node must be gone from arena/index/flatten.
    /// - `a`'s NodeId must now be findable at path `b`.
    /// - flatten must be consistent (no duplicate, no stale entry).
    #[test]
    fn rename_onto_existing_removes_victim_and_keeps_renamed_node() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/a"), b"aaa").unwrap();
        fs.write(Path::new("/r/b"), b"bbb").unwrap();

        let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();

        // Locate a and b NodeIds.
        let a_id = ws.node_at_path(Path::new("/r/a")).unwrap();
        let b_id = ws.node_at_path(Path::new("/r/b")).unwrap();
        assert_ne!(a_id, b_id);

        // Rename a → b (clobber b).
        ws.rename_node(a_id, PathBuf::from("/r/b"));

        // a's NodeId now lives at path /r/b.
        assert_eq!(
            ws.node_at_path(Path::new("/r/b")),
            Some(a_id),
            "renamed node's id must resolve at new path"
        );
        // Old path /r/a is gone.
        assert_eq!(ws.node_at_path(Path::new("/r/a")), None);
        // Victim b's old NodeId is tombstoned.
        assert!(
            ws.get(b_id).is_none(),
            "victim's arena slot must be tombstoned after clobber"
        );
        // flatten is consistent: exactly one row named "b", none named "a".
        let rows = ws.flatten();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(
            names.iter().filter(|&&n| n == "b").count(),
            1,
            "exactly one 'b' row in flatten; got {names:?}"
        );
        assert!(
            !names.contains(&"a"),
            "'a' must not appear in flatten after rename; got {names:?}"
        );
        // The row for 'b' must carry a's NodeId.
        let b_row = rows.iter().find(|r| r.name == "b").unwrap();
        assert_eq!(b_row.id, a_id, "row id must be a's NodeId");
    }

    // ── apply_events tests ────────────────────────────────────────────────────

    fn events_workspace() -> Workspace {
        // /r/  (expanded)
        //   Cargo.toml  (file)
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/Cargo.toml"), b"[package]").unwrap();
        let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
        ws.expand(ws.root_id()).unwrap();
        ws
    }

    #[test]
    fn apply_events_created_inserts_into_loaded_parent() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/Cargo.toml"), b"[package]").unwrap();

        // Expand before the new file exists in the fs.
        let mut ws = Workspace::open(
            PathBuf::from("/r"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();

        // Simulate the file being created on disk (add to InMemoryFs so metadata works).
        fs.write(Path::new("/r/new.rs"), b"").unwrap();

        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/new.rs"),
            kind: crate::WatchKind::Created,
        }]);

        assert!(delta.changed, "expected changed=true after Created");
        let names: Vec<String> = ws.flatten().into_iter().map(|r| r.name).collect();
        assert!(
            names.contains(&"new.rs".to_string()),
            "new.rs should appear in flatten; got {names:?}"
        );
    }

    #[test]
    fn apply_events_removed_removes_node() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/Cargo.toml"), b"[package]").unwrap();
        let mut ws = Workspace::open(
            PathBuf::from("/r"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();

        // A `Removed` event means the file is actually gone on disk (the M2 guard re-stats).
        fs.remove(Path::new("/r/Cargo.toml")).unwrap();
        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/Cargo.toml"),
            kind: crate::WatchKind::Removed,
        }]);

        assert!(delta.changed, "expected changed=true after Removed");
        let names: Vec<String> = ws.flatten().into_iter().map(|r| r.name).collect();
        assert!(
            !names.contains(&"Cargo.toml".to_string()),
            "Cargo.toml should be gone; got {names:?}"
        );
    }

    /// M2 regression: a STALE/duplicate `Removed` echo for a path that was removed-then-recreated
    /// must NOT tombstone the new node (the recreated file still exists on disk, so the echo is a
    /// no-op).
    #[test]
    fn stale_removed_echo_does_not_tombstone_recreated_node() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.write(Path::new("/r/a.txt"), b"v1").unwrap();
        let mut ws = Workspace::open(
            PathBuf::from("/r"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();

        // Remove a.txt (real) + apply the Removed event.
        fs.remove(Path::new("/r/a.txt")).unwrap();
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/a.txt"),
            kind: crate::WatchKind::Removed,
        }]);
        // Recreate a.txt (real) + apply the Created event — a NEW node.
        fs.write(Path::new("/r/a.txt"), b"v2").unwrap();
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/a.txt"),
            kind: crate::WatchKind::Created,
        }]);
        let new_id = ws.node_at_path(Path::new("/r/a.txt"));
        assert!(new_id.is_some(), "a.txt must be back after recreate");

        // A DELAYED duplicate Removed echo (from the first delete) arrives — file exists again.
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/a.txt"),
            kind: crate::WatchKind::Removed,
        }]);
        assert_eq!(
            ws.node_at_path(Path::new("/r/a.txt")),
            new_id,
            "the stale Removed echo must NOT remove the recreated node"
        );
    }

    /// M1 regression: a CROSS-DIRECTORY rename (a move) must re-parent the node — it keeps its
    /// NodeId but becomes a child of the new directory at the new depth, matching a fresh rebuild.
    #[test]
    fn cross_dir_rename_reparents_the_node() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/root")).unwrap();
        fs.create_dir(Path::new("/root/src")).unwrap();
        fs.write(Path::new("/root/src/main.rs"), b"fn main(){}")
            .unwrap();
        let mut ws = Workspace::open(
            PathBuf::from("/root"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();
        let src_id = ws.node_at_path(Path::new("/root/src")).unwrap();
        ws.expand(src_id).unwrap();
        let main_id = ws.node_at_path(Path::new("/root/src/main.rs")).unwrap();

        // External move: /root/src/main.rs -> /root/main.rs (different parent dir).
        fs.rename(Path::new("/root/src/main.rs"), Path::new("/root/main.rs"))
            .unwrap();
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/root/src/main.rs"),
            kind: crate::WatchKind::Renamed {
                from: PathBuf::from("/root/src/main.rs"),
                to: PathBuf::from("/root/main.rs"),
            },
        }]);

        // Same NodeId, but now parented under root at depth 0 (not nested under src).
        let node = ws.get(main_id).expect("node survives the move");
        assert_eq!(node.path, PathBuf::from("/root/main.rs"));
        assert_eq!(
            node.parent,
            Some(ws.root_id()),
            "the moved node must be re-parented to root"
        );
        let row = ws
            .flatten()
            .into_iter()
            .find(|r| r.id == main_id)
            .expect("moved node is visible");
        assert_eq!(
            row.depth, 0,
            "moved file renders at root depth, got {row:?}"
        );
        // It is no longer a child of src.
        assert!(
            ws.node_at_path(Path::new("/root/src/main.rs")).is_none(),
            "old path must not resolve"
        );
    }

    #[test]
    fn apply_events_renamed_updates_node_keeps_id() {
        let mut ws = events_workspace();

        let cargo_id = ws.node_at_path(Path::new("/r/Cargo.toml")).unwrap();

        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/Cargo.toml"),
            kind: crate::WatchKind::Renamed {
                from: PathBuf::from("/r/Cargo.toml"),
                to: PathBuf::from("/r/Cargo2.toml"),
            },
        }]);

        assert!(delta.changed, "expected changed=true after Renamed");
        // Old path gone, new path present.
        assert_eq!(ws.node_at_path(Path::new("/r/Cargo.toml")), None);
        assert_eq!(ws.node_at_path(Path::new("/r/Cargo2.toml")), Some(cargo_id));
        // Node has updated name.
        assert_eq!(ws.get(cargo_id).unwrap().name, "Cargo2.toml");
    }

    #[test]
    fn apply_events_renamed_unknown_from_treats_as_created() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();

        // Start with an empty dir — expand before the file exists.
        let mut ws = Workspace::open(
            PathBuf::from("/r"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();

        // Simulate the rename target arriving on disk.
        fs.write(Path::new("/r/new.txt"), b"").unwrap();

        // ghost.txt is not in the tree, so Renamed{from=ghost.txt, to=new.txt}
        // is treated as Created{new.txt}.
        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/ghost.txt"),
            kind: crate::WatchKind::Renamed {
                from: PathBuf::from("/r/ghost.txt"),
                to: PathBuf::from("/r/new.txt"),
            },
        }]);

        // Should treat as Created{/r/new.txt}.
        assert!(delta.changed, "expected changed=true (treated as Created)");
        let names: Vec<String> = ws.flatten().into_iter().map(|r| r.name).collect();
        assert!(
            names.contains(&"new.txt".to_string()),
            "new.txt should appear; got {names:?}"
        );
    }

    #[test]
    fn apply_events_modified_is_noop() {
        let mut ws = events_workspace();

        let before = ws.flatten();
        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/Cargo.toml"),
            kind: crate::WatchKind::Modified,
        }]);

        assert!(!delta.changed, "Modified should not change the tree");
        assert_eq!(ws.flatten(), before);
    }

    #[test]
    fn apply_events_unknown_parent_ignores_created() {
        let mut ws = events_workspace();

        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/unknown_parent/new.rs"),
            kind: crate::WatchKind::Created,
        }]);

        assert!(
            !delta.changed,
            "Created with unknown parent should be ignored"
        );
    }

    #[test]
    fn remove_then_create_same_path_works() {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.create_dir(Path::new("/r/src")).unwrap();

        // Expand before newsrc exists — so only src is in the tree.
        let mut ws = Workspace::open(
            PathBuf::from("/r"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();

        let src_id = ws.node_at_path(Path::new("/r/src")).unwrap();
        ws.remove_subtree(src_id);

        // Simulate newsrc appearing on disk.
        fs.write(Path::new("/r/newsrc"), b"").unwrap();

        // Apply a Created event for newsrc — should not panic.
        let delta = ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/newsrc"),
            kind: crate::WatchKind::Created,
        }]);

        assert!(delta.changed);
        let names: Vec<String> = ws.flatten().into_iter().map(|r| r.name).collect();
        assert!(names.contains(&"newsrc".to_string()));
    }

    // ── Workspace mutation + dedup tests ─────────────────────────────────────────

    /// Seed layout:
    /// ```text
    /// /r/
    ///   src/        (dir, expanded)
    ///     main.rs   (file)
    ///   Cargo.toml  (file)
    /// ```
    fn mutation_workspace() -> (Workspace, InMemoryFs) {
        let fs = InMemoryFs::new();
        fs.create_dir(Path::new("/r")).unwrap();
        fs.create_dir(Path::new("/r/src")).unwrap();
        fs.write(Path::new("/r/src/main.rs"), b"fn main(){}")
            .unwrap();
        fs.write(Path::new("/r/Cargo.toml"), b"[package]").unwrap();
        let mut ws = Workspace::open(
            PathBuf::from("/r"),
            Arc::new(fs.clone()),
            Box::new(NoIgnore),
        );
        ws.expand(ws.root_id()).unwrap();
        let src_id = ws.node_at_path(Path::new("/r/src")).unwrap();
        ws.expand(src_id).unwrap();
        (ws, fs)
    }

    /// `create_file` inserts exactly one node; the echo `Created` is a no-op.
    #[test]
    fn create_file_idempotent_after_echo() {
        let (mut ws, _fs) = mutation_workspace();
        let src_id = ws.node_at_path(Path::new("/r/src")).unwrap();

        let before = match ws.get(src_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!("src not loaded"),
        };

        let new_id = ws.create_file(src_id, "lib.rs").unwrap();
        assert!(new_id.is_some(), "must return NodeId for loaded parent");

        let after_create = match ws.get(src_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!(),
        };
        assert_eq!(after_create, before + 1);

        // Simulate the OS-watcher echo — must be a no-op.
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/src/lib.rs"),
            kind: crate::WatchKind::Created,
        }]);

        let after_echo = match ws.get(src_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!(),
        };
        assert_eq!(after_echo, after_create, "echo Created must be a no-op");
        assert_eq!(
            ws.flatten().iter().filter(|r| r.name == "lib.rs").count(),
            1,
            "exactly one lib.rs row"
        );
    }

    /// `create_dir` inserts exactly one dir node; the echo is a no-op.
    #[test]
    fn create_dir_idempotent_after_echo() {
        let (mut ws, _fs) = mutation_workspace();
        let root_id = ws.root_id();

        let before = match ws.get(root_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!(),
        };

        let new_id = ws.create_dir(root_id, "tests").unwrap();
        assert!(new_id.is_some());

        let after_create = match ws.get(root_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!(),
        };
        assert_eq!(after_create, before + 1);

        // Echo — no-op.
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/tests"),
            kind: crate::WatchKind::Created,
        }]);

        let after_echo = match ws.get(root_id).unwrap().children.clone() {
            Children::Loaded(ids) => ids.len(),
            Children::Unloaded => panic!(),
        };
        assert_eq!(after_echo, after_create, "echo Created is a no-op");
    }

    /// `rename` moves the node; both `Renamed` echo and `[Removed{from}, Created{to}]` are no-ops.
    #[test]
    fn rename_idempotent_after_echo() {
        let (mut ws, _fs) = mutation_workspace();
        let cargo_id = ws.node_at_path(Path::new("/r/Cargo.toml")).unwrap();

        ws.rename(cargo_id, "Cargo2.toml").unwrap();

        assert_eq!(ws.node_at_path(Path::new("/r/Cargo.toml")), None);
        assert!(ws.node_at_path(Path::new("/r/Cargo2.toml")).is_some());

        // Echo 1: Renamed{from,to} — no-op.
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/Cargo.toml"),
            kind: crate::WatchKind::Renamed {
                from: PathBuf::from("/r/Cargo.toml"),
                to: PathBuf::from("/r/Cargo2.toml"),
            },
        }]);
        assert_eq!(
            ws.flatten()
                .iter()
                .filter(|r| r.name == "Cargo2.toml")
                .count(),
            1,
            "exactly one Cargo2.toml after Renamed echo"
        );
        assert_eq!(
            ws.flatten()
                .iter()
                .filter(|r| r.name == "Cargo.toml")
                .count(),
            0
        );

        // Echo 2: alternate OS shape [Removed{from}, Created{to}] — also no-op.
        ws.apply_events(&[
            crate::WatchEvent {
                path: PathBuf::from("/r/Cargo.toml"),
                kind: crate::WatchKind::Removed,
            },
            crate::WatchEvent {
                path: PathBuf::from("/r/Cargo2.toml"),
                kind: crate::WatchKind::Created,
            },
        ]);
        assert_eq!(
            ws.flatten()
                .iter()
                .filter(|r| r.name == "Cargo2.toml")
                .count(),
            1,
            "exactly one Cargo2.toml after alt echo"
        );
    }

    /// `remove` deletes the subtree; echo `Removed` leaves it absent (no panic, no resurrection).
    #[test]
    fn remove_idempotent_after_echo() {
        let (mut ws, _fs) = mutation_workspace();
        let src_id = ws.node_at_path(Path::new("/r/src")).unwrap();

        ws.remove(src_id).unwrap();

        assert_eq!(ws.node_at_path(Path::new("/r/src")), None);
        assert!(!ws.flatten().iter().any(|r| r.name == "src"));

        // Echo Removed — no panic, no resurrection.
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/src"),
            kind: crate::WatchKind::Removed,
        }]);
        assert_eq!(ws.node_at_path(Path::new("/r/src")), None);
        assert!(
            !ws.flatten().iter().any(|r| r.name == "src"),
            "src must stay absent after Removed echo"
        );
    }

    /// An EXTERNAL `Created` event for a path no op created DOES add a node.
    /// Proves genuine external changes still merge into the tree.
    #[test]
    fn external_create_merges_into_tree() {
        let (mut ws, fs) = mutation_workspace();

        // Seed the file in the underlying provider so metadata() works.
        fs.write(Path::new("/r/external.rs"), b"// external")
            .unwrap();

        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/external.rs"),
            kind: crate::WatchKind::Created,
        }]);

        assert!(
            ws.node_at_path(Path::new("/r/external.rs")).is_some(),
            "external Created must add node to tree"
        );
        assert!(
            ws.flatten().iter().any(|r| r.name == "external.rs"),
            "external.rs must appear in flatten"
        );
    }

    /// A `Created` event for a path that cannot be `stat`ed (stale/racing — never written
    /// to the provider) must NOT insert a phantom node. Guards `apply_create` against
    /// inserting an entry that doesn't exist on disk.
    #[test]
    fn created_event_for_unstattable_path_inserts_nothing() {
        let (mut ws, _fs) = mutation_workspace();

        // Note: `/r/ghost.rs` is NEVER written to the provider, so metadata() errors.
        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/ghost.rs"),
            kind: crate::WatchKind::Created,
        }]);

        assert!(
            ws.node_at_path(Path::new("/r/ghost.rs")).is_none(),
            "a Created event for an unstattable path must not insert a phantom node"
        );
        assert!(
            !ws.flatten().iter().any(|r| r.name == "ghost.rs"),
            "phantom node must not appear in flatten"
        );
    }

    /// A malformed `Created` event whose parent is a *file* (not a directory) must NOT
    /// push a child into the file node. `apply_create` requires the parent to be a `Dir`.
    #[test]
    fn created_event_under_a_file_parent_inserts_nothing() {
        let (mut ws, _fs) = mutation_workspace();
        // `/r/Cargo.toml` is a file in `mutation_workspace`.
        let file_id = ws.node_at_path(Path::new("/r/Cargo.toml")).unwrap();

        ws.apply_events(&[crate::WatchEvent {
            path: PathBuf::from("/r/Cargo.toml/child.rs"),
            kind: crate::WatchKind::Created,
        }]);

        assert!(
            ws.node_at_path(Path::new("/r/Cargo.toml/child.rs"))
                .is_none(),
            "must not insert a child under a file-kind parent"
        );
        match ws.get(file_id).map(|n| &n.children) {
            Some(Children::Loaded(ids)) => {
                assert!(ids.is_empty(), "file node must keep zero children")
            }
            other => panic!("expected Loaded(empty) children for a file, got {other:?}"),
        }
    }

    // ── Disk-seam child-name validation (defense-in-depth, spec A2) ────────────
    //
    // `child_path`/`rename` are the only place a raw `&str` becomes a disk path.
    // They reject any name that is not a single, non-traversing path component so
    // a caller that forgets the L5 `explorer::validate_name` pre-flight can never
    // write outside the parent directory.

    #[test]
    fn create_file_rejects_separator_name() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        let err = ws
            .create_file(root, "a/b")
            .expect_err("separator must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn create_file_rejects_backslash_name() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        let err = ws
            .create_file(root, "a\\b")
            .expect_err("backslash must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn create_dir_rejects_dotdot_name() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        let err = ws
            .create_dir(root, "..")
            .expect_err("`..` must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn create_file_rejects_dot_name() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        let err = ws.create_file(root, ".").expect_err("`.` must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn create_file_rejects_empty_name() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        let err = ws
            .create_file(root, "")
            .expect_err("empty name must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn create_file_rejects_nul_and_absolute_names() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        assert!(matches!(
            ws.create_file(root, "a\0b"),
            Err(FsError::InvalidPath(_))
        ));
        assert!(matches!(
            ws.create_file(root, "/etc/passwd"),
            Err(FsError::InvalidPath(_))
        ));
    }

    #[test]
    fn create_dir_rejects_traversal_name() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        let err = ws
            .create_dir(root, "../../etc/cron.d/x")
            .expect_err("multi-component traversal must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn rename_rejects_traversal_name() {
        let (mut ws, _fs) = mutation_workspace();
        let child = ws.node_at_path(Path::new("/r/Cargo.toml")).unwrap();
        let err = ws
            .rename(child, "../escapee")
            .expect_err("traversal must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn rename_rejects_separator_name() {
        let (mut ws, _fs) = mutation_workspace();
        let child = ws.node_at_path(Path::new("/r/Cargo.toml")).unwrap();
        let err = ws
            .rename(child, "sub/dir")
            .expect_err("separator must be rejected");
        assert!(matches!(err, FsError::InvalidPath(_)), "got {err:?}");
    }

    #[test]
    fn create_file_accepts_ordinary_and_hidden_names() {
        let (mut ws, _fs) = mutation_workspace();
        let root = ws.root_id();
        // Ordinary and dotfile names are single components → accepted.
        assert!(ws.create_file(root, "README.md").is_ok());
        assert!(ws.create_file(root, ".gitignore").is_ok());
        assert!(ws.node_at_path(Path::new("/r/README.md")).is_some());
        assert!(ws.node_at_path(Path::new("/r/.gitignore")).is_some());
    }
}

// ── Proptests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod proptests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::{InMemoryFs, WatchEvent, WatchKind};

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
            let mut ws1 = Workspace::open(PathBuf::from("/r"), Arc::new(fs.clone()), Box::new(NoIgnore));
            let mut ws2 = Workspace::open(PathBuf::from("/r"), Arc::new(fs.clone()), Box::new(NoIgnore));

            let _ = ws1.expand(ws1.root_id());
            let _ = ws2.expand(ws2.root_id());

            assert_eq!(ws1.flatten(), ws2.flatten());
        }

        // ── expand_with_entries ≡ expand over arbitrary trees ─────────────────
        //
        // B5 equivalence: `expand_with_entries(id, read_dir(path))` must equal `expand(id)` for
        // any tree. The off-thread explorer install reads the directory on a background executor
        // and feeds the entries to `expand_with_entries`; this must be observationally identical
        // to the inline `expand` for the same directory.

        #[test]
        fn expand_with_entries_equivalent_to_expand(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 0..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut sync_ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs.clone()), Box::new(NoIgnore));
            let mut split_ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs.clone()), Box::new(NoIgnore));

            // Reference path: inline read.
            sync_ws.expand(sync_ws.root_id()).unwrap();

            // Off-thread path: caller reads, then installs.
            let root_path = split_ws.get(split_ws.root_id()).unwrap().path.clone();
            let entries = split_ws.provider().read_dir(&root_path).unwrap();
            split_ws.expand_with_entries(split_ws.root_id(), entries).unwrap();

            assert_eq!(
                sync_ws.flatten(),
                split_ws.flatten(),
                "expand_with_entries(read_dir) must equal expand for any tree"
            );
            assert_eq!(
                sync_ws.is_expanded(sync_ws.root_id()),
                split_ws.is_expanded(split_ws.root_id()),
            );
        }

        // ── flatten sort: dirs-first, then case-insensitive ───────────────────

        #[test]
        fn flatten_dirs_before_files(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 1..12usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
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
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));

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
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));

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
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();
            let root = ws.get(ws.root_id()).unwrap();
            let expected: Vec<String> = match &root.children {
                Children::Loaded(ids) => ids
                    .iter()
                    .filter_map(|id| ws.get(*id).map(|n| n.name.clone()))
                    .collect(),
                Children::Unloaded => Vec::new(),
            };
            let got: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
            assert_eq!(got, expected, "flatten must yield exactly the root's children, in order");
        }

        // ── nav in-range: down from last is None, up from first is None ───────

        #[test]
        fn nav_bounds(
            names in prop::collection::vec("[a-z][a-z0-9]{0,5}", 1..10usize),
        ) {
            let fs = build_fs("/r", &names);
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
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

            // Collect names that will be ignored (every name at positions 0, 2, 4, ...
            // based on seed parity determines which half).
            let ignored: std::collections::HashSet<String> = names
                .iter()
                .enumerate()
                .filter(|(i, _)| (i + seed) % 3 == 0)
                .map(|(_, n)| n.clone())
                .collect();

            let matcher = IndexIgnore { ignored: ignored.clone() };
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(matcher));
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
            let mut ws = Workspace::open(PathBuf::from("/r"), Arc::new(fs), Box::new(NoIgnore));
            let _ = ws.expand(ws.root_id());

            let rows = ws.flatten();
            if rows.is_empty() {
                return Ok(());
            }

            let first_id = rows[0].id;
            ws.rename_node(first_id, PathBuf::from("/r/renamed_node"));

            // The SAME NodeId resolves to the node after rename (id is rename-stable).
            assert_eq!(ws.node_at_path(Path::new("/r/renamed_node")), Some(first_id));
            let node = ws.get(first_id).unwrap();
            assert_eq!(node.name, "renamed_node");
        }

        // ── apply_events oracle: incremental must match fresh rebuild ─────────
        //
        // Spec D6/D8: "incremental apply_events EQUALS a full re-walk" for
        // create, remove, and rename on both files AND directories (including
        // nested/expanded subtrees).
        //
        // Seed layout (fixed):
        //   /r/
        //     dir_a/          <- dir, expanded in ws
        //       f1            <- file
        //       f2            <- file
        //     dir_b/          <- dir (not expanded, but loaded under root)
        //     file_x          <- file
        //
        // Mutations (proptest-chosen, 0..5):
        //   0 = remove file_x (if present)
        //   1 = create new top-level file "nx<N>"
        //   2 = remove dir_a (loaded subtree)
        //   3 = rename file f1 inside dir_a to a fresh name "rf<N>"
        //   4 = rename dir_a itself to a fresh name "rd<N>" (expanded dir rename)
        //
        // After all mutations, compare full flatten against an independent
        // fresh Workspace opened over the same mutated InMemoryFs with the
        // same expanded set (root + dir_a / its renamed version).
        //
        // Full VisibleRow tuples (name, depth, kind) are compared — not names alone.
        // Additionally asserts NodeId + expanded-flag survive a dir rename.

        #[test]
        fn apply_events_matches_fresh_rebuild(
            mutations in prop::collection::vec(0u8..5u8, 0..8usize),
        ) {
            // ── Fixed seed structure ──────────────────────────────────────────
            let root = PathBuf::from("/r");
            let fs = InMemoryFs::new();
            fs.create_dir(&root).unwrap_or(());
            fs.create_dir(&root.join("dir_a")).unwrap_or(());
            fs.write(&root.join("dir_a").join("f1"), b"f1").unwrap_or(());
            fs.write(&root.join("dir_a").join("f2"), b"f2").unwrap_or(());
            fs.create_dir(&root.join("dir_b")).unwrap_or(());
            fs.write(&root.join("file_x"), b"fx").unwrap_or(());

            // ── Build workspace, expand root AND dir_a ────────────────────────
            let mut ws = Workspace::open(root.clone(), Arc::new(fs.clone()), Box::new(NoIgnore));
            ws.expand(ws.root_id()).unwrap_or(());

            // Locate dir_a and expand it so its children are loaded.
            let dir_a_id_initial = ws.node_at_path(&root.join("dir_a"));
            if let Some(da_id) = dir_a_id_initial {
                ws.expand(da_id).unwrap_or(());
            }

            // ── Mutable state tracking ────────────────────────────────────────
            // We need to track what the current name of dir_a is (may be renamed)
            // and which extra-nodes have been created, to keep fs and ws in sync.
            let mut file_x_exists = true;
            let mut dir_a_name: Option<String> = Some("dir_a".to_string());
            let mut f1_exists = true;  // f1 inside dir_a
            let mut extra_nx_counter = 0usize;
            let mut extra_rf_counter = 0usize;
            let mut extra_rd_counter = 0usize;

            for mutation in &mutations {
                match mutation {
                    // 0: remove file_x if present
                    0 => {
                        if file_x_exists {
                            let path = root.join("file_x");
                            let _ = fs.remove(&path);
                            ws.apply_events(&[WatchEvent {
                                path: path.clone(),
                                kind: WatchKind::Removed,
                            }]);
                            file_x_exists = false;
                        }
                    }
                    // 1: create a fresh top-level file
                    1 => {
                        let name = format!("nx{extra_nx_counter}");
                        extra_nx_counter += 1;
                        let path = root.join(&name);
                        let _ = fs.write(&path, b"new");
                        ws.apply_events(&[WatchEvent {
                            path: path.clone(),
                            kind: WatchKind::Created,
                        }]);
                    }
                    // 2: remove dir_a subtree (if still present)
                    2 => {
                        if let Some(ref dname) = dir_a_name.clone() {
                            let path = root.join(dname);
                            let _ = fs.remove(&path);
                            ws.apply_events(&[WatchEvent {
                                path: path.clone(),
                                kind: WatchKind::Removed,
                            }]);
                            dir_a_name = None;
                            f1_exists = false;
                        }
                    }
                    // 3: rename f1 inside dir_a to a fresh name (if both exist)
                    3 => {
                        if let (Some(ref dname), true) = (dir_a_name.clone(), f1_exists) {
                            let from = root.join(dname).join("f1");
                            let new_fname = format!("rf{extra_rf_counter}");
                            extra_rf_counter += 1;
                            let to = root.join(dname).join(&new_fname);
                            let _ = fs.rename(&from, &to);
                            ws.apply_events(&[WatchEvent {
                                path: from.clone(),
                                kind: WatchKind::Renamed { from: from.clone(), to: to.clone() },
                            }]);
                            f1_exists = false; // f1 is now renamed; we don't track the new name
                        }
                    }
                    // 4: rename dir_a itself to a fresh name (if present)
                    4 => {
                        if let Some(ref dname) = dir_a_name.clone() {
                            let from = root.join(dname);
                            let new_dname = format!("rd{extra_rd_counter}");
                            extra_rd_counter += 1;
                            let to = root.join(&new_dname);

                            // Capture dir_a's NodeId BEFORE rename to check it survives.
                            let dir_a_id_before = ws.node_at_path(&from);
                            let was_expanded = dir_a_id_before.map(|id| ws.expanded.contains(&id)).unwrap_or(false);

                            let _ = fs.rename(&from, &to);
                            ws.apply_events(&[WatchEvent {
                                path: from.clone(),
                                kind: WatchKind::Renamed { from: from.clone(), to: to.clone() },
                            }]);

                            // Assert: NodeId and expanded-flag survive the dir rename.
                            if let Some(before_id) = dir_a_id_before {
                                let after_id = ws.node_at_path(&to);
                                prop_assert_eq!(
                                    after_id,
                                    Some(before_id),
                                    "dir rename must preserve NodeId"
                                );
                                if was_expanded {
                                    prop_assert!(
                                        ws.expanded.contains(&before_id),
                                        "expanded flag must survive dir rename"
                                    );
                                }
                            }

                            dir_a_name = Some(new_dname);
                        }
                    }
                    _ => {}
                }
            }

            // ── Build the oracle: fresh Workspace over the mutated fs ─────────
            let mut ws2 = Workspace::open(root.clone(), Arc::new(fs.clone()), Box::new(NoIgnore));
            ws2.expand(ws2.root_id()).unwrap_or(());

            // Expand whichever dir_a name (possibly renamed) is in ws2.
            if let Some(ref dname) = dir_a_name {
                if let Some(da_id2) = ws2.node_at_path(&root.join(dname)) {
                    // Only expand in oracle if incremental ws has it expanded.
                    if let Some(da_id) = ws.node_at_path(&root.join(dname)) {
                        if ws.expanded.contains(&da_id) {
                            ws2.expand(da_id2).unwrap_or(());
                        }
                    }
                }
            }

            // ── Compare full VisibleRow tuples (name, depth, kind) ────────────
            // We project to (name, depth, kind) — NodeIds differ between the two
            // workspaces (independent allocations), but everything else must match.
            let proj = |r: VisibleRow| (r.name, r.depth, r.kind);
            let rows1: Vec<_> = ws.flatten().into_iter().map(proj).collect();
            let rows2: Vec<_> = ws2.flatten().into_iter().map(proj).collect();

            prop_assert_eq!(
                rows1,
                rows2,
                "incremental apply_events must equal fresh rebuild (full tuple compare)"
            );
        }

        // ── Disk-seam child-name validation: never escapes the parent ─────────
        //
        // Spec A2 (defense-in-depth): `child_path` is the only place a raw `&str`
        // becomes a disk path. However adversarial the name (any printable char,
        // including `/`, `\`, `..`, NUL via the broader category below), either
        //   (a) it is rejected with `FsError::InvalidPath`, or
        //   (b) it resolves to a single child *directly under the parent* — its
        //       `.parent()` equals the original parent path, so it never escapes.
        #[test]
        fn child_path_never_escapes_parent(name in "\\PC{0,40}") {
            let fs = InMemoryFs::new();
            fs.create_dir(Path::new("/r")).unwrap();
            let mut ws = Workspace::open(
                PathBuf::from("/r"),
                Arc::new(fs),
                Box::new(NoIgnore),
            );
            ws.expand(ws.root_id()).unwrap();
            let root = ws.root_id();
            let parent_path = ws.get(root).unwrap().path.clone();

            match ws.child_path(root, &name) {
                Ok(p) => {
                    // The load-bearing security invariant: an accepted name always
                    // resolves to a direct child of the parent, so it can never
                    // escape the workspace root. (A legal single-component filename
                    // may still *contain* the substring "..", e.g. "..foo" — that
                    // does not traverse, hence we assert on the parent, not the text.)
                    prop_assert_eq!(p.parent(), Some(parent_path.as_path()));
                    prop_assert_eq!(
                        Path::new(&name).components().count(),
                        1,
                        "accepted name must be a single component"
                    );
                    // And it is never the traversal component itself.
                    prop_assert!(name != "." && name != "..");
                }
                Err(e) => {
                    // Rejected ⇒ must be the typed, non-bypassable backstop.
                    prop_assert!(matches!(e, FsError::InvalidPath(_)), "got {e:?}");
                }
            }
        }
    }
}

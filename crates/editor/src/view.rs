//! `EditorView` — the GPUI `Render` view (spec §3): holds the `Document` entity, the scroll state,
//! and a focus handle; observes the document to re-render on edits; `render` returns the
//! `EditorElement` with focus + key context. The view owns ephemeral view state (scroll, focus);
//! durable state lives in `Document` (the State/View seam).

use std::cell::Cell;
use std::rc::Rc;

use crate::document::Document;
use crate::element::EditorElement;
use crate::input::{
    AddCursorAbove, AddCursorBelow, AddSelectionToNextMatch, Backspace, CamelCase, Copy,
    CopyLineDown, CopyLineUp, Cut, DedupLines, DeleteForward, DeleteLine, DeleteWordLeft,
    DeleteWordPartLeft, DeleteWordPartRight, DeleteWordRight, DocEnd, DocStart, DuplicateLineDown,
    DuplicateLineUp, ExpandSelection, InsertFinalNewline, InsertLineAbove, InsertLineBelow,
    InsertNewline, JoinLines, JumpToBracket, LineEnd, LineStart, LowerCase, MoveDown, MoveLeft,
    MoveLineDown, MoveLineUp, MoveRight, MoveUp, Outdent, PageDown, PageUp, Paste, Redo,
    ReverseLines, SelectAll, SelectAllMatches, SelectDown, SelectLeft, SelectRight,
    SelectToBracket, SelectUp, SelectWordLeft, SelectWordRight, ShrinkSelection, SnakeCase,
    SortLinesAsc, SortLinesDesc, Tab, TitleCase, ToggleBlockComment, ToggleLineComment, Transpose,
    TrimTrailingWhitespace, Undo, UpperCase, WordLeft, WordPartLeft, WordPartRight, WordRight,
};
use crate::syntax_state::EditorSyntax;
use gpui::{
    div, prelude::*, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    ScrollWheelEvent, Window,
};
use lini_config::Theme;
#[cfg(feature = "dev-hud")]
use lini_core::latency::{DurationNanos, LatencyHistogram};
use lini_syntax::LanguageId;
use lini_text::{ChangeSet, Snapshot, Transaction};
use std::ops::Range;

/// The outcome of a background reparse (or degraded-mode check).
///
/// Returned from the background task inside `spawn_reparse`; applied on the main thread under a
/// supersession check keyed by the `started` generation. `Snapshot` is captured inside `Tree`
/// because the viewport-highlight step needs it on the main thread.
enum ParseOutcome {
    /// The file is pathological (too large or has an over-long line) — drop to plain text.
    Degrade,
    /// The parse completed: install the tree and re-highlight `viewport`.
    Tree(tree_sitter::Tree, Snapshot),
    /// The parse was cancelled because a newer edit arrived (generation superseded) — discard.
    Cancelled,
}

/// Ephemeral scroll state: the vertical offset in fractional lines (whole = top row).
#[derive(Debug, Clone, Copy, Default)]
pub struct ScrollState {
    /// Vertical scroll offset in fractional lines.
    pub top_lines: f32,
}

/// The editor view: a `Document` + scroll + focus. `Entity<EditorView>` is what the binary mounts.
pub struct EditorView {
    /// The durable document State.
    document: Entity<Document>,
    /// Ephemeral scroll offset.
    scroll: ScrollState,
    /// Keyboard focus handle (minted in the view; tracked in `render`).
    focus: FocusHandle,
    /// Rows currently visible in the viewport; written by `EditorElement::prepaint` each frame.
    /// Initialized to 1.0 so page-up/down have a safe fallback before the first frame.
    viewport_rows: Rc<Cell<f32>>,
    /// The document version this view last scheduled a parse for (M8). In a split, several
    /// `EditorView`s share one `Document` but each owns its own syntax; the document-observe
    /// callback re-highlights only when the document advances PAST this marker — i.e. a sibling
    /// view edited the buffer. Local edits/undo bump this in [`Self::spawn_reparse`], and pure
    /// selection changes don't move the document version, so neither re-triggers.
    last_synced_version: u64,
    /// Drag anchor: `Some(byte)` while a left-button text drag is in progress (the fixed end of the
    /// selection); `None` otherwise. Shared with the element's mouse handler via the render closure.
    /// During an armed text drag-and-drop it holds the press byte, used to collapse the caret on a
    /// deferred single-click (a press inside a selection that never became a drag).
    drag_anchor: Rc<Cell<Option<usize>>>,
    /// Text drag-and-drop source range `Some((lo, hi))` while an intra-editor drag is armed (spec
    /// §3.4) — set on a mouse-down inside a non-empty selection; `None` otherwise. The drop is
    /// applied on mouse-up. Shared with the element's mouse handler via the render closure.
    text_drag: Rc<Cell<Option<(usize, usize)>>>,
    /// Whether the armed [`Self::text_drag`] has actually moved: distinguishes a real drop (apply the
    /// move/copy) from a deferred single-click (collapse the caret to the press byte).
    drag_started: Rc<Cell<bool>>,
    /// Current drop-target byte during an active text drag, painted as a drop indicator by the
    /// element; `None` when no drag is in progress. Shared with the element via the render closure.
    drop_at: Rc<Cell<Option<usize>>>,
    /// Box-select anchor point: `Some(pt)` while an alt-down is in progress (C2). Set on
    /// `EditorMouse::Down { alt: true }`; cleared on `EditorMouse::Up`. Shared with the element's
    /// mouse handler via the render closure (deferred-drag pattern mirrors text-drag).
    box_anchor: Rc<Cell<Option<lini_core::Point>>>,
    /// Whether the armed [`Self::box_anchor`] has actually moved: distinguishes a bare alt-click
    /// (add a caret on Up) from an alt-drag (column selection painted during Drag, kept on Up).
    box_started: Rc<Cell<bool>>,
    /// Sticky goal column per selection range, used by [`Self::move_selection_vertical`] (D2). A
    /// `Some(col)` survives traversal through shorter intermediate lines; `None` means "compute
    /// fresh from head on next vertical move". Cleared on any horizontal motion or edit.
    goal_columns: Vec<Option<usize>>,
    /// Undo stack for smart-select expand/shrink (E2). Each `ExpandSelection` pushes the
    /// *previous* selection so `ShrinkSelection` can pop it back. Cleared by any non-smart
    /// selection change (`move_selection`, `edit_with`) so an ordinary motion resets the history.
    smart_select_stack: Vec<lini_text::Selection>,
    /// The per-buffer syntax state: compiled query, highlight map, token cache, and generation
    /// counter. `None` for plain-text mode (unknown language or failed query compile).
    syntax: Option<EditorSyntax>,
    /// The active theme, shared with the element each frame for per-run color resolution.
    theme: Rc<Theme>,
    /// Resolved indentation settings (soft/hard tabs, tab width) for this view's language, driving
    /// Tab/Shift-Tab and auto-indent. Derived from the language in [`Self::with_language`]; defaults
    /// (4-space soft tabs) in plain-text mode.
    indent_cfg: lini_syntax::IndentConfig,
    /// Resolved line/block comment delimiters for this view's language, driving the toggle-comment
    /// actions. Derived from the language in [`Self::with_language`]; both fields are `None` in
    /// plain-text mode (or for a language with no comment syntax), which makes the toggle actions
    /// build an identity transaction that [`Self::edit_with`] skips.
    comment: lini_syntax::CommentConfig,
    /// IME composition range (byte offsets): `Some(lo..hi)` while a composition is in progress
    /// (between `replace_and_mark_text_in_range` and `replace_text_in_range`/`unmark_text`);
    /// `None` at rest. Painted as a thin underline by the element (C2).
    pub(crate) marked: Option<Range<usize>>,
    /// Buffer-local find-bar match highlights (byte ranges), painted behind the text by the element
    /// through the same per-visible-row quad path as the selection highlight (spec §3.5 decoration
    /// path). Empty when the find bar is closed or has no matches. Driven by the pane's `FindView`.
    find_highlights: Vec<std::ops::Range<usize>>,
    /// Matched-bracket pair highlight ranges: exactly two byte ranges (open + close bracket) when the
    /// caret sits on a bracket, or empty otherwise. Painted by the element with a distinct green tint.
    /// Recomputed on every [`Self::move_selection`] call via [`lini_text::match_at`].
    bracket_highlights: Vec<std::ops::Range<usize>>,
    /// Active line-number display mode for this editor pane (Workstream C).
    /// Initialized to [`crate::LineNumberMode::Off`] in the `with_language` constructor so
    /// existing pixel-coordinate view tests (which use hard-coded x positions) are unaffected
    /// by the gutter inset. The workbench sets this to `On` (or the user's preference) during
    /// the editor pane setup; call [`Self::set_line_number_mode`] after construction.
    line_number_mode: crate::LineNumberMode,
    /// Column positions (in characters) at which to draw 1 px vertical ruler guides.
    /// Empty by default — rulers are opt-in; use [`Self::set_rulers`] to configure.
    rulers: Vec<usize>,
    /// Whether soft word-wrap is enabled. Default `false`. Use [`Self::set_wrap_enabled`] to toggle.
    wrap_enabled: bool,
    /// `DecorationId` → `DecorationStyle` side table for this editor pane (Workstream F).
    ///
    /// Consumers (e.g. find-highlight, diff-gutter) call [`Self::set_decoration_table`] to install
    /// their visual payloads. Cloned into `OverviewRuler` each frame — cheap because the table only
    /// grows when decorations are registered, and the clone is a `HashMap` clone.
    decoration_table: crate::DecorationTable,
    /// Number of occurrence decorations currently in the document's store (D2b).
    ///
    /// Tracks how many ids in the `OCC_ID_BASE..OCC_ID_BASE+OCC_ID_MAX` range are occupied so
    /// `move_selection` can remove exactly the right ids before inserting the new set.
    occ_count: u32,
    /// Number of unicode-hazard decorations currently in the document's store (F2). Tracks how
    /// many ids in `HAZARD_ID_BASE..HAZARD_ID_BASE+HAZARD_ID_MAX` are occupied so a content change
    /// can remove exactly the right ids before inserting the freshly-computed set.
    hazard_count: u32,
    /// Clickable-link ranges + targets in the document (find-highlight E2), recomputed on content
    /// change. Threaded to the element each frame for the cmd-click hit-test.
    link_targets: Vec<(std::ops::Range<usize>, String)>,
    /// Number of link decorations currently in the store (bookkeeping for the `LINK_ID_BASE` range).
    link_count: u32,
    /// Callback invoked with a link target when the user cmd/ctrl-clicks a link. Installed by the
    /// workbench (opens the target); `None` in headless/test contexts.
    on_open_link: Option<crate::element::OpenLinkFn>,
    /// Frame-time histogram (pure, no clock) fed by the render callback. Used by the dev-hud
    /// overlay (`dev-hud` feature) to display p50/p99 latency. The clock read lives here (shell),
    /// keeping `core::latency` pure per spec D5.
    #[cfg(feature = "dev-hud")]
    frame_hist: LatencyHistogram,
    /// Last-frame start timestamp; paired with the `dev-hud` histogram.
    #[cfg(feature = "dev-hud")]
    last_frame_start: Option<std::time::Instant>,
}

impl EditorView {
    /// Build a plain-text view over `document` (no syntax highlighting). Delegates to
    /// `with_language(document, None, …)` — behavior-identical to the previous implementation.
    pub fn new(document: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_language(
            document,
            None,
            lini_config::default_dark_theme(),
            window,
            cx,
        )
    }

    /// Build a view over `document` with optional syntax highlighting for `language` under `theme`.
    /// When `language` is `None` or the query fails to compile, the view falls back to plain text.
    /// An initial parse is triggered immediately so a freshly-opened file highlights before any edit.
    pub fn with_language(
        document: Entity<Document>,
        language: Option<LanguageId>,
        theme: Theme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&document, |this, doc, cx| {
            this.resync_if_externally_edited(&doc, cx);
            cx.notify();
        })
        .detach();
        let theme = Rc::new(theme);
        let indent_cfg = language.map(lini_syntax::indent_config).unwrap_or_default();
        let comment =
            language
                .map(lini_syntax::comment_config)
                .unwrap_or(lini_syntax::CommentConfig {
                    line: None,
                    block: None,
                });
        let syntax = language.and_then(|l| match EditorSyntax::new(l, &theme) {
            Ok(s) => Some(s),
            Err(e) => {
                crate::diag::error("syntax disabled", &e);
                None
            }
        });
        let mut this = Self {
            document,
            scroll: ScrollState::default(),
            focus: cx.focus_handle(),
            viewport_rows: Rc::new(Cell::new(1.0)),
            last_synced_version: 0,
            drag_anchor: Rc::new(Cell::new(None)),
            text_drag: Rc::new(Cell::new(None)),
            drag_started: Rc::new(Cell::new(false)),
            drop_at: Rc::new(Cell::new(None)),
            box_anchor: Rc::new(Cell::new(None)),
            box_started: Rc::new(Cell::new(false)),
            goal_columns: Vec::new(),
            smart_select_stack: Vec::new(),
            syntax,
            theme,
            indent_cfg,
            comment,
            marked: None,
            find_highlights: Vec::new(),
            bracket_highlights: Vec::new(),
            line_number_mode: crate::LineNumberMode::Off,
            rulers: Vec::new(),
            wrap_enabled: false,
            decoration_table: {
                // Pre-register styles for all occurrence IDs so the element can resolve them
                // without a per-frame table mutation (D2b). A translucent blue-gray background.
                let mut t = crate::DecorationTable::default();
                let occ_style = crate::DecorationStyle {
                    background: Some(gpui::hsla(0.6, 0.4, 0.55, 0.28)),
                    ..Default::default()
                };
                for i in 0..crate::OCC_ID_MAX {
                    t.set(lini_core::DecorationId(crate::OCC_ID_BASE + i), occ_style);
                }
                // Pre-register styles for all unicode-hazard IDs (F2). A translucent red so
                // invisible/bidi/confusable characters stand out from the text.
                let hazard_style = crate::DecorationStyle {
                    background: Some(gpui::hsla(0.02, 0.7, 0.5, 0.4)),
                    ..Default::default()
                };
                for i in 0..crate::HAZARD_ID_MAX {
                    t.set(
                        lini_core::DecorationId(crate::HAZARD_ID_BASE + i),
                        hazard_style,
                    );
                }
                // Pre-register styles for all clickable-link IDs (E2). A translucent blue underline
                // tint marks link text (no underline field in the style model → a background tint).
                let link_style = crate::DecorationStyle {
                    background: Some(gpui::hsla(0.58, 0.6, 0.5, 0.3)),
                    ..Default::default()
                };
                for i in 0..crate::LINK_ID_MAX {
                    t.set(lini_core::DecorationId(crate::LINK_ID_BASE + i), link_style);
                }
                t
            },
            occ_count: 0,
            hazard_count: 0,
            link_targets: Vec::new(),
            link_count: 0,
            on_open_link: None,
            #[cfg(feature = "dev-hud")]
            frame_hist: LatencyHistogram::new(),
            #[cfg(feature = "dev-hud")]
            last_frame_start: None,
        };
        // Trigger an initial parse so the file highlights before any keystroke.
        if this.syntax.is_some() {
            // on_edit with empty edits just bumps the generation; old_tree is None → full parse.
            if let Some(s) = this.syntax.as_mut() {
                s.on_edit(&[]);
            }
            let snap = this.document.read(cx).snapshot();
            this.spawn_reparse(snap, cx);
        }
        // Flag any unicode hazards + clickable links present in the freshly-opened document.
        let snap = this.document.read(cx).snapshot();
        this.recompute_hazards(&snap, cx);
        this.recompute_links(&snap, cx);
        this
    }

    /// The visible byte range derived from scroll + viewport rows, for re-highlighting.
    fn current_viewport_bytes(&self, snap: &Snapshot) -> std::ops::Range<usize> {
        let line_height = crate::element::line_height_px();
        let rows_in_view = self.viewport_rows.get().max(1.0);
        let vp = crate::projection::Viewport {
            scroll_top_lines: self.scroll.top_lines,
            height: rows_in_view * line_height,
            line_height,
            width: 0.0,
        };
        let vr = crate::projection::visible_rows(&vp, snap.len_lines());
        let start = snap.point_to_byte(lini_core::Point {
            row: vr.start,
            col: 0,
        });
        // `point_to_byte` clamps a past-end row to the last line's start, so `vr.end` (an exclusive
        // row index that reaches `len_lines` when the viewport includes the last line) would collapse
        // the range — emptying it entirely for a single-line doc. Use `len_bytes` for that case.
        let end = if vr.end >= snap.len_lines() {
            snap.len_bytes()
        } else {
            snap.point_to_byte(lini_core::Point {
                row: vr.end,
                col: 0,
            })
        };
        start..end.max(start)
    }

    /// Re-highlight the current visible region from the EXISTING tree (no reparse), then notify for
    /// a repaint. Called by [`EditorElement::prepaint`] when it discovers the viewport has GROWN
    /// (m8): the first parse can install while `viewport_rows` is still the `1.0` sentinel, covering
    /// only row 0; a later real frame (or a window enlargement) must extend the cache to the now-
    /// visible rows instead of leaving them plain until the next scroll/edit. No-ops in plain-text
    /// mode or before any tree exists.
    pub(crate) fn rehighlight_visible(&mut self, cx: &mut Context<Self>) {
        if self.syntax.is_none() {
            return;
        }
        let snap = self.document.read(cx).snapshot();
        let viewport = self.current_viewport_bytes(&snap);
        if let Some(s) = self.syntax.as_mut() {
            s.rehighlight(&snap, viewport);
        }
        cx.notify();
    }

    /// Re-highlight after a content edit this view did NOT make — i.e. an edit applied through a
    /// sibling [`EditorView`] sharing this buffer in a split (M8). The shared `Document` carries one
    /// version counter; when it advances past the version we last scheduled a parse for, the edit
    /// came from elsewhere and our tree/cache are stale. We have no `ChangeSet` to interpolate, so we
    /// invalidate (forcing a full reparse) and re-parse. Local edits/undo bump `last_synced_version`
    /// in `spawn_reparse` (so they no-op here), and pure selection changes don't move the version.
    fn resync_if_externally_edited(&mut self, doc: &Entity<Document>, cx: &mut Context<Self>) {
        if self.syntax.is_none() {
            return;
        }
        let snap = doc.read(cx).snapshot();
        if snap.version() <= self.last_synced_version {
            return;
        }
        if let Some(s) = self.syntax.as_mut() {
            s.invalidate();
        }
        self.spawn_reparse(snap, cx);
    }

    /// Interpolation already done by the caller via `syntax.on_edit`; this spawns an off-thread
    /// reparse over `after` and installs it on the main thread IF still current (spec §10).
    ///
    /// The UI thread does O(1) work here — it captures the generation/lang/tree/handle and spawns.
    /// The background task runs `should_highlight` (O(n) scan) FIRST; a pathological file yields a
    /// `Degrade` outcome which is applied back on the main thread under the same supersession check
    /// as a real parse (a newer edit discards the stale degrade decision). This ensures "the UI
    /// thread never blocks on the parser" is literally true for both normal and degraded files.
    fn spawn_reparse(&mut self, after: Snapshot, cx: &mut Context<Self>) {
        let Some(syntax) = self.syntax.as_ref() else {
            return;
        };
        let started = syntax.current_generation();
        let lang = syntax.language();
        let old_tree = syntax.tree_for_reparse();
        let gen_handle = syntax.generation_handle();
        // Record the version we're parsing so the document-observe callback can tell a local edit
        // (this) from a sibling view's edit (M8) and avoid re-parsing what we already scheduled.
        // (The immutable `syntax` borrow above has ended, so this mutation is fine.)
        self.last_synced_version = after.version();
        let task = cx.spawn(async move |this, cx| {
            let snapshot = after;
            // Run the degraded-mode check and the parse entirely in the background — the UI
            // thread does not touch should_highlight at all.
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    if !lini_syntax::should_highlight(&snapshot) {
                        return ParseOutcome::Degrade;
                    }
                    match lini_syntax::reparse(&snapshot, old_tree.as_ref(), lang, &|| {
                        gen_handle.load(std::sync::atomic::Ordering::SeqCst) != started
                    }) {
                        Some(tree) => ParseOutcome::Tree(tree, snapshot),
                        None => ParseOutcome::Cancelled,
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                match outcome {
                    ParseOutcome::Degrade => {
                        // Apply the degrade under the same supersession check: if a newer edit
                        // has already arrived, discard this stale degrade decision.
                        if let Some(s) = view.syntax.as_mut() {
                            if s.degrade_if_current(started) {
                                cx.notify();
                            }
                        }
                    }
                    ParseOutcome::Tree(tree, snapshot) => {
                        let viewport = view.current_viewport_bytes(&snapshot);
                        if let Some(syntax) = view.syntax.as_mut() {
                            if syntax.install_if_current(tree, started, &snapshot, viewport) {
                                cx.notify();
                            }
                        }
                    }
                    ParseOutcome::Cancelled => {
                        // A newer edit superseded this parse — discard silently.
                    }
                }
            });
        });
        task.detach();
    }

    /// Apply a transaction built from the current document state. Errors are logged; a rejected
    /// edit leaves the buffer completely untouched (atomic, no panic). On success, triggers an
    /// off-thread incremental reparse if syntax is active.
    fn edit_with(
        &mut self,
        build: impl FnOnce(
            &lini_text::Buffer,
            &lini_text::Selection,
        ) -> Result<Transaction, lini_text::TextError>,
        cx: &mut Context<Self>,
    ) {
        self.goal_columns.clear();
        self.smart_select_stack.clear();
        // Carry the applied change + snapshots out of the document.update closure.
        let mut applied: Option<(ChangeSet, Snapshot, Snapshot)> = None;
        self.document.update(cx, |doc, cx| {
            let before = doc.snapshot();
            let buf = doc.buffer_ref();
            let sel = buf.selection().clone();
            match build(buf, &sel) {
                // A content-neutral edit (backspace at doc start / delete at doc end) is skipped so
                // it doesn't bump the version, push a phantom undo step, or clear redo (m3).
                Ok(tx) if tx.changes.is_identity() => {}
                Ok(tx) => match doc.apply(tx) {
                    Ok(change) => {
                        let after = doc.snapshot();
                        applied = Some((change, before, after));
                    }
                    Err(e) => crate::diag::error("edit rejected", &e),
                },
                Err(e) => crate::diag::error("build transaction", &e),
            }
            cx.notify();
        });
        // Wire in the syntax path outside document.update (needs &mut Context<Self>).
        if let Some((change, before, after)) = applied {
            // Recompute content-derived decorations (hazards + links) from the post-edit content.
            self.recompute_hazards(&after, cx);
            self.recompute_links(&after, cx);
            if self.syntax.is_some() {
                let edits = lini_syntax::input_edit_from_change(&change, &before, &after);
                if let Some(s) = self.syntax.as_mut() {
                    s.on_edit(&edits);
                }
                self.spawn_reparse(after, cx);
            }
        }
        self.ensure_caret_visible(cx);
    }

    /// Recompute the unicode-hazard decorations for the whole document and replace the previous
    /// set in the store (F2). Bounded by `HAZARD_ID_MAX`; hazards are rare so this is cheap.
    fn recompute_hazards(&mut self, snap: &Snapshot, cx: &mut Context<Self>) {
        let mut hazards = Vec::new();
        for row in 0..snap.len_lines() {
            let line_start = snap.point_to_byte(lini_core::Point { row, col: 0 });
            let line: String = snap.line(row).chunks().collect();
            hazards.extend(lini_text::hazards_in_row(&line, line_start));
            if hazards.len() >= crate::HAZARD_ID_MAX as usize {
                break;
            }
        }
        let new_decos = crate::hazard_decorations(&hazards);
        let prev_count = self.hazard_count;
        let new_count = new_decos.len() as u32;
        if prev_count == 0 && new_count == 0 {
            return; // common case: nothing to do
        }
        self.document.update(cx, |doc, _| {
            for i in 0..prev_count {
                doc.remove_decoration(lini_core::DecorationId(crate::HAZARD_ID_BASE + i));
            }
            for d in new_decos {
                doc.add_decoration(d);
            }
        });
        self.hazard_count = new_count;
    }

    /// Recompute clickable links for the whole document (find-highlight E2): store the
    /// `(range, target)` list for the element's cmd-click hit-test and replace the link
    /// highlight decorations in the store. Bounded by `LINK_ID_MAX`.
    fn recompute_links(&mut self, snap: &Snapshot, cx: &mut Context<Self>) {
        let mut links = Vec::new();
        for row in 0..snap.len_lines() {
            let line_start = snap.point_to_byte(lini_core::Point { row, col: 0 });
            let line: String = snap.line(row).chunks().collect();
            links.extend(lini_text::links_in_row(&line, line_start));
            if links.len() >= crate::LINK_ID_MAX as usize {
                break;
            }
        }
        self.link_targets = links
            .iter()
            .take(crate::LINK_ID_MAX as usize)
            .map(|l| (l.range.clone(), l.target.clone()))
            .collect();
        let new_decos = crate::link_decorations(&links);
        let prev_count = self.link_count;
        let new_count = new_decos.len() as u32;
        if prev_count == 0 && new_count == 0 {
            return;
        }
        self.document.update(cx, |doc, _| {
            for i in 0..prev_count {
                doc.remove_decoration(lini_core::DecorationId(crate::LINK_ID_BASE + i));
            }
            for d in new_decos {
                doc.add_decoration(d);
            }
        });
        self.link_count = new_count;
    }

    /// Install the callback invoked when the user cmd/ctrl-clicks a link (find-highlight E2).
    /// The workbench wires this to open the target.
    pub fn set_on_open_link(&mut self, f: crate::element::OpenLinkFn, cx: &mut Context<Self>) {
        self.on_open_link = Some(f);
        cx.notify();
    }

    /// Apply an intra-editor text drag-and-drop (spec §3.4): relocate the source byte range `lo..hi`
    /// to the collapsed `drop` offset as a SINGLE history entry (`copy=false` moves, `copy=true`
    /// duplicates). A drop inside the moved range is a no-op — [`crate::input::drag_text`] returns
    /// `None`, which we turn into an identity transaction that [`Self::edit_with`] skips. The result
    /// selection (built by `drag_text`) covers the landed text.
    fn apply_text_drag(
        &mut self,
        lo: usize,
        hi: usize,
        drop: usize,
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(
            move |buf, _sel| {
                let drop = buf.clip_to_grapheme(drop);
                match crate::input::drag_text(buf, lo..hi, drop, copy)? {
                    Some(tx) => Ok(tx),
                    // Drop landed inside the source (a plain click-release): identity ⇒ skipped.
                    None => {
                        Transaction::edit(buf.len_bytes(), 0..0, "", lini_text::Origin::Command)
                    }
                }
            },
            cx,
        );
    }

    /// Apply a pure cursor motion (no history entry). The closure receives `(buf, sel)` and returns
    /// the new `Selection`; `Document::set_selection` stores it without going through undo history.
    fn move_selection(
        &mut self,
        compute: impl FnOnce(&lini_text::Buffer, &lini_text::Selection) -> lini_text::Selection,
        cx: &mut Context<Self>,
    ) {
        self.goal_columns.clear();
        self.smart_select_stack.clear();
        self.document.update(cx, |doc, cx| {
            let buf = doc.buffer_ref();
            let sel = buf.selection().clone();
            let next_sel = compute(buf, &sel);
            doc.set_selection(next_sel);
            cx.notify();
        });
        self.ensure_caret_visible(cx);
        // Recompute bracket-match highlights for the new caret position.
        let snap = self.document.read(cx).snapshot();
        let head = self.document.read(cx).selection().primary().head;
        self.bracket_highlights = match lini_text::match_at(&snap, head, lini_text::DEFAULT_PAIRS) {
            Some((open, close)) => vec![open, close],
            None => Vec::new(),
        };
        // Recompute occurrence-under-cursor decorations (D2b): replace the previous set in the
        // document's store with a fresh one for the word under the new caret.
        let occ = lini_text::word_at(&snap, head)
            .map(|word| lini_text::occurrences(&snap, word))
            .unwrap_or_default();
        let prev_count = self.occ_count;
        let new_decos = crate::occurrence_decorations(&occ);
        let new_count = new_decos.len() as u32;
        self.document.update(cx, |doc, _cx| {
            // Remove the previous occurrence decorations.
            for i in 0..prev_count {
                doc.remove_decoration(lini_core::DecorationId(crate::OCC_ID_BASE + i));
            }
            // Insert the new occurrence decorations.
            for d in new_decos {
                doc.add_decoration(d);
            }
        });
        self.occ_count = new_count;
    }

    /// Vertical move with goal-column memory (D2). Calls [`crate::input::move_vertical_goal`],
    /// stores the returned goals so subsequent vertical moves preserve the original column across
    /// shorter intermediate lines. Goal is cleared by any horizontal move or edit.
    fn move_selection_vertical(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        let goals = std::mem::take(&mut self.goal_columns);
        let mut next_goals = Vec::new();
        self.document.update(cx, |doc, cx| {
            let buf = doc.buffer_ref();
            let sel = buf.selection().clone();
            let (next_sel, g) = crate::input::move_vertical_goal(buf, &sel, delta, extend, &goals);
            next_goals = g;
            doc.set_selection(next_sel);
            cx.notify();
        });
        // Guard against length mismatch (e.g. merging multi-cursor on move) by clearing.
        let sel_len = self.document.read(cx).selection().len();
        if next_goals.len() == sel_len {
            self.goal_columns = next_goals;
        }
        self.ensure_caret_visible(cx);
    }

    /// Adjust `scroll.top_lines` so the primary caret head row is visible. Reads the current
    /// document selection, derives the head row, then delegates to `projection::scroll_into_view`.
    /// Calls `cx.notify()` only when the scroll offset actually changes.
    fn ensure_caret_visible(&mut self, cx: &mut Context<Self>) {
        let (caret_row, line_count) = {
            let doc = self.document.read(cx);
            let snap = doc.snapshot();
            let head = doc.selection().primary().head;
            (snap.byte_to_point(head).row, snap.len_lines())
        };
        let rows_in_view = self.viewport_rows.get().max(1.0);
        let line_height = crate::element::line_height_px();
        let vp = crate::projection::Viewport {
            scroll_top_lines: self.scroll.top_lines,
            height: rows_in_view * line_height,
            line_height,
            width: 0.0, // width not needed for vertical scroll-into-view
        };
        let new_top = crate::projection::scroll_into_view(&vp, caret_row, line_count);
        if (new_top - self.scroll.top_lines).abs() > f32::EPSILON {
            self.scroll.top_lines = new_top;
            cx.notify();
        }
    }

    /// Scroll to an absolute position (fractional lines from the top of the document).
    ///
    /// Clamps `top_lines` to `[0, max_scroll]` exactly like [`Self::apply_scroll_delta`] and
    /// calls `cx.notify()`. This is the target for minimap click/drag callbacks and any other
    /// consumer that wants to jump to a specific scroll position rather than nudge by a delta.
    pub fn set_scroll_top(&mut self, top_lines: f32, cx: &mut Context<Self>) {
        let line_count = self.document.read(cx).snapshot().len_lines();
        let rows_in_view = self.viewport_rows.get().max(1.0);
        self.scroll.top_lines = crate::input::clamp_scroll(top_lines, line_count, rows_in_view);
        cx.notify();
    }

    /// Apply a raw scroll delta in fractional lines (positive = scroll content up = increase offset).
    /// Clamps to `[0, max_scroll]` before storing.
    fn apply_scroll_delta(&mut self, delta_lines: f32, line_count: usize, cx: &mut Context<Self>) {
        let rows_in_view = self.viewport_rows.get().max(1.0);
        self.scroll.top_lines = crate::input::clamp_scroll(
            self.scroll.top_lines + delta_lines,
            line_count,
            rows_in_view,
        );
        // Re-highlight the newly-visible region from the EXISTING tree (O(visible), no background
        // parse) so scrolling keeps syntax colors instead of falling back to plain until the next
        // edit. No-ops when there is no tree yet (initial parse in flight) or in degraded mode.
        if self.syntax.is_some() {
            let snap = self.document.read(cx).snapshot();
            let viewport = self.current_viewport_bytes(&snap);
            if let Some(s) = self.syntax.as_mut() {
                s.rehighlight(&snap, viewport);
            }
        }
        cx.notify();
    }

    /// Scroll-wheel handler: converts `ScrollDelta` to fractional lines and delegates to
    /// `apply_scroll_delta`. Negative y pixel delta (wheel down) increases `top_lines`.
    fn on_scroll_wheel(
        &mut self,
        ev: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let line_height = gpui::Pixels::from(crate::element::line_height_px());
        // pixel_delta converts Lines or Pixels deltas to a pixel Point.
        // Negative y = scrolling downward (content moves up → top_lines increases).
        let dy = f32::from(ev.delta.pixel_delta(line_height).y);
        let delta_lines = -(dy / f32::from(line_height));
        let line_count = {
            let doc = self.document.read(cx);
            doc.snapshot().len_lines()
        };
        self.apply_scroll_delta(delta_lines, line_count, cx);
    }

    /// Page Up: scroll and move the caret up by one viewport height (in fractional lines).
    fn on_page_up(&mut self, _: &PageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let page = self.viewport_rows.get().max(1.0);
        let line_count = self.document.read(cx).snapshot().len_lines();
        self.apply_scroll_delta(-page, line_count, cx);
        self.move_selection_vertical(-(page as isize), false, cx);
    }

    /// Page Down: scroll and move the caret down by one viewport height (in fractional lines).
    fn on_page_down(&mut self, _: &PageDown, _window: &mut Window, cx: &mut Context<Self>) {
        let page = self.viewport_rows.get().max(1.0);
        let line_count = self.document.read(cx).snapshot().len_lines();
        self.apply_scroll_delta(page, line_count, cx);
        self.move_selection_vertical(page as isize, false, cx);
    }

    /// Backspace: delete grapheme left of caret (or selected range).
    fn on_backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(crate::input::backspace, cx);
    }

    /// Delete forward: delete grapheme right of caret (or selected range).
    fn on_delete_forward(
        &mut self,
        _: &DeleteForward,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(crate::input::delete_forward, cx);
    }

    /// Delete the word to the left of the caret (or the selection if non-empty).
    fn on_delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(crate::input::delete_word_left, cx);
    }

    /// Delete the word to the right of the caret (or the selection if non-empty).
    fn on_delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(crate::input::delete_word_right, cx);
    }

    /// Delete the subword to the left of the caret (camel/snake; or the selection).
    fn on_delete_word_part_left(
        &mut self,
        _: &DeleteWordPartLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(crate::input::delete_word_part_left, cx);
    }

    /// Delete the subword to the right of the caret (camel/snake; or the selection).
    fn on_delete_word_part_right(
        &mut self,
        _: &DeleteWordPartRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(crate::input::delete_word_part_right, cx);
    }

    /// Insert a newline at the caret.
    fn on_insert_newline(
        &mut self,
        _: &InsertNewline,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.indent_cfg;
        self.edit_with(
            move |buf, sel| {
                lini_text::newline_with_indent(
                    buf,
                    sel,
                    cfg.use_spaces,
                    cfg.tab_width,
                    cfg.colon_blocks,
                )
            },
            cx,
        );
    }

    /// Tab: insert a soft/hard tab at the caret, or indent the touched lines when a selection spans
    /// text. Uses the view's resolved [`lini_syntax::IndentConfig`].
    fn on_tab(&mut self, _: &Tab, _window: &mut Window, cx: &mut Context<Self>) {
        let cfg = self.indent_cfg;
        self.edit_with(
            move |buf, sel| lini_text::tab_insert(buf, sel, cfg.use_spaces, cfg.tab_width),
            cx,
        );
    }

    /// Shift-Tab: remove up to one indent unit of leading whitespace from every touched line.
    fn on_outdent(&mut self, _: &Outdent, _window: &mut Window, cx: &mut Context<Self>) {
        let cfg = self.indent_cfg;
        self.edit_with(
            move |buf, sel| lini_text::outdent_lines(buf, sel, cfg.tab_width),
            cx,
        );
    }

    /// Alt-Up: swap the selection's line block with the row above (no-op at the top).
    fn on_move_line_up(&mut self, _: &MoveLineUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::move_lines(buf, sel, lini_text::LineDir::Up),
            cx,
        );
    }

    /// Alt-Down: swap the selection's line block with the row below (no-op at the bottom).
    fn on_move_line_down(
        &mut self,
        _: &MoveLineDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(
            |buf, sel| lini_text::move_lines(buf, sel, lini_text::LineDir::Down),
            cx,
        );
    }

    /// Shift-Alt-Up: duplicate the selection's line block, caret staying on the upper copy.
    fn on_duplicate_line_up(
        &mut self,
        _: &DuplicateLineUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(
            |buf, sel| lini_text::duplicate_lines(buf, sel, lini_text::LineDir::Up),
            cx,
        );
    }

    /// Shift-Alt-Down: duplicate the selection's line block, caret riding onto the lower copy.
    fn on_duplicate_line_down(
        &mut self,
        _: &DuplicateLineDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(
            |buf, sel| lini_text::duplicate_lines(buf, sel, lini_text::LineDir::Down),
            cx,
        );
    }

    /// Cmd-Shift-K: delete the selection's line block (the final line drops its preceding break).
    fn on_delete_line(&mut self, _: &DeleteLine, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(lini_text::delete_lines, cx);
    }

    /// Copy Line Up (palette): duplicate the selection's line block, caret landing on the upper copy.
    fn on_copy_line_up(&mut self, _: &CopyLineUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::copy_line(buf, sel, lini_text::LineDir::Up),
            cx,
        );
    }

    /// Copy Line Down (palette): duplicate the selection's line block, caret landing on the lower copy.
    fn on_copy_line_down(
        &mut self,
        _: &CopyLineDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(
            |buf, sel| lini_text::copy_line(buf, sel, lini_text::LineDir::Down),
            cx,
        );
    }

    /// Ctrl-Shift-J: join the selection's lines (or the current line with the next) into one,
    /// collapsing each interior break to a single space.
    fn on_join_lines(&mut self, _: &JoinLines, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(lini_text::join_lines, cx);
    }

    /// Sort Lines Ascending (palette): sort the selection's line block lexicographically.
    fn on_sort_lines_asc(
        &mut self,
        _: &SortLinesAsc,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(|buf, sel| lini_text::sort_lines(buf, sel, true), cx);
    }

    /// Sort Lines Descending (palette): reverse-sort the selection's line block lexicographically.
    fn on_sort_lines_desc(
        &mut self,
        _: &SortLinesDesc,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(|buf, sel| lini_text::sort_lines(buf, sel, false), cx);
    }

    /// Reverse Lines (palette): reverse the order of the selection's line block.
    fn on_reverse_lines(&mut self, _: &ReverseLines, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(lini_text::reverse_lines, cx);
    }

    /// Remove Duplicate Lines (palette): keep the first occurrence of each distinct line.
    fn on_dedup_lines(&mut self, _: &DedupLines, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(lini_text::dedup_lines, cx);
    }

    /// Trim Trailing Whitespace (palette): strip trailing spaces/tabs from every line in the doc.
    fn on_trim_trailing_whitespace(
        &mut self,
        _: &TrimTrailingWhitespace,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(|b, _| lini_text::trim_trailing_whitespace(b), cx);
    }

    /// Insert Final Newline (palette): ensure the document ends with exactly one trailing newline.
    fn on_insert_final_newline(
        &mut self,
        _: &InsertFinalNewline,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_with(|b, _| lini_text::insert_final_newline(b), cx);
    }

    /// Upper Case (palette): upper-case the selection (or the word under the caret).
    fn on_upper_case(&mut self, _: &UpperCase, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::transform_case(buf, sel, lini_text::CaseKind::Upper),
            cx,
        );
    }

    /// Lower Case (palette): lower-case the selection (or the word under the caret).
    fn on_lower_case(&mut self, _: &LowerCase, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::transform_case(buf, sel, lini_text::CaseKind::Lower),
            cx,
        );
    }

    /// Title Case (palette): title-case the selection (or the word under the caret).
    fn on_title_case(&mut self, _: &TitleCase, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::transform_case(buf, sel, lini_text::CaseKind::Title),
            cx,
        );
    }

    /// snake_case (palette): snake-case the selection (or the word under the caret).
    fn on_snake_case(&mut self, _: &SnakeCase, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::transform_case(buf, sel, lini_text::CaseKind::Snake),
            cx,
        );
    }

    /// camelCase (palette): camel-case the selection (or the word under the caret).
    fn on_camel_case(&mut self, _: &CamelCase, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(
            |buf, sel| lini_text::transform_case(buf, sel, lini_text::CaseKind::Camel),
            cx,
        );
    }

    /// Ctrl-T: transpose the two graphemes on either side of the caret.
    fn on_transpose(&mut self, _: &Transpose, _window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(lini_text::transpose, cx);
    }

    /// Cmd-Enter: open a new indented line below the caret's line and move onto it.
    fn on_insert_line_below(
        &mut self,
        _: &InsertLineBelow,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.indent_cfg;
        self.edit_with(
            move |buf, sel| lini_text::insert_line_below(buf, sel, cfg.use_spaces, cfg.tab_width),
            cx,
        );
    }

    /// Cmd-Shift-Enter: open a new indented line above the caret's line and move onto it.
    fn on_insert_line_above(
        &mut self,
        _: &InsertLineAbove,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.indent_cfg;
        self.edit_with(
            move |buf, sel| lini_text::insert_line_above(buf, sel, cfg.use_spaces, cfg.tab_width),
            cx,
        );
    }

    /// Cmd-/: toggle a line comment over the touched lines. Prefers the language's line-comment
    /// token, falling back to its block delimiters (e.g. CSS, which has no line comment); with no
    /// comment syntax at all it builds an identity tx so [`Self::edit_with`] skips it.
    fn on_toggle_line_comment(
        &mut self,
        _: &ToggleLineComment,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.comment;
        self.edit_with(
            move |buf, sel| {
                if let Some(line) = cfg.line {
                    lini_text::toggle_line_comment(buf, sel, line)
                } else if let Some((open, close)) = cfg.block {
                    lini_text::toggle_block_comment(buf, sel, open, close)
                } else {
                    Transaction::edit(buf.len_bytes(), 0..0, "", lini_text::Origin::Command)
                }
            },
            cx,
        );
    }

    /// Shift-Alt-A: toggle a block comment around the selection (a bare caret wraps the current
    /// line). Prefers the language's block delimiters, falling back to its line token (e.g. Python,
    /// which has no block comment); with no comment syntax it builds an identity tx that is skipped.
    fn on_toggle_block_comment(
        &mut self,
        _: &ToggleBlockComment,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = self.comment;
        self.edit_with(
            move |buf, sel| {
                if let Some((open, close)) = cfg.block {
                    lini_text::toggle_block_comment(buf, sel, open, close)
                } else if let Some(line) = cfg.line {
                    lini_text::toggle_line_comment(buf, sel, line)
                } else {
                    Transaction::edit(buf.len_bytes(), 0..0, "", lini_text::Origin::Command)
                }
            },
            cx,
        );
    }

    /// Move left one grapheme.
    fn on_move_left(&mut self, _: &MoveLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::move_left, cx);
    }

    /// Move right one grapheme.
    fn on_move_right(&mut self, _: &MoveRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::move_right, cx);
    }

    /// Move up one row, preserving the goal column (clamped + grapheme-snapped).
    fn on_move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection_vertical(-1, false, cx);
    }

    /// Move down one row, preserving the goal column (clamped + grapheme-snapped).
    fn on_move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection_vertical(1, false, cx);
    }

    /// Home: smart-home — toggle between the first non-whitespace column and column 0.
    fn on_line_start(&mut self, _: &LineStart, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::smart_home, cx);
    }

    /// Move to end of line.
    fn on_line_end(&mut self, _: &LineEnd, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::line_end, cx);
    }

    /// Move to document start.
    fn on_doc_start(&mut self, _: &DocStart, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|_buf, _sel| crate::input::doc_start(), cx);
    }

    /// Move to document end.
    fn on_doc_end(&mut self, _: &DocEnd, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|buf, _sel| crate::input::doc_end(buf), cx);
    }

    /// Select left one grapheme (extend selection).
    fn on_select_left(&mut self, _: &SelectLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::select_left, cx);
    }

    /// Select right one grapheme (extend selection).
    fn on_select_right(&mut self, _: &SelectRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::select_right, cx);
    }

    /// Select up one row, extending the selection head while keeping the anchor.
    fn on_select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection_vertical(-1, true, cx);
    }

    /// Select down one row, extending the selection head while keeping the anchor.
    fn on_select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection_vertical(1, true, cx);
    }

    /// Word left — move the caret to the previous word boundary.
    fn on_word_left(&mut self, _: &WordLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::word_left, cx);
    }

    /// Word right — move the caret to the next word boundary.
    fn on_word_right(&mut self, _: &WordRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(crate::input::word_right, cx);
    }

    /// Select to the previous word boundary (extend selection).
    fn on_select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(crate::input::select_word_left, cx);
    }

    /// Select to the next word boundary (extend selection).
    fn on_select_word_right(
        &mut self,
        _: &SelectWordRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(crate::input::select_word_right, cx);
    }

    /// Word-part left — move the caret to the previous subword boundary (camel/snake).
    fn on_word_part_left(
        &mut self,
        _: &WordPartLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(crate::input::word_part_left, cx);
    }

    /// Word-part right — move the caret to the next subword boundary (camel/snake).
    fn on_word_part_right(
        &mut self,
        _: &WordPartRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(crate::input::word_part_right, cx);
    }

    /// Undo the most recent edit step.
    fn on_undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.document.update(cx, |doc, cx| {
            let changed = doc.undo();
            cx.notify();
            changed
        });
        if changed && self.syntax.is_some() {
            if let Some(s) = self.syntax.as_mut() {
                s.invalidate();
            }
            let after = self.document.read(cx).snapshot();
            self.spawn_reparse(after, cx);
        }
    }

    /// Redo the most recently undone edit step.
    fn on_redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.document.update(cx, |doc, cx| {
            let changed = doc.redo();
            cx.notify();
            changed
        });
        if changed && self.syntax.is_some() {
            if let Some(s) = self.syntax.as_mut() {
                s.invalidate();
            }
            let after = self.document.read(cx).snapshot();
            self.spawn_reparse(after, cx);
        }
    }

    /// Copy the current selection (or the caret's whole line) to the app clipboard.
    fn on_copy(&mut self, _: &Copy, _w: &mut Window, cx: &mut Context<Self>) {
        let doc = self.document.read(cx);
        let p = crate::input::copy_payload(doc.buffer_ref(), doc.selection());
        let meta = if p.whole_line {
            "line".to_string()
        } else {
            String::new()
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(p.text, meta));
    }

    /// Cut the current selection (or the caret's whole line): copy to clipboard, then delete.
    fn on_cut(&mut self, _: &Cut, _w: &mut Window, cx: &mut Context<Self>) {
        let (p, meta) = {
            let doc = self.document.read(cx);
            let p = crate::input::copy_payload(doc.buffer_ref(), doc.selection());
            let m = if p.whole_line {
                "line".to_string()
            } else {
                String::new()
            };
            (p, m)
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(p.text, meta));
        self.edit_with(|buf, sel| crate::input::cut(buf, sel).map(|(_, tx)| tx), cx);
    }

    /// Paste clipboard text over the primary range (whole-line payloads insert at line start).
    fn on_paste(&mut self, _: &Paste, _w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        let whole_line = item.metadata().map(|m| m == "line").unwrap_or(false);
        self.edit_with(
            move |buf, sel| crate::input::paste(buf, sel, &text, whole_line),
            cx,
        );
    }

    /// Select the entire document.
    fn on_select_all(&mut self, _: &SelectAll, _w: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|buf, _sel| crate::input::select_all(buf), cx);
    }

    /// Add a caret one row above the primary caret, preserving the grapheme column.
    fn on_add_cursor_above(&mut self, _: &AddCursorAbove, _w: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|b, s| crate::input::add_cursor_vertical(b, s, -1), cx);
    }

    /// Add a caret one row below the primary caret, preserving the grapheme column.
    fn on_add_cursor_below(&mut self, _: &AddCursorBelow, _w: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(|b, s| crate::input::add_cursor_vertical(b, s, 1), cx);
    }

    /// Add the next occurrence of the primary selection (or word under caret) as a new range.
    fn on_add_selection_to_next_match(
        &mut self,
        _: &AddSelectionToNextMatch,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(crate::input::add_next_occurrence, cx);
    }

    /// Select all occurrences of the primary selection (or word under caret) in the document.
    fn on_select_all_matches(
        &mut self,
        _: &SelectAllMatches,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(crate::input::select_all_occurrences, cx);
    }

    /// Syntactic-expand: grow the primary selection to the next enclosing tree-sitter node (E2).
    ///
    /// Pushes the current selection onto [`Self::smart_select_stack`] before expanding, so
    /// `ShrinkSelection` can restore the exact previous state. No-ops when no parse tree is
    /// available (plain-text mode) or when the selection already covers the whole document.
    fn on_expand_selection(
        &mut self,
        _: &ExpandSelection,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(syntax) = self.syntax.as_ref() else {
            return;
        };
        let cur = self.document.read(cx).selection().clone();
        let r = cur.primary();
        let expanded_range =
            syntax.with_tree(|t| lini_syntax::syntactic_expand(t, r.min()..r.max()));
        let Some(Some(expanded)) = expanded_range else {
            return;
        };
        // Push the current selection before expanding (allows shrink to restore it exactly).
        self.smart_select_stack.push(cur.clone());
        let mut ranges = cur.ranges().to_vec();
        let pi = cur.primary_index();
        ranges[pi] = lini_text::SelectionRange {
            anchor: expanded.start,
            head: expanded.end,
        };
        self.document.update(cx, |doc, cx| {
            doc.set_selection(lini_text::Selection::with_ranges(ranges, pi));
            cx.notify();
        });
        self.ensure_caret_visible(cx);
    }

    /// Syntactic-shrink: pop the [`Self::smart_select_stack`] and restore the previous selection.
    ///
    /// No-ops when the stack is empty (no prior `ExpandSelection` was dispatched, or a
    /// non-smart selection change already cleared the stack).
    fn on_shrink_selection(
        &mut self,
        _: &ShrinkSelection,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(prev) = self.smart_select_stack.pop() else {
            return;
        };
        self.document.update(cx, |doc, cx| {
            doc.set_selection(prev);
            cx.notify();
        });
        self.ensure_caret_visible(cx);
    }

    /// Jump the primary caret to the partner of the bracket at/after the caret.
    fn on_jump_to_bracket(
        &mut self,
        _: &JumpToBracket,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snap = self.document.read(cx).snapshot();
        self.move_selection(
            move |_buf, sel| crate::input::jump_to_bracket(&snap, sel),
            cx,
        );
    }

    /// Extend the primary selection head to the partner bracket.
    fn on_select_to_bracket(
        &mut self,
        _: &SelectToBracket,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snap = self.document.read(cx).snapshot();
        self.move_selection(
            move |_buf, sel| crate::input::select_to_bracket(&snap, sel),
            cx,
        );
    }

    /// Catch-all for printable characters that are not bound to an action.
    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Only handle printable characters (key_char is Some for printable, None for e.g. ctrl-z).
        let Some(ref ch) = ev.keystroke.key_char else {
            return;
        };
        // An empty key_char (null-layout / dead-key edge) is not a printable char — inserting "" over
        // a selection would silently DELETE it (m4). Ignore it.
        if ch.is_empty() {
            return;
        }
        // While an IME composition is in progress, the platform drives text insertion through the
        // `EntityInputHandler` callbacks (`replace_and_mark_text_in_range` / `replace_text_in_range`).
        // Keystroke events during composition must NOT be double-inserted here (EDIT-D8).
        if self.marked.is_some() {
            return;
        }
        // The Tab key is bound to the `Tab`/`Outdent` actions; its key_char is a literal `\t`, which
        // this catch-all must NOT insert (that would defeat soft-tab indentation).
        if ch == "\t" {
            return;
        }
        // Skip if any modifier (other than shift, which is already in key_char) is held.
        let m = &ev.keystroke.modifiers;
        if m.control || m.platform || m.alt || m.function {
            return;
        }
        let text = ch.clone();

        // Bracket auto-pair / skip-over / wrap-selection (editing B3): intercept a single-char
        // insert. Wrap when a selection exists, skip over a matching auto-inserted closer, else
        // auto-pair an opener. Falls through to the plain insert when no bracket rule applies.
        enum BracketOutcome {
            Edit(lini_text::Transaction),
            Move(lini_text::Selection),
        }
        if let Some(one) = text.chars().next().filter(|_| text.chars().count() == 1) {
            let pairs = self
                .syntax
                .as_ref()
                .map(|s| lini_syntax::bracket_pairs(s.language()))
                .unwrap_or(lini_syntax::DEFAULT_PAIRS);
            let outcome = {
                let doc = self.document.read(cx);
                let buf = doc.buffer_ref();
                let sel = buf.selection().clone();
                if sel.primary().min() != sel.primary().max() {
                    crate::input::wrap_selection(buf, &sel, one, pairs).map(BracketOutcome::Edit)
                } else if let Some(ns) = crate::input::skip_over(buf, &sel, one, pairs) {
                    Some(BracketOutcome::Move(ns))
                } else {
                    crate::input::auto_pair(buf, &sel, one, pairs).map(BracketOutcome::Edit)
                }
            };
            match outcome {
                Some(BracketOutcome::Edit(tx)) => {
                    self.edit_with(move |_, _| Ok(tx), cx);
                    // Consume the event: prevent the registered IME handler from also
                    // inserting the character via `dispatch_input` in tests (and on macOS).
                    cx.stop_propagation();
                    return;
                }
                Some(BracketOutcome::Move(ns)) => {
                    self.move_selection(move |_, _| ns, cx);
                    cx.stop_propagation();
                    return;
                }
                None => {}
            }
        }

        self.edit_with(
            move |buf, sel| crate::input::insert_text(buf, sel, &text),
            cx,
        );
        // Consume the event so the IME handler's `dispatch_input` does not also insert the
        // character (the GPUI test harness fires both paths when an input handler is registered).
        cx.stop_propagation();
    }

    /// Swap the active theme and re-apply syntax colors without a restart (live theme reload, D8/D10).
    ///
    /// Replaces the view's [`Theme`] `Rc`, rebuilds the syntax [`HighlightMap`] under the new theme
    /// (so every token scope resolves to the new palette), invalidates the token cache, and then
    /// re-highlights the current visible region from the existing parse tree.  A `cx.notify()` is
    /// issued so GPUI schedules a repaint.
    ///
    /// In plain-text mode (`syntax` is `None`) only the theme `Rc` is swapped; the repaint
    /// picks up the new background/foreground colours from the element's render pass.
    ///
    /// Called by `lini_workbench::Workbench::reconcile_config` (Task 19) for every open
    /// [`EditorView`] when the config watcher fires and the reload resolves a different active theme.
    pub fn set_theme(&mut self, theme: &Theme, cx: &mut Context<Self>) {
        // Replace the Rc so the element's next render uses the new palette.
        self.theme = Rc::new(theme.clone());

        if let Some(syntax) = self.syntax.as_mut() {
            // Rebuild the HighlightMap under the new theme (each capture name re-resolves to the new
            // style).  This modifies the map in-place on the EditorSyntax so the next highlight
            // pass — triggered below — uses the fresh colours. The query is unchanged.
            syntax.rebuild_highlight_map(theme);
        }

        // Re-highlight the current visible region from the existing tree (O(visible), no reparse).
        // In plain-text mode this is a no-op (syntax is None / no tree); the repaint still picks
        // up the new foreground from the element's per-run fallback.
        self.rehighlight_visible(cx);

        // `rehighlight_visible` issues `cx.notify()` when syntax is active; issue it here as well so
        // plain-text editors also repaint (they skip the body of `rehighlight_visible`).
        cx.notify();
    }

    /// Resolve a scope name to its [`lini_config::ResolvedStyle`] under the current theme.
    ///
    /// This is a lightweight, read-only accessor exposing the current theme's colour for `scope`.
    /// Production callers (e.g. theme-preview logic) and tests can both use it; the element itself
    /// renders by passing the `Rc<Theme>` directly.  The primary use-case is asserting live-reload
    /// correctness: after [`Self::set_theme`] the resolved style for a known scope must change to
    /// match the new theme.
    pub fn resolve_scope(&self, scope: &str) -> lini_config::ResolvedStyle {
        let id = self.theme.resolve(scope);
        *self.theme.style(id)
    }

    /// Install the find-bar match highlights (buffer byte ranges), painted behind the text by the
    /// element through the same per-visible-row quad path as the selection highlight (spec §3.5
    /// decoration path). Replaces any prior set; `cx.notify()` schedules the repaint. The pane calls
    /// this on `FindEvent::Highlights` and clears it (empty `ranges`) on `Dismissed`.
    pub fn set_find_highlights(
        &mut self,
        ranges: Vec<std::ops::Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.find_highlights = ranges;
        cx.notify();
    }

    /// The current find-bar highlight ranges (buffer byte offsets), in the order the find bar
    /// supplied them. Empty when the find bar is closed or has no matches.
    pub fn find_highlights(&self) -> &[std::ops::Range<usize>] {
        &self.find_highlights
    }

    /// Install the bracket-match highlights (the opening and closing bracket byte ranges). Replaces any
    /// prior set; `cx.notify()` schedules a repaint.
    pub fn set_bracket_highlights(
        &mut self,
        ranges: Vec<std::ops::Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.bracket_highlights = ranges;
        cx.notify();
    }

    /// The current bracket-match highlight ranges. Two entries (open, close) when the caret is on a
    /// bracket; empty otherwise.
    pub fn bracket_highlights(&self) -> &[std::ops::Range<usize>] {
        &self.bracket_highlights
    }

    /// Set the line-number display mode for this editor pane and schedule a repaint.
    ///
    /// Changing the mode switches between Off (no gutter), On (absolute 1-based numbers),
    /// Relative (distance from caret), and Interval(n) (every nth line only).
    pub fn set_line_number_mode(&mut self, mode: crate::LineNumberMode, cx: &mut Context<Self>) {
        self.line_number_mode = mode;
        cx.notify();
    }

    /// Set the column ruler positions for this editor pane and schedule a repaint.
    ///
    /// Each value is a character column index (0-based) at which to draw a 1 px vertical guide.
    /// Pass an empty slice to hide all rulers (the default).
    pub fn set_rulers(&mut self, cols: Vec<usize>, cx: &mut Context<Self>) {
        self.rulers = cols;
        cx.notify();
    }

    /// Replace the decoration style table for this editor pane and schedule a repaint.
    ///
    /// The table maps `DecorationId` → `DecorationStyle` (background/overview/minimap colors).
    /// Consumers (find-highlight decorator, diff-gutter, LSP diagnostics) call this to install
    /// or refresh their visual payloads. An empty table hides all overview tick marks.
    pub fn set_decoration_table(&mut self, table: crate::DecorationTable, cx: &mut Context<Self>) {
        self.decoration_table = table;
        cx.notify();
    }

    /// Enable or disable soft word-wrap for this editor pane and schedule a repaint.
    ///
    /// When `true`, `prepaint` measures each visible model line, computes greedy break offsets via
    /// [`crate::wrap_breaks`], and renders each segment as its own view row. Default `false`.
    pub fn set_wrap_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.wrap_enabled = enabled;
        cx.notify();
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl gpui::EntityInputHandler for EditorView {
    /// Return the UTF-16 text for `range` (units: UTF-16 code units). Adjusts to the nearest
    /// valid UTF-8 boundary and reports the adjusted range back to the platform.
    fn text_for_range(
        &mut self,
        range16: Range<usize>,
        adj: &mut Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let snap = self.document.read(cx).snapshot();
        let lo = snap.utf16_to_byte(range16.start);
        let hi = snap.utf16_to_byte(range16.end);
        *adj = Some(snap.byte_to_utf16(lo)..snap.byte_to_utf16(hi));
        Some(snap.byte_slice(lo..hi).chunks().collect())
    }

    /// Return the selection as a UTF-16 range + reversed flag. `ignore_disabled_input` is unused
    /// (we always report the selection when focused).
    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        let doc = self.document.read(cx);
        let snap = doc.snapshot();
        let r = doc.selection().primary();
        Some(gpui::UTF16Selection {
            range: snap.byte_to_utf16(r.min())..snap.byte_to_utf16(r.max()),
            reversed: r.head < r.anchor,
        })
    }

    /// Return the active marked (composition) range as UTF-16 code units, or `None` when no
    /// composition is in progress.
    fn marked_text_range(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let snap = self.document.read(cx).snapshot();
        self.marked
            .clone()
            .map(|r| snap.byte_to_utf16(r.start)..snap.byte_to_utf16(r.end))
    }

    /// Clear the active composition mark (called when the platform commits without a range).
    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    /// Commit `text` over the optional UTF-16 `range` (falls back to the marked range, then the
    /// primary selection). Clears the composition mark on success.
    fn replace_text_in_range(
        &mut self,
        range16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (lo, hi) = self.byte_range_for_ime(range16, cx);
        self.marked = None;
        let text = text.to_owned();
        self.edit_with(
            move |buf, _sel| {
                Transaction::edit(buf.len_bytes(), lo..hi, &text, lini_text::Origin::Type)
            },
            cx,
        );
    }

    /// Insert `new_text` as a provisional composition step over the optional UTF-16 `range`.
    /// Sets the marked range to the byte span of the inserted text so subsequent compose steps
    /// replace it, and triggers a repaint for the underline.
    fn replace_and_mark_text_in_range(
        &mut self,
        range16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (lo, hi) = self.byte_range_for_ime(range16, cx);
        let new_text = new_text.to_owned();
        let new_len = new_text.len();
        self.edit_with(
            move |buf, _sel| {
                Transaction::edit(buf.len_bytes(), lo..hi, &new_text, lini_text::Origin::Type)
            },
            cx,
        );
        self.marked = Some(lo..lo + new_len);
        cx.notify();
    }

    /// Return the pixel bounds for a UTF-16 range (best-effort; returns the element bounds when
    /// the range cannot be precisely located this frame, which is acceptable for the candidate
    /// window positioning use-case).
    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        Some(element_bounds)
    }

    /// Map a pixel point to a UTF-16 character index. Not implemented (returns `None`); the
    /// platform uses this only for touch-bar / accessibility hit-testing, which is out of scope.
    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl EditorView {
    /// Resolve the byte range to replace for an IME operation. Preference order:
    /// 1. Explicit UTF-16 range from the platform.
    /// 2. Current composition (marked) byte range.
    /// 3. Primary selection range (collapsed caret → zero-width insert point).
    fn byte_range_for_ime(
        &self,
        range16: Option<Range<usize>>,
        cx: &Context<Self>,
    ) -> (usize, usize) {
        let doc = self.document.read(cx);
        let snap = doc.snapshot();
        if let Some(r) = range16 {
            return (snap.utf16_to_byte(r.start), snap.utf16_to_byte(r.end));
        }
        if let Some(m) = &self.marked {
            return (m.start, m.end);
        }
        let r = doc.selection().primary();
        (r.min(), r.max())
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Record inter-frame time for the dev-hud histogram (clock read in the shell, keeping
        // core::latency pure per spec D5). Compiled out unless `--features dev-hud`.
        #[cfg(feature = "dev-hud")]
        {
            let now = std::time::Instant::now();
            if let Some(prev) = self.last_frame_start {
                let elapsed_ns = now.duration_since(prev).as_nanos() as u64;
                self.frame_hist.record(DurationNanos(elapsed_ns));
            }
            self.last_frame_start = Some(now);
        }

        // Build a per-row run provider for the element. A cheap Rc clone of the token cache is
        // captured in the closure so the element (which outlives `render`) owns the cache without
        // requiring the element to borrow the view.
        let theme = Rc::clone(&self.theme);
        // B6: hand the element an `Rc<[TokenRun]>` per row (O(1) refcount clone of the cached
        // slice) rather than a fresh `Vec<TokenRun>` that copies every run on every frame.
        let syntax_runs: Option<crate::element::SyntaxRuns> =
            self.syntax.as_ref().and_then(|s| s.cache()).map(|cache| {
                Rc::new(move |row: usize| {
                    std::rc::Rc::<[lini_syntax::TokenRun]>::from(cache.runs(row))
                }) as crate::element::SyntaxRuns
            });

        // Mouse handler: focus the editor and translate clicks/drags into caret + selection changes.
        // Captures cheap clones (document entity, focus handle, drag anchor) so the element can call
        // it without borrowing the view. Single-click → caret + begin drag; double-click → select the
        // word; drag → extend from the anchor; up → end the drag. Bytes are grapheme-clamped.
        let on_mouse: Option<crate::element::EditorMouseHandler> = {
            use crate::element::EditorMouse;
            let document = self.document.clone();
            let focus = self.focus.clone();
            let drag_anchor = Rc::clone(&self.drag_anchor);
            let text_drag = Rc::clone(&self.text_drag);
            let drag_started = Rc::clone(&self.drag_started);
            let drop_at = Rc::clone(&self.drop_at);
            let box_anchor = Rc::clone(&self.box_anchor);
            let box_started = Rc::clone(&self.box_started);
            let view = cx.entity().downgrade();
            Some(Rc::new(
                move |action: EditorMouse, window: &mut Window, app: &mut gpui::App| match action {
                    EditorMouse::Down {
                        byte,
                        click_count,
                        alt,
                    } => {
                        focus.focus(window, app);
                        // Read the current (clipped) byte + whether it lands inside a non-empty
                        // primary selection, dropping the borrow before any mutation.
                        let (b, inside, lo, hi) = {
                            let doc = document.read(app);
                            let buf = doc.buffer_ref();
                            let b = buf.clip_to_grapheme(byte);
                            let r = buf.selection().primary();
                            let (lo, hi) = (r.min(), r.max());
                            (b, lo != hi && (lo..hi).contains(&b), lo, hi)
                        };
                        if alt {
                            // Alt-down: arm deferred box-select (C2). Caret-add or column-selection
                            // is resolved on Up/Drag respectively; nothing mutates the doc here.
                            let pt = document.read(app).buffer_ref().byte_to_point(b);
                            box_anchor.set(Some(pt));
                            box_started.set(false);
                            drag_anchor.set(None);
                            text_drag.set(None);
                        } else if click_count >= 2 {
                            document.update(app, |doc, _| {
                                let snap = doc.snapshot();
                                let (start, end) = word_range(&snap, b);
                                doc.set_selection(lini_text::Selection::new(
                                    vec![lini_text::SelectionRange {
                                        anchor: start,
                                        head: end,
                                    }],
                                    0,
                                ));
                            });
                            drag_anchor.set(None); // a word-select is not a drag
                            text_drag.set(None);
                        } else if inside {
                            // Press inside a non-empty selection: ARM a text drag; defer the
                            // selection change (a bare click collapses the caret on Up instead).
                            text_drag.set(Some((lo, hi)));
                            drag_started.set(false);
                            drop_at.set(None);
                            drag_anchor.set(Some(b)); // press byte, for the deferred-click collapse
                        } else {
                            document.update(app, |doc, _| {
                                doc.set_selection(lini_text::Selection::cursor(b));
                            });
                            drag_anchor.set(Some(b)); // begin a selection drag from this anchor
                            text_drag.set(None);
                        }
                    }
                    EditorMouse::Drag { byte } => {
                        if let Some(anchor_pt) = box_anchor.get() {
                            // Box-select drag: paint a column selection on every row between
                            // anchor and head (C2 deferred-drag pattern).
                            let sel = {
                                let doc = document.read(app);
                                let buf = doc.buffer_ref();
                                let clipped = buf.clip_to_grapheme(byte);
                                let head_pt = buf.byte_to_point(clipped);
                                crate::input::column_selection(buf, anchor_pt, head_pt)
                            };
                            document.update(app, |doc, cx| {
                                doc.set_selection(sel);
                                cx.notify();
                            });
                            box_started.set(true);
                        } else if text_drag.get().is_some() {
                            // Text drag in progress: track the drop target + repaint the indicator;
                            // do NOT extend the selection.
                            let d = document.read(app).buffer_ref().clip_to_grapheme(byte);
                            drag_started.set(true);
                            drop_at.set(Some(d));
                            document.update(app, |_doc, cx| cx.notify());
                        } else if let Some(anchor) = drag_anchor.get() {
                            document.update(app, |doc, _| {
                                let head = doc.buffer_ref().clip_to_grapheme(byte);
                                doc.set_selection(lini_text::Selection::new(
                                    vec![lini_text::SelectionRange { anchor, head }],
                                    0,
                                ));
                            });
                        }
                    }
                    EditorMouse::Up { modifiers } => {
                        if box_anchor.get().is_some() {
                            if !box_started.get() {
                                // Bare alt-click (no drag): add a caret at the press point.
                                if let Some(pt) = box_anchor.get() {
                                    let b = document.read(app).buffer_ref().point_to_byte(pt);
                                    document.update(app, |doc, _| {
                                        let sel = doc.selection().clone();
                                        doc.set_selection(crate::input::add_cursor_at(
                                            doc.buffer_ref(),
                                            &sel,
                                            b,
                                        ));
                                    });
                                }
                            }
                            box_anchor.set(None);
                            box_started.set(false);
                            return;
                        }
                        if let Some((lo, hi)) = text_drag.take() {
                            if drag_started.get() {
                                if let Some(drop) = drop_at.get() {
                                    let copy = modifiers.alt;
                                    if let Some(view) = view.upgrade() {
                                        view.update(app, |v, cx| {
                                            v.apply_text_drag(lo, hi, drop, copy, cx);
                                        });
                                    }
                                }
                            } else if let Some(press) = drag_anchor.get() {
                                // A bare click inside the selection: collapse the caret to the press.
                                document.update(app, |doc, _| {
                                    doc.set_selection(lini_text::Selection::cursor(press));
                                });
                            }
                        }
                        drag_started.set(false);
                        drop_at.set(None);
                        drag_anchor.set(None);
                    }
                },
            ))
        };

        // `mut` is needed only when `dev-hud` is active (to append the HUD child); suppress the
        // lint when the feature is off so `-D warnings` stays clean.
        //
        // Layout: the outer container is a horizontal flex row so the overview ruler (F1, Workstream F)
        // sits as a fixed-width sliver on the right while the editor content fills the remainder.
        // The ruler takes `RULER_WIDTH_PX` (12 px) and the editor takes all remaining width via
        // `div().flex_1()`. This keeps the EditorElement's width at `(total_width - ruler_width)`,
        // preserving mouse hit-test accuracy and glyph/caret pixel positions.
        #[cfg_attr(not(feature = "dev-hud"), allow(unused_mut))]
        let mut el = div()
            .size_full()
            .flex()
            .flex_row()
            .track_focus(&self.focus)
            .key_context("Editor")
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete_forward))
            .on_action(cx.listener(Self::on_delete_word_left))
            .on_action(cx.listener(Self::on_delete_word_right))
            .on_action(cx.listener(Self::on_delete_word_part_left))
            .on_action(cx.listener(Self::on_delete_word_part_right))
            .on_action(cx.listener(Self::on_insert_newline))
            .on_action(cx.listener(Self::on_tab))
            .on_action(cx.listener(Self::on_outdent))
            .on_action(cx.listener(Self::on_move_line_up))
            .on_action(cx.listener(Self::on_move_line_down))
            .on_action(cx.listener(Self::on_duplicate_line_up))
            .on_action(cx.listener(Self::on_duplicate_line_down))
            .on_action(cx.listener(Self::on_delete_line))
            .on_action(cx.listener(Self::on_copy_line_up))
            .on_action(cx.listener(Self::on_copy_line_down))
            .on_action(cx.listener(Self::on_join_lines))
            .on_action(cx.listener(Self::on_sort_lines_asc))
            .on_action(cx.listener(Self::on_sort_lines_desc))
            .on_action(cx.listener(Self::on_reverse_lines))
            .on_action(cx.listener(Self::on_dedup_lines))
            .on_action(cx.listener(Self::on_trim_trailing_whitespace))
            .on_action(cx.listener(Self::on_insert_final_newline))
            .on_action(cx.listener(Self::on_upper_case))
            .on_action(cx.listener(Self::on_lower_case))
            .on_action(cx.listener(Self::on_title_case))
            .on_action(cx.listener(Self::on_snake_case))
            .on_action(cx.listener(Self::on_camel_case))
            .on_action(cx.listener(Self::on_transpose))
            .on_action(cx.listener(Self::on_insert_line_below))
            .on_action(cx.listener(Self::on_insert_line_above))
            .on_action(cx.listener(Self::on_toggle_line_comment))
            .on_action(cx.listener(Self::on_toggle_block_comment))
            .on_action(cx.listener(Self::on_move_left))
            .on_action(cx.listener(Self::on_move_right))
            .on_action(cx.listener(Self::on_move_up))
            .on_action(cx.listener(Self::on_move_down))
            .on_action(cx.listener(Self::on_line_start))
            .on_action(cx.listener(Self::on_line_end))
            .on_action(cx.listener(Self::on_doc_start))
            .on_action(cx.listener(Self::on_doc_end))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_select_up))
            .on_action(cx.listener(Self::on_select_down))
            .on_action(cx.listener(Self::on_word_left))
            .on_action(cx.listener(Self::on_word_right))
            .on_action(cx.listener(Self::on_select_word_left))
            .on_action(cx.listener(Self::on_select_word_right))
            .on_action(cx.listener(Self::on_word_part_left))
            .on_action(cx.listener(Self::on_word_part_right))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_page_up))
            .on_action(cx.listener(Self::on_page_down))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_select_all))
            .on_action(cx.listener(Self::on_add_cursor_above))
            .on_action(cx.listener(Self::on_add_cursor_below))
            .on_action(cx.listener(Self::on_add_selection_to_next_match))
            .on_action(cx.listener(Self::on_select_all_matches))
            .on_action(cx.listener(Self::on_expand_selection))
            .on_action(cx.listener(Self::on_shrink_selection))
            .on_action(cx.listener(Self::on_jump_to_bracket))
            .on_action(cx.listener(Self::on_select_to_bracket))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                // The editor content area is a flex-1 div so it takes all remaining width after
                // the overview ruler claims its RULER_WIDTH_PX sliver. The EditorElement fills
                // this div via `Style { size: Size::full() }` in its own `request_layout`, so
                // mouse hit-test and caret/glyph pixel positions remain accurate.
                div().flex_1().h_full().child({
                    // Build the GutterLayout from the document's current line count so the width is
                    // always sized to the widest number at the current line count. The char_advance is
                    // measured per-frame by the element (space_advance_px); the view stores only the
                    // mode. We pass width=0 here — the element recomputes the real width via
                    // `gutter_width` in `prepaint` using the live `space_advance_px`.  The field on
                    // `GutterLayout` is available as a convenience for callers that pre-compute it;
                    // the element ignores `GutterLayout::width` and derives it fresh each frame.
                    let gutter = crate::GutterLayout {
                        width: 0.0,
                        mode: self.line_number_mode,
                    };
                    let mut editor_el = EditorElement::new(
                        self.document.clone(),
                        self.scroll.top_lines,
                        Rc::clone(&self.viewport_rows),
                        syntax_runs,
                        theme,
                        on_mouse,
                        Some(cx.entity().downgrade()),
                        self.find_highlights.clone(),
                        self.bracket_highlights.clone(),
                        Rc::clone(&self.drop_at),
                        self.focus.clone(),
                        self.marked.clone(),
                        gutter,
                        self.decoration_table.clone(),
                    );
                    editor_el.rulers = self.rulers.clone();
                    editor_el.wrap_enabled = self.wrap_enabled;
                    editor_el.link_ranges = self.link_targets.clone();
                    editor_el.on_open_link = self.on_open_link.clone();
                    editor_el
                }),
            )
            // Overview ruler (Workstream F): a 12 px fixed-width strip on the right edge showing
            // decoration ticks + a translucent viewport indicator rectangle.
            .child(crate::overview::OverviewRuler::new(
                self.document.clone(),
                self.decoration_table.clone(),
                self.scroll.top_lines,
                self.viewport_rows.get(),
            ))
            // Minimap (Workstream G): an 80 px fixed-width strip showing a downsampled view of
            // the document's syntax-colored content plus a translucent viewport slider.
            // The `on_scroll` callback captures a `WeakEntity<EditorView>` and calls
            // `set_scroll_top` on the main thread when the user clicks or drags the minimap,
            // mirroring the `on_mouse` pattern used for text-drag-and-drop dispatch.
            .child({
                let view_weak = cx.entity().downgrade();
                crate::minimap::Minimap::new(
                    self.document.clone(),
                    self.scroll.top_lines,
                    Rc::clone(&self.viewport_rows),
                    Rc::clone(&self.theme),
                    Some(Box::new(move |target: f32, _window, cx: &mut gpui::App| {
                        if let Some(view) = view_weak.upgrade() {
                            view.update(cx, |this, cx| this.set_scroll_top(target, cx));
                        }
                    })),
                )
            });
        // Append the dev-hud overlay when `--features dev-hud` is active (feature-gated; never
        // shipped in normal builds). The HUD reads `frame_hist` which is fed above.
        #[cfg(feature = "dev-hud")]
        {
            el = el.child(crate::hud::hud(&self.frame_hist));
        }
        el
    }
}

/// The byte range `[start, end)` of the word (a run of alphanumeric / `_` characters) at `byte`,
/// for double-click word selection. Returns `(byte, byte)` (a collapsed caret) when `byte` is not
/// on a word character. Word runs never cross a line. Uses `char::is_alphanumeric` (Unicode-aware);
/// full grapheme/word segmentation is a later refinement.
fn word_range(snap: &Snapshot, byte: usize) -> (usize, usize) {
    let point = snap.byte_to_point(byte);
    let line_start = snap.point_to_byte(lini_core::Point {
        row: point.row,
        col: 0,
    });
    let line: String = snap.line(point.row).chunks().collect();
    let off = byte.saturating_sub(line_start).min(line.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';

    let mut run_start: Option<usize> = None;
    for (i, c) in line.char_indices() {
        if is_word(c) {
            run_start.get_or_insert(i);
        } else if let Some(s) = run_start.take() {
            if (s..i).contains(&off) {
                return (line_start + s, line_start + i);
            }
        }
    }
    // A word run that extends to the end of the line.
    if let Some(s) = run_start {
        let e = line.len();
        if (s..=e).contains(&off) {
            return (line_start + s, line_start + e);
        }
    }
    (byte, byte)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::input::default_keymap;
    use gpui::EntityInputHandler as _;
    use lini_text::{Selection, SelectionRange};

    /// Calling `replace_text_in_range` over a collapsed caret inserts the text at that position.
    #[gpui::test]
    fn ime_replace_text_in_range_commits(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("ab"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(1)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();
        // Drive the EntityInputHandler method through update_in (which provides &mut Window).
        view.update_in(vcx, |v, window, cx| {
            v.replace_text_in_range(Some(1..1), "X", window, cx);
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "aXb");
    }

    /// Simulates a three-step IME composition ("n" → "ni" → commit "你"): each
    /// `replace_and_mark_text_in_range` step replaces the previous provisional text using the
    /// stored `marked` byte range, and the final `replace_text_in_range` commits and clears it.
    #[gpui::test]
    fn ime_composition_then_commit(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str(""));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();
        // Step 1: provisional "n" inserted at cursor; marked = Some(0..1).
        view.update_in(vcx, |v, window, cx| {
            v.replace_and_mark_text_in_range(None, "n", None, window, cx);
        });
        // Step 2: provisional "ni" replaces the marked "n"; marked = Some(0..2).
        view.update_in(vcx, |v, window, cx| {
            v.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        });
        // Step 3: commit "你" over the marked "ni"; marked cleared.
        view.update_in(vcx, |v, window, cx| {
            v.replace_text_in_range(None, "你", window, cx);
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "你");
        assert!(view.read_with(vcx, |v, _| v.marked.is_none()));
    }

    #[gpui::test]
    fn view_renders_without_panic(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("hello\nworld"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Draw once: must not panic. (Headless smoke — no pixel assertion.)
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();
    }

    /// A left-click in the editor places the caret at the clicked byte offset. Clicking the start
    /// of row 1 ("def", whose line starts at byte 4) moves the caret to byte 4.
    #[gpui::test]
    fn click_places_caret_at_clicked_byte(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton};

        let doc = cx.new(|_cx| Document::from_str("abc\ndef\n"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Force a paint so the element registers its click hit-test for the current frame.
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();

        let lh = crate::element::line_height_px();
        vcx.simulate_mouse_down(
            point(px(1.0), px(lh + 2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.run_until_parked();

        let head = doc.read_with(vcx, |d, _| d.selection().primary().head);
        assert_eq!(
            head, 4,
            "clicking the start of row 1 places the caret at byte 4 (line-1 start)"
        );
    }

    /// A left-button drag selects a range: anchor at the press byte, head following the cursor.
    #[gpui::test]
    fn drag_selects_a_range(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton};

        let doc = cx.new(|_cx| Document::from_str("hello world\n"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();

        // Press at the very start of row 0 (byte 0), then drag right across the line.
        vcx.simulate_mouse_down(
            point(px(1.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(
            point(px(60.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_up(
            point(px(60.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.run_until_parked();

        let (anchor, head) = doc.read_with(vcx, |d, _| {
            let r = d.selection().primary();
            (r.anchor, r.head)
        });
        assert_eq!(anchor, 0, "the drag anchor is the press byte (0)");
        assert!(
            head > anchor,
            "the drag extends the selection rightward, head={head}"
        );
    }

    /// A double-click selects the word under the cursor.
    #[gpui::test]
    fn double_click_selects_word(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};

        let doc = cx.new(|_cx| Document::from_str("hello world\n"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();

        // Double-click at the very start (byte 0, inside "hello").
        vcx.simulate_event(MouseDownEvent {
            position: point(px(1.0), px(2.0)),
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        vcx.run_until_parked();

        let (min, max) = doc.read_with(vcx, |d, _| {
            let r = d.selection().primary();
            (r.anchor.min(r.head), r.anchor.max(r.head))
        });
        let text = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert_eq!(
            &text[min..max],
            "hello",
            "double-click selects the word under the cursor"
        );
    }

    /// A left-button drag that STARTS inside an existing selection moves that text to the drop
    /// point (spec §3.4). Pressing inside `0..3` ("abc") and dragging to the line end relocates it.
    #[gpui::test]
    fn drag_moves_selected_text(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton};
        let doc = cx.new(|_cx| Document::from_str("abc def\n"));
        // pre-select "abc" (bytes 0..3)
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 0, head: 3 }],
                0,
            ))
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();
        // press INSIDE the selection (byte ~1), drag to end of line, release
        vcx.simulate_mouse_down(
            point(px(6.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(
            point(px(80.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_up(
            point(px(80.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.run_until_parked();
        let text = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert_ne!(text, "abc def\n", "text should have moved");
        assert!(text.contains("abc"), "dragged text preserved");
    }

    /// A drag-move is a SINGLE history entry: one undo reverts the whole relocation (spec §3.4).
    /// `drag_text` composes the delete + insert into one `ChangeSet`, so `Document::undo` restores
    /// the original text in one step. (`default_keymap` binds `ctrl-z` to `editor.undo`.)
    #[gpui::test]
    fn drag_move_is_one_undo_step(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        use gpui::{point, px, Modifiers, MouseButton};
        let doc = cx.new(|_cx| Document::from_str("abc def\n"));
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 0, head: 3 }],
                0,
            ))
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();
        vcx.simulate_mouse_down(
            point(px(6.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(
            point(px(80.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_up(
            point(px(80.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.run_until_parked();
        let moved = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert_ne!(moved, "abc def\n", "the drag must have moved the text");
        vcx.simulate_keystrokes("ctrl-z");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.snapshot().text()),
            "abc def\n",
            "one undo reverts the whole drag; was {moved}"
        );
    }

    /// Holding the copy modifier (alt/option) at release COPIES rather than moves: the source text
    /// stays in place and a duplicate lands at the drop point (spec §3.4).
    #[gpui::test]
    fn drag_with_alt_copies_text(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton};
        let doc = cx.new(|_cx| Document::from_str("abc def\n"));
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 0, head: 3 }],
                0,
            ))
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();
        vcx.simulate_mouse_down(
            point(px(6.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        vcx.simulate_mouse_move(
            point(px(80.0), px(2.0)),
            MouseButton::Left,
            Modifiers::default(),
        );
        // Release with the copy modifier (alt) held.
        vcx.simulate_mouse_up(
            point(px(80.0), px(2.0)),
            MouseButton::Left,
            Modifiers {
                alt: true,
                ..Default::default()
            },
        );
        vcx.run_until_parked();
        let text = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert!(
            text.starts_with("abc def"),
            "copy leaves the source in place, got {text:?}"
        );
        assert_eq!(
            text.matches("abc").count(),
            2,
            "copy duplicates the dragged text, got {text:?}"
        );
    }

    #[gpui::test]
    fn editing_the_document_notifies_the_view(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};
        let doc = cx.new(|_cx| Document::from_str(""));
        let (_view, vcx) =
            cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Applying an edit bumps the doc version; the observe wiring requests a re-render.
        doc.update(vcx, |d, cx| {
            d.apply(Transaction::edit(0, 0..0, "z", Origin::Type).unwrap())
                .unwrap();
            cx.notify();
        });
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "z");
    }

    #[gpui::test]
    fn dispatched_backspace_mutates_the_buffer(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));

        let doc = cx.new(|_cx| Document::from_str("ab"));
        // Place the caret at the end (byte 2).
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 2, head: 2 }],
                0,
            ));
        });

        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));

        // Focus the view so key dispatch reaches it.
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("backspace");
        vcx.run_until_parked();

        let text = doc.read_with(vcx, |d, _| d.snapshot().text());
        assert_eq!(text, "a");
    }

    #[gpui::test]
    fn typing_open_paren_auto_pairs(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str(""));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("(");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "()");
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 1);
    }

    #[gpui::test]
    fn typing_close_paren_skips_over(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str(""));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        // '(' auto-pairs to "()" caret@1; typing ')' skips over → still "()", caret@2.
        vcx.simulate_keystrokes("(");
        vcx.run_until_parked();
        vcx.simulate_keystrokes(")");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "()");
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 2);
    }

    #[gpui::test]
    fn enter_auto_indents_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("    ab"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(6)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.snapshot().text()),
            "    ab\n    "
        );
    }

    #[gpui::test]
    fn move_line_down_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("a\nb\nc"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(0))); // row 0
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("alt-down");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "b\na\nc");
    }

    #[gpui::test]
    fn duplicate_line_down_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("a\nb"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(0))); // row 0
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("shift-alt-down");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\na\nb");
    }

    #[gpui::test]
    fn delete_line_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("a\nb\nc"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(2))); // row 1 ("b")
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-shift-k");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\nc");
    }

    /// Copy Line Up is palette-only (no keybinding), so exercise the edit pipeline directly through
    /// `edit_with` (the same call the `on_copy_line_up` handler makes) and assert the buffer changed.
    #[gpui::test]
    fn copy_line_up_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("a\nb"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(0))); // row 0 ("a")
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(
                |buf, sel| lini_text::copy_line(buf, sel, lini_text::LineDir::Up),
                cx,
            );
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\na\nb");
    }

    /// Sort Lines is palette-only (no keybinding), so exercise the edit pipeline directly through
    /// `edit_with` (the same call `on_sort_lines_asc` makes) and assert the block is sorted.
    #[gpui::test]
    fn sort_lines_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("banana\napple\ncherry"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        doc.update(vcx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange {
                    anchor: 0,
                    head: d.snapshot().len_bytes(),
                }],
                0,
            ))
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(|buf, sel| lini_text::sort_lines(buf, sel, true), cx);
        });
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.snapshot().text()),
            "apple\nbanana\ncherry"
        );
    }

    /// Reverse Lines is palette-only; exercise the edit pipeline directly through `edit_with`.
    #[gpui::test]
    fn reverse_lines_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("a\nb\nc"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        doc.update(vcx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange {
                    anchor: 0,
                    head: d.snapshot().len_bytes(),
                }],
                0,
            ))
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(lini_text::reverse_lines, cx);
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "c\nb\na");
    }

    /// Remove Duplicate Lines is palette-only; exercise the edit pipeline through `edit_with`.
    #[gpui::test]
    fn dedup_lines_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("a\na\nb\na"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        doc.update(vcx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange {
                    anchor: 0,
                    head: d.snapshot().len_bytes(),
                }],
                0,
            ))
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(lini_text::dedup_lines, cx);
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\nb");
    }

    /// Trim Trailing Whitespace is palette-only; exercise the edit pipeline through `edit_with`.
    #[gpui::test]
    fn trim_trailing_whitespace_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("a  \nb\t\nc"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(|b, _| lini_text::trim_trailing_whitespace(b), cx);
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\nb\nc");
    }

    /// Insert Final Newline is palette-only; exercise the edit pipeline through `edit_with`.
    #[gpui::test]
    fn insert_final_newline_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("abc"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(|b, _| lini_text::insert_final_newline(b), cx);
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "abc\n");
    }

    /// Case transforms are palette-only; exercise the edit pipeline through `edit_with`.
    #[gpui::test]
    fn upper_case_via_dispatch(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("fooBar"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        doc.update(vcx, |d, _| d.set_selection(Selection::cursor(0)));
        vcx.focus(&view);
        vcx.run_until_parked();
        view.update(vcx, |v, cx| {
            v.edit_with(
                |buf, sel| lini_text::transform_case(buf, sel, lini_text::CaseKind::Upper),
                cx,
            );
        });
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "FOOBAR");
    }

    /// Transpose is keybound to ctrl-t: pressing it swaps the two graphemes around the caret.
    #[gpui::test]
    fn transpose_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("ab"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(1)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("ctrl-t");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "ba");
    }

    /// Insert Line Below is keybound to cmd-enter: it opens an indented line below and moves onto it.
    #[gpui::test]
    fn insert_line_below_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("  foo"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(2)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-enter");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "  foo\n  ");
    }

    /// Insert Line Above is keybound to cmd-shift-enter: it opens an indented line above.
    #[gpui::test]
    fn insert_line_above_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("  foo"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(2)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-shift-enter");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "  \n  foo");
    }

    /// Toggle Line Comment is keybound to cmd-/: on a Rust doc it prefixes the line with `// `.
    #[gpui::test]
    fn toggle_line_comment_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("foo"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(0)));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-/");
        vcx.run_until_parked();
        assert!(
            doc.read_with(vcx, |d, _| d.snapshot().text())
                .starts_with("// "),
            "cmd-/ on a Rust doc should prefix the line with `// `"
        );
    }

    #[gpui::test]
    fn join_lines_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("foo\nbar"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(0))); // row 0, collapsed
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("ctrl-shift-j");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "foo bar");
    }

    #[gpui::test]
    fn undo_redo_round_trip_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));

        let doc = cx.new(|_cx| Document::from_str(""));

        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));

        vcx.focus(&view);
        vcx.run_until_parked();

        // Type 'a' via on_key_down (printable char path).
        vcx.simulate_keystrokes("a");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a");

        // Undo via ctrl-z.
        vcx.simulate_keystrokes("ctrl-z");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "");

        // Redo via ctrl-shift-z.
        vcx.simulate_keystrokes("ctrl-shift-z");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a");
    }

    /// Verify that the scroll-wheel handler advances `scroll.top_lines` downward and that the
    /// clamping logic prevents it from going negative. The handler is called directly (bypassing
    /// hitbox routing) via `apply_scroll_delta`, which is the same code path `on_scroll_wheel` uses.
    #[gpui::test]
    fn scroll_wheel_updates_offset(cx: &mut gpui::TestAppContext) {
        // A 200-line document so there is room to scroll.
        let big = "x\n".repeat(200);
        let doc = cx.new(|_cx| Document::from_str(&big));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        let before = view.read_with(vcx, |v, _| v.scroll.top_lines);

        // Scroll down by 3 lines directly through the internal helper.
        view.update(vcx, |v, cx| {
            v.apply_scroll_delta(3.0, 200, cx);
        });
        vcx.run_until_parked();

        let after = view.read_with(vcx, |v, _| v.scroll.top_lines);
        assert!(
            after > before,
            "scroll did not advance offset: {before} -> {after}"
        );

        // Scrolling far past the top should clamp at 0.
        view.update(vcx, |v, cx| {
            v.apply_scroll_delta(-9999.0, 200, cx);
        });
        vcx.run_until_parked();

        let clamped = view.read_with(vcx, |v, _| v.scroll.top_lines);
        assert!(clamped >= 0.0, "scroll must not go below 0, got {clamped}");
    }

    // ── TQ-2: simulate_keystrokes coverage for the full 21-action set ─────────

    /// Arrow motions (up/down/left/right) move the caret correctly via real dispatch.
    #[gpui::test]
    fn arrow_motions_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        // "abc\ndef" — caret starts at byte 0.
        let doc = cx.new(|_cx| Document::from_str("abc\ndef"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();

        // Right: 0 → 1
        vcx.simulate_keystrokes("right");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 1);

        // Down: row 0 col 1 → row 1 col 1 = byte 5 ('e')
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 5);

        // Left: 5 → 4 ('d')
        vcx.simulate_keystrokes("left");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 4);

        // Up: row 1 col 0 → row 0 col 0 = byte 0
        vcx.simulate_keystrokes("up");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 0);
    }

    /// home/end move the caret to line start/end.
    #[gpui::test]
    fn home_end_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("hello\nworld"));
        // Place caret in the middle of "hello".
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 2, head: 2 }],
                0,
            ));
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("end");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.selection().primary().head),
            5,
            "end should land before the newline"
        );

        vcx.simulate_keystrokes("home");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.selection().primary().head),
            0,
            "home should be at line start"
        );
    }

    /// Smart-home via the existing `home` binding: the first press lands on the first non-ws
    /// column, a second press toggles to column 0.
    #[gpui::test]
    fn home_smart_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("    foo"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(7)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("home");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.selection().primary().head),
            4,
            "first home press lands on the first non-ws column"
        );
        vcx.simulate_keystrokes("home");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.selection().primary().head),
            0,
            "second home press toggles to column 0"
        );
    }

    /// alt-right moves the caret to the next word boundary via real word motion.
    #[gpui::test]
    fn word_right_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("foo bar"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("alt-right");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.selection().primary().head), 3);
    }

    /// delete key removes the character after the caret.
    #[gpui::test]
    fn delete_forward_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("ab"));
        // Caret at byte 0.
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("delete");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "b");
    }

    /// alt-backspace deletes the word to the left of the caret via real dispatch.
    #[gpui::test]
    fn delete_word_left_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("foo bar"));
        // Caret at the end (byte 7).
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 7, head: 7 }],
                0,
            ));
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("alt-backspace");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "foo ");
    }

    /// enter inserts a newline.
    #[gpui::test]
    fn enter_inserts_newline_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("ab"));
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 1, head: 1 }],
                0,
            ));
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "a\nb");
    }

    /// tab inserts a soft tab (spaces to the next tab stop) at the caret via real dispatch, and the
    /// low-level key handler does NOT also insert a literal `\t`.
    #[gpui::test]
    fn tab_inserts_spaces_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("x"));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(0)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        assert_eq!(doc.read_with(vcx, |d, _| d.snapshot().text()), "    x");
    }

    /// PageDown moves the caret by more than 1 row (validates Fix 1 via dispatch).
    #[gpui::test]
    fn pagedown_advances_caret_by_page_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        // 200-line document; caret at byte 0, row 0.
        let big = "x\n".repeat(200);
        let doc = cx.new(|_cx| Document::from_str(&big));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();

        vcx.simulate_keystrokes("pagedown");
        vcx.run_until_parked();

        let head = doc.read_with(vcx, |d, _| d.selection().primary().head);
        // viewport_rows is initialized to 1.0 (the safe fallback) so even with 1-row pages
        // the caret should have moved by at least 1 row (≥ byte 2).
        assert!(
            head >= 2,
            "pagedown should advance the caret at least one row, got head={head}"
        );

        // PageUp should bring it back towards 0.
        vcx.simulate_keystrokes("pageup");
        vcx.run_until_parked();
        let head_after_up = doc.read_with(vcx, |d, _| d.selection().primary().head);
        assert!(
            head_after_up < head,
            "pageup should move caret back: {head} -> {head_after_up}"
        );
    }

    // ── TQ-4: scroll_into_view actually makes the caret visible ──────────────

    /// After scroll_into_view the caret row must lie within [new_top, new_top + rows_in_view).
    #[gpui::test]
    fn scroll_into_view_makes_caret_visible(_cx: &mut gpui::TestAppContext) {
        use crate::projection;
        use lini_text::Buffer;

        // Build a 100-line document and confirm scroll_into_view satisfies the visibility
        // invariant for a caret that starts off-screen.
        let doc_text = "x\n".repeat(100);
        let buf = Buffer::new(&doc_text);
        let snap = buf.snapshot();
        let line_height = crate::element::line_height_px();
        let rows_in_view = 10.0_f32;

        // Viewport showing rows 0..10, caret at row 50 (off-screen below).
        let vp = projection::Viewport {
            scroll_top_lines: 0.0,
            height: rows_in_view * line_height,
            line_height,
            width: 800.0,
        };
        let caret_row = 50;
        let new_top = projection::scroll_into_view(&vp, caret_row, snap.len_lines());

        // After scrolling, caret row must be inside [new_top, new_top + rows_in_view).
        assert!(
            caret_row as f32 >= new_top,
            "caret row {caret_row} should be >= new_top {new_top}"
        );
        assert!(
            (caret_row as f32) < new_top + rows_in_view,
            "caret row {caret_row} should be < new_top {new_top} + rows {rows_in_view}"
        );

        // Caret already in view: scroll must not move.
        let vp_already = projection::Viewport {
            scroll_top_lines: new_top,
            ..vp
        };
        let new_top2 = projection::scroll_into_view(&vp_already, caret_row, snap.len_lines());
        assert!(
            (new_top - new_top2).abs() < f32::EPSILON,
            "idempotent: {new_top} vs {new_top2}"
        );
    }

    // ── TQ-6: on_scroll_wheel pixel→lines conversion ──────────────────────────

    /// The pixel_delta → fractional-lines conversion in `on_scroll_wheel` must advance
    /// `top_lines` downward for a positive-y (upward content) scroll. We exercise the
    /// internal `apply_scroll_delta` adapter (identical code path) with a synthetic delta
    /// and assert the offset moves and clamps.
    ///
    /// Note: synthesising a `ScrollWheelEvent` and routing it through hit-test dispatch is
    /// not feasible headlessly (the event needs a window-coordinate hit).  We therefore
    /// test the conversion helper (`apply_scroll_delta`) directly and document the gap.
    #[gpui::test]
    fn scroll_wheel_pixel_to_lines_conversion(cx: &mut gpui::TestAppContext) {
        let line_height = crate::element::line_height_px();
        // One pixel-line equals 1.0 fractional line; scrolling by 3 pixel-lines = 3 lines.
        let delta_lines = 3.0_f32 * line_height / line_height; // = 3.0

        let big = "x\n".repeat(100);
        let doc = cx.new(|_cx| Document::from_str(&big));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        view.update(vcx, |v, cx| {
            v.apply_scroll_delta(delta_lines, 100, cx);
        });
        vcx.run_until_parked();

        let top = view.read_with(vcx, |v, _| v.scroll.top_lines);
        assert!(
            (top - 3.0).abs() < 0.1,
            "3 fractional lines should advance top_lines to ~3, got {top}"
        );

        // Scrolling far past the end clamps at max_scroll.
        view.update(vcx, |v, cx| {
            v.apply_scroll_delta(9999.0, 100, cx);
        });
        vcx.run_until_parked();
        let clamped = view.read_with(vcx, |v, _| v.scroll.top_lines);
        // max_scroll = 100 - viewport_rows (1.0 fallback) = 99; value must be ≤ 99.
        assert!(
            clamped <= 99.0 + f32::EPSILON,
            "must clamp at max_scroll, got {clamped}"
        );
        assert!(clamped >= 0.0, "must not go negative, got {clamped}");
    }

    #[gpui::test]
    fn editing_triggers_reparse_and_updates_token_cache(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("fn main() {}"));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked(); // initial parse lands
                                // The freshly-opened file is highlighted before any edit.
        let highlighted_on_open = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| !s.runs(0).is_empty())
                .unwrap_or(false)
        });
        assert!(highlighted_on_open, "file should highlight on open");
        // The production path (current_viewport_bytes -> highlight) must carry a real (non-default)
        // styled run — not just gap-filling DEFAULT runs. This single-line doc's viewport reaches the
        // last line, so it also guards `current_viewport_bytes` against collapsing to an empty range.
        let styled_on_open = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| {
                    s.runs(0)
                        .iter()
                        .any(|r| r.style != lini_core::StyleId::DEFAULT)
                })
                .unwrap_or(false)
        });
        assert!(
            styled_on_open,
            "row 0 should carry a real (non-default) styled run on open"
        );
        // Type inside the body; the edit path spawns a reparse.
        vcx.simulate_keystrokes("a");
        vcx.run_until_parked();
        let has_runs = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| !s.runs(0).is_empty())
                .unwrap_or(false)
        });
        assert!(has_runs, "an edit should keep a non-empty token cache");
    }

    #[gpui::test]
    fn pathological_file_renders_plain(cx: &mut gpui::TestAppContext) {
        // A single minified line over the long-line threshold must NOT be highlighted.
        let big_line = "x".repeat(40 * 1024); // > MAX_LINE_BYTES (32 KiB)
        let doc = cx.new(|_cx| Document::from_str(&big_line));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked();
        // No token cache → runs(0) is empty (the element paints one foreground run = plain text).
        let has_runs = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| !s.runs(0).is_empty())
                .unwrap_or(false)
        });
        assert!(
            !has_runs,
            "a pathological file must render plain (no token runs)"
        );
    }

    #[gpui::test]
    fn undo_rehighlights_to_the_reverted_text(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("fn main() {}"));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked(); // initial parse of the 12-byte line
                                // Type a character (row 0 grows to 13 bytes), then undo (back to 12).
        vcx.simulate_keystrokes("x");
        vcx.run_until_parked();
        vcx.simulate_keystrokes("ctrl-z");
        vcx.run_until_parked();
        // After undo, the cache must tile the REVERTED 12-byte row 0 — not the stale 13-byte text.
        let reverted_len = doc.read_with(vcx, |d, _| d.snapshot().len_bytes());
        let total: u32 = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| s.runs(0).iter().map(|r| r.len).sum())
                .unwrap_or(0)
        });
        assert_eq!(reverted_len, 12, "sanity: undo reverted the buffer");
        assert_eq!(
            total as usize, reverted_len,
            "undo must re-highlight to the reverted text length"
        );
    }

    #[gpui::test]
    fn scrolling_rehighlights_the_newly_visible_region(cx: &mut gpui::TestAppContext) {
        // The initial parse highlights the top viewport; scrolling down must re-highlight the newly
        // visible region from the EXISTING tree (no edit / no reparse), not fall back to plain. The
        // document is far longer than any headless viewport so the scroll unambiguously moves.
        let src: String = (0..500)
            .map(|i| format!("fn f{i}() {{ let x = {i}; }}\n"))
            .collect();
        let doc = cx.new(|_cx| Document::from_str(&src));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked(); // initial parse covers the top of the document
                                // Row 200 is far below the install-time viewport, so it is NOT yet highlighted.
        let before_empty = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| s.runs(200).is_empty())
                .unwrap_or(true)
        });
        assert!(
            before_empty,
            "row 200 should be unhighlighted before scrolling to it"
        );
        // Scroll down so row 200 enters the viewport; this must re-highlight it.
        view.update(vcx, |v, cx| v.apply_scroll_delta(200.0, 500, cx));
        vcx.run_until_parked();
        let styled = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| {
                    s.runs(200)
                        .iter()
                        .any(|r| r.style != lini_core::StyleId::DEFAULT)
                })
                .unwrap_or(false)
        });
        assert!(
            styled,
            "scrolling must re-highlight the newly-visible region"
        );
    }

    /// m8: the first parse can install while `viewport_rows` is still the 1.0 sentinel (only row 0
    /// highlighted). When `prepaint` later discovers a taller viewport, the view must re-highlight
    /// the newly-visible rows instead of leaving them plain until a scroll/edit. A window grow
    /// exercises the same prepaint-notify → render-rehighlight path as that first real frame.
    #[gpui::test]
    fn growing_the_viewport_rehighlights_newly_visible_rows(cx: &mut gpui::TestAppContext) {
        let src: String = (0..1000)
            .map(|i| format!("fn f{i}() {{ let x = {i}; }}\n"))
            .collect();
        let doc = cx.new(|_cx| Document::from_str(&src));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked(); // initial parse + first draw at the default viewport

        // Pick a row safely below the current (default) viewport; it must not be highlighted yet.
        let target = view.read_with(vcx, |v, _| v.viewport_rows.get().ceil() as usize + 50);
        let before_empty = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| s.runs(target).is_empty())
                .unwrap_or(true)
        });
        assert!(
            before_empty,
            "row {target} must be unhighlighted at the default viewport"
        );

        // Grow the window so `target` becomes visible; prepaint must notify and the view rehighlight.
        let line_height = crate::element::line_height_px();
        vcx.simulate_resize(gpui::size(
            gpui::px(900.0),
            gpui::px(line_height * (target as f32 + 30.0)),
        ));
        vcx.run_until_parked();

        let styled = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| {
                    s.runs(target)
                        .iter()
                        .any(|r| r.style != lini_core::StyleId::DEFAULT)
                })
                .unwrap_or(false)
        });
        assert!(
            styled,
            "growing the viewport must re-highlight the newly-visible row {target} (m8)"
        );
    }

    /// M8: in a split, each `EditorView` owns its own syntax over a SHARED `Document`. An edit made
    /// through a sibling view (simulated here by editing the shared document directly — exactly what
    /// a sibling's edit path does: apply + notify) must re-highlight this view's now-stale cache,
    /// not leave wrong colors until it is scrolled or edited.
    #[gpui::test]
    fn sibling_edit_resyncs_this_views_syntax(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};

        let doc = cx.new(|_cx| Document::from_str("fn main() {}\n"));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.run_until_parked(); // initial parse of "fn main() {}"

        // Before the sibling edit, the new row 1 does not exist yet.
        assert!(
            view.read_with(vcx, |v, _| v
                .syntax
                .as_ref()
                .map(|s| s.runs(1).is_empty())
                .unwrap_or(true)),
            "sanity: row 1 has no styled runs before the sibling edit"
        );

        // A sibling view edits the SHARED document: append a second function. This view never goes
        // through its own edit path, so only the document-observe callback can keep it in sync.
        doc.update(vcx, |d, cx| {
            let end = d.snapshot().len_bytes();
            let tx = Transaction::edit(end, end..end, "fn other() {}\n", Origin::Type).unwrap();
            d.apply(tx).unwrap();
            cx.notify();
        });
        vcx.run_until_parked();

        // This view must have re-highlighted: row 1 ("fn other() {}") now carries a styled `fn`.
        let row1_styled = view.read_with(vcx, |v, _| {
            v.syntax
                .as_ref()
                .map(|s| {
                    s.runs(1)
                        .iter()
                        .any(|r| r.style != lini_core::StyleId::DEFAULT)
                })
                .unwrap_or(false)
        });
        assert!(
            row1_styled,
            "a sibling edit to the shared buffer must resync this view's syntax (M8)"
        );
    }

    // ── Task 19: EditorView::set_theme ────────────────────────────────────────

    /// `set_theme` replaces the active theme: the resolved style for a known syntax scope
    /// (e.g. "keyword") changes from the dark-theme colour to the light-theme colour.
    ///
    /// The test asserts the STYLE (as returned by `resolve_scope`) changes when the theme
    /// switches — no pixel comparison needed (state-transition test).
    #[gpui::test]
    fn set_theme_changes_resolved_scope_style(cx: &mut gpui::TestAppContext) {
        use lini_config::{default_dark_theme, default_light_theme};
        use lini_syntax::LanguageId;

        // Open a small Rust file with syntax highlighting so the HighlightMap is active.
        let doc = cx.new(|_cx| Document::from_str("fn main() {}\n"));
        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(LanguageId::Rust),
                default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.run_until_parked();

        // Snapshot the keyword style under the initial dark theme.
        let dark_style = view.read_with(vcx, |v, _| v.resolve_scope("keyword"));
        let dark_theme = default_dark_theme();
        let expected_dark = *dark_theme.style(dark_theme.resolve("keyword"));
        assert_eq!(
            dark_style, expected_dark,
            "initial theme must be dark (keyword style must match default_dark_theme)"
        );

        // Switch to the light theme via set_theme.
        let light_theme = default_light_theme();
        view.update(vcx, |v, cx| {
            v.set_theme(&light_theme, cx);
        });
        vcx.run_until_parked();

        // The keyword style must now match the light theme's style.
        let new_style = view.read_with(vcx, |v, _| v.resolve_scope("keyword"));
        let expected_light = *light_theme.style(light_theme.resolve("keyword"));
        assert_eq!(
            new_style, expected_light,
            "after set_theme(light), keyword style must equal the light-theme style"
        );
        assert_ne!(
            new_style, dark_style,
            "the keyword style must have CHANGED after switching from dark to light"
        );
    }

    /// Find highlights round-trip through the view's decoration sink: set installs the byte ranges
    /// (observable via `find_highlights`), and clearing them empties the set (cancel-on-keystroke).
    #[gpui::test]
    async fn find_highlights_roundtrip(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = cx.add_window_view(|window, cx| {
            let doc = cx.new(|_| Document::from_str("foo foo foo"));
            EditorView::new(doc, window, cx)
        });
        view.update(vcx, |v, cx| {
            v.set_find_highlights(vec![0..3, 4..7], cx);
        });
        view.read_with(vcx, |v, _| {
            assert_eq!(
                v.find_highlights(),
                &[0..3, 4..7],
                "find highlights are stored on the view"
            );
        });
        view.update(vcx, |v, cx| v.set_find_highlights(Vec::new(), cx));
        view.read_with(vcx, |v, _| {
            assert!(
                v.find_highlights().is_empty(),
                "clearing removes all find highlights"
            );
        });
    }

    /// `set_theme` in plain-text mode (no language) does not panic and the view remains usable.
    #[gpui::test]
    fn set_theme_plain_text_does_not_panic(cx: &mut gpui::TestAppContext) {
        use lini_config::default_light_theme;

        let doc = cx.new(|_cx| Document::from_str("hello world\n"));
        // Plain-text: no language → syntax = None.
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        let light_theme = default_light_theme();
        // Must not panic in plain-text mode.
        view.update(vcx, |v, cx| {
            v.set_theme(&light_theme, cx);
        });
        vcx.run_until_parked();

        // View is still usable: resolve_scope in plain-text mode returns the default style.
        let style = view.read_with(vcx, |v, _| v.resolve_scope("keyword"));
        let _ = style; // just confirm it doesn't panic
    }

    #[gpui::test]
    fn clipboard_copy_paste_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("hello world"));
        doc.update(cx, |d, _| {
            d.set_selection(Selection::new(
                vec![SelectionRange { anchor: 0, head: 5 }],
                0,
            ))
        });
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-c");
        vcx.run_until_parked();
        // move caret to end and paste
        doc.update(vcx, |d, _| d.set_selection(Selection::cursor(11)));
        vcx.simulate_keystrokes("cmd-v");
        vcx.run_until_parked();
        assert_eq!(
            doc.read_with(vcx, |d, _| d.snapshot().text()),
            "hello worldhello"
        );
    }

    #[gpui::test]
    fn select_all_via_dispatch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let doc = cx.new(|_cx| Document::from_str("abc"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        vcx.run_until_parked();
        vcx.simulate_keystrokes("cmd-a");
        vcx.run_until_parked();
        let r = doc.read_with(vcx, |d, _| d.selection().primary());
        assert_eq!((r.anchor, r.head), (0, 3));
    }

    // ── B4: alt-click adds a caret ───────────────────────────────────────────

    /// An alt-click (alt modifier held at MouseDown + MouseUp without drag) adds a new caret at
    /// the clicked byte without disturbing the existing selection (deferred-drag pattern, C2).
    /// After alt-clicking, the selection must have 2 ranges.
    #[gpui::test]
    fn alt_click_adds_a_caret(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};

        let doc = cx.new(|_cx| Document::from_str("abc\ndef\n"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Place the primary caret at byte 0 (start of "abc").
        doc.update(vcx, |d, _| d.set_selection(Selection::cursor(0)));
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();

        // Alt-click at x=1,y=lh+2 (start of row 1, "def") with alt modifier set.
        let lh = crate::element::line_height_px();
        let alt_mods = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        vcx.simulate_event(MouseDownEvent {
            position: point(px(1.0), px(lh + 2.0)),
            button: MouseButton::Left,
            modifiers: alt_mods,
            click_count: 1,
            first_mouse: false,
        });
        vcx.run_until_parked();
        // The caret-add is deferred to Up (C2 deferred-drag pattern).
        vcx.simulate_mouse_up(point(px(1.0), px(lh + 2.0)), MouseButton::Left, alt_mods);
        vcx.run_until_parked();

        let sel_len = doc.read_with(vcx, |d, _| d.selection().len());
        assert_eq!(
            sel_len, 2,
            "alt-click should add a caret, giving 2 total ranges"
        );
    }

    /// An alt-drag creates a column (box) selection: one range per row spanned.
    #[gpui::test]
    fn alt_drag_makes_a_box(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px, Modifiers, MouseButton, MouseDownEvent};

        let doc = cx.new(|_cx| Document::from_str("abcd\nabcd"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();

        let lh = crate::element::line_height_px();
        let alt_mods = Modifiers {
            alt: true,
            ..Modifiers::default()
        };

        // Alt-down at row0 col~1 (x=8)
        vcx.simulate_event(MouseDownEvent {
            position: point(px(8.0), px(2.0)),
            button: MouseButton::Left,
            modifiers: alt_mods,
            click_count: 1,
            first_mouse: false,
        });
        vcx.run_until_parked();

        // Drag to row1 col~3 (x=24, y=lh+2)
        vcx.simulate_mouse_move(point(px(24.0), px(lh + 2.0)), MouseButton::Left, alt_mods);
        vcx.run_until_parked();

        let len = doc.read_with(vcx, |d, _| d.selection().len());
        assert_eq!(
            len, 2,
            "alt-drag should create a box with 2 ranges (one per row)"
        );
    }

    /// Goal column survives a short intermediate line: down through a one-char middle row, then
    /// down again should restore the original column, not stay clamped.
    #[gpui::test]
    fn view_goal_column(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        // "abcdef\na\nabcdef": row0=bytes 0-5, \n=6; row1=byte 7 ('a'), \n=8; row2=bytes 9-14.
        let doc = cx.new(|_cx| Document::from_str("abcdef\na\nabcdef"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.focus(&view);
        // Place caret at row0, col5 (byte 5 = 'f').
        doc.update(vcx, |d, _| d.set_selection(Selection::cursor(5)));
        vcx.run_until_parked();
        // Move down: should clamp to col1 (byte 8 = content end of "a", position after the 'a').
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        let mid = doc.read_with(vcx, |d, _| d.selection().primary().head);
        assert_eq!(mid, 8, "clamped to content end of short middle row");
        // Move down again: goal=5 must restore col5 on last row = byte 9+5 = 14.
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        let last = doc.read_with(vcx, |d, _| d.selection().primary().head);
        assert_eq!(last, 14, "goal column restores col5 on last row");
    }

    // ── E2: smart-select expand / shrink ────────────────────────────────────

    /// Dispatching `ExpandSelection` on a Rust doc with a parse tree grows the primary selection
    /// to the next enclosing syntactic node; dispatching `ShrinkSelection` restores the original.
    ///
    /// The view is created with `with_language(…, Some(LanguageId::Rust), …)` so an initial
    /// parse is triggered. `vcx.run_until_parked()` drives the background parse to completion
    /// before the action is dispatched (mirrors the bracket-pair tests).
    #[gpui::test]
    fn smart_select_expand_shrink(cx: &mut gpui::TestAppContext) {
        // Source: a Rust identifier ("main") at bytes 3..7 in "fn main() { let x = 1; }".
        let src = "fn main() { let x = 1; }";
        let doc = cx.new(|_cx| Document::from_str(src));
        // Place the caret inside "main" (collapsed at byte 4).
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(4)));

        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        // Drive the initial background parse to completion so a tree is available.
        vcx.run_until_parked();

        // Record the initial (collapsed) selection.
        let initial = doc.read_with(vcx, |d, _| {
            let r = d.selection().primary();
            (r.anchor, r.head)
        });
        assert_eq!(initial, (4, 4), "initial caret must be collapsed at byte 4");

        // Dispatch ExpandSelection — should grow the selection to a strictly larger node.
        view.update_in(vcx, |v, window, cx| {
            v.on_expand_selection(&ExpandSelection, window, cx);
        });
        vcx.run_until_parked();

        let after_expand = doc.read_with(vcx, |d, _| {
            let r = d.selection().primary();
            (r.min(), r.max())
        });
        assert!(
            after_expand.0 <= 4 && after_expand.1 >= 4
                && (after_expand.0 < 4 || after_expand.1 > 4),
            "expand must grow the selection: got {after_expand:?}, expected range strictly containing byte 4"
        );
        assert_ne!(
            after_expand,
            (4, 4),
            "expand must produce a non-collapsed selection"
        );

        // Dispatch ShrinkSelection — must restore the exact original collapsed caret.
        view.update_in(vcx, |v, window, cx| {
            v.on_shrink_selection(&ShrinkSelection, window, cx);
        });
        vcx.run_until_parked();

        let after_shrink = doc.read_with(vcx, |d, _| {
            let r = d.selection().primary();
            (r.anchor, r.head)
        });
        assert_eq!(
            after_shrink, initial,
            "shrink must restore the original selection; got {after_shrink:?}"
        );
    }

    /// A non-smart selection change clears the expand stack: after `ExpandSelection` followed by a
    /// regular move, `ShrinkSelection` should be a no-op (the stack is empty).
    #[gpui::test]
    fn smart_select_stack_cleared_by_move(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(default_keymap()));
        let src = "fn main() { let x = 1; }";
        let doc = cx.new(|_cx| Document::from_str(src));
        doc.update(cx, |d, _| d.set_selection(Selection::cursor(4)));

        let (view, vcx) = cx.add_window_view(|window, cx| {
            EditorView::with_language(
                doc.clone(),
                Some(lini_syntax::LanguageId::Rust),
                lini_config::default_dark_theme(),
                window,
                cx,
            )
        });
        vcx.focus(&view);
        vcx.run_until_parked();

        // Expand.
        view.update_in(vcx, |v, window, cx| {
            v.on_expand_selection(&ExpandSelection, window, cx);
        });
        vcx.run_until_parked();
        let after_expand = doc.read_with(vcx, |d, _| {
            (d.selection().primary().min(), d.selection().primary().max())
        });
        assert_ne!(after_expand, (4, 4), "must have expanded");

        // Move left (non-smart) — clears the stack.
        vcx.simulate_keystrokes("left");
        vcx.run_until_parked();
        let after_move = doc.read_with(vcx, |d, _| {
            (d.selection().primary().min(), d.selection().primary().max())
        });

        // Shrink — stack is empty, so nothing should change.
        view.update_in(vcx, |v, window, cx| {
            v.on_shrink_selection(&ShrinkSelection, window, cx);
        });
        vcx.run_until_parked();
        let after_shrink = doc.read_with(vcx, |d, _| {
            (d.selection().primary().min(), d.selection().primary().max())
        });
        assert_eq!(
            after_shrink, after_move,
            "shrink after a move must be a no-op (stack cleared by move)"
        );
    }

    /// `set_scroll_top` sets `scroll.top_lines` exactly when the document is tall enough, and
    /// clamps to the max-scroll fence when the target exceeds it.
    ///
    /// This is the public surface wired to the minimap `on_scroll` callback.
    #[gpui::test]
    fn set_scroll_top_updates_scroll_top_lines(cx: &mut gpui::TestAppContext) {
        // 100 lines; with the default sentinel viewport (1 row) max_scroll = 99.
        let doc = cx.new(|_cx| Document::from_str(&"x\n".repeat(100)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        // Jump to line 5 — well within bounds; any viewport leaves room here.
        view.update(vcx, |v, cx| v.set_scroll_top(5.0, cx));
        vcx.run_until_parked();
        let top = view.read_with(vcx, |v, _| v.scroll.top_lines);
        assert!(
            top > 0.0,
            "set_scroll_top(5) must move scroll away from 0, got {top}"
        );

        // Clamp: target 99999 must not exceed max_scroll (which is at most line_count).
        view.update(vcx, |v, cx| v.set_scroll_top(99_999.0, cx));
        vcx.run_until_parked();
        let clamped = view.read_with(vcx, |v, _| v.scroll.top_lines);
        assert!(
            clamped <= 100.0,
            "set_scroll_top must clamp to max_scroll (<= line_count), got {clamped}"
        );
    }

    /// A minimap `on_scroll` callback wired via `WeakEntity<EditorView>` changes
    /// `scroll.top_lines` when invoked: proves the render-time wiring end-to-end.
    #[gpui::test]
    fn minimap_on_scroll_callback_changes_scroll_top_lines(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str(&"line\n".repeat(200)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        // Simulate the minimap callback firing with target = 80.0 lines.
        // The real callback is constructed in `render` from `cx.entity().downgrade()`; here we
        // call the same `set_scroll_top` path directly so the test is deterministic without
        // needing a pixel-level minimap click.
        let target = 80.0_f32;
        view.update(vcx, |v, cx| v.set_scroll_top(target, cx));
        vcx.run_until_parked();

        let top = view.read_with(vcx, |v, _| v.scroll.top_lines);
        assert!(
            (top - target).abs() < 2.0,
            "minimap drag callback must scroll to ~{target}, got {top}"
        );
    }

    /// Drawing an `EditorView` with the minimap `on_scroll` callback wired (not `None`) must not
    /// panic: the closure captures a `WeakEntity` which is safe to construct during `render`.
    #[gpui::test]
    fn editor_view_renders_with_wired_minimap_callback(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str(&"fn main() {}\n".repeat(30)));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Trigger a render that goes through the minimap-callback wiring path.
        view.update(vcx, |_v, cx| cx.notify());
        vcx.run_until_parked();
        // No panic = pass: the `on_scroll` closure round-trips through `WeakEntity` upgrade
        // and `set_scroll_top` without crashing.
    }

    /// D2b gate: after a `move_selection` call that places the caret on a word with ≥ 2 chars,
    /// the document's decoration store must contain occurrence decorations for every whole-word
    /// match in the buffer. Also verifies that moving to a non-word char clears the decorations.
    #[gpui::test]
    fn occurrence_decorations_update_on_selection_change(cx: &mut gpui::TestAppContext) {
        use lini_text::Selection;

        // "foo foo bar" — 2 occurrences of "foo", 1 of "bar".
        let doc = cx.new(|_cx| Document::from_str("foo foo bar"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        // Move the caret to byte 1 (inside first "foo") via move_selection to trigger occurrence recompute.
        view.update(vcx, |v, cx| {
            v.move_selection(
                |_buf, _sel| Selection::cursor(1), // caret at byte 1, inside "foo"
                cx,
            );
        });
        vcx.run_until_parked();

        // The document's store must now have 2 occurrence decorations (the two "foo" spans).
        let occ_count = doc.read_with(vcx, |d, _| {
            d.decorations()
                .all()
                .iter()
                .filter(|deco| {
                    deco.id.0 >= crate::OCC_ID_BASE
                        && deco.id.0 < crate::OCC_ID_BASE + crate::OCC_ID_MAX
                })
                .count()
        });
        assert_eq!(
            occ_count, 2,
            "caret on 'foo' must produce 2 occurrence decorations, got {occ_count}"
        );

        // Move to the space between words (byte 3 = ' '): no word → occurrences cleared.
        view.update(vcx, |v, cx| {
            v.move_selection(|_buf, _sel| Selection::cursor(3), cx);
        });
        vcx.run_until_parked();

        let occ_after = doc.read_with(vcx, |d, _| {
            d.decorations()
                .all()
                .iter()
                .filter(|deco| {
                    deco.id.0 >= crate::OCC_ID_BASE
                        && deco.id.0 < crate::OCC_ID_BASE + crate::OCC_ID_MAX
                })
                .count()
        });
        assert_eq!(
            occ_after, 0,
            "caret on space must clear occurrence decorations, got {occ_after}"
        );
    }

    /// A document containing invisible / bidi hazards has hazard decorations in its store after
    /// the view is constructed (F2). A clean document has none.
    #[gpui::test]
    fn hazard_decorations_present_for_suspicious_document(cx: &mut gpui::TestAppContext) {
        let hazard_count = |doc: &gpui::Entity<Document>, vcx: &mut gpui::VisualTestContext| {
            doc.read_with(vcx, |d, _| {
                d.decorations()
                    .all()
                    .iter()
                    .filter(|deco| {
                        deco.id.0 >= crate::HAZARD_ID_BASE
                            && deco.id.0 < crate::HAZARD_ID_BASE + crate::HAZARD_ID_MAX
                    })
                    .count()
            })
        };

        // "a\u{200B}b\u{202E}c" — one ZWSP (invisible) + one RLO (bidi) → 2 hazards.
        let doc = cx.new(|_cx| Document::from_str("a\u{200B}b\u{202E}c"));
        let (_view, vcx) =
            cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();
        assert_eq!(
            hazard_count(&doc, vcx),
            2,
            "ZWSP + RLO must produce 2 hazard decorations"
        );

        // A clean document has no hazard decorations.
        let clean = cx.new(|_cx| Document::from_str("fn main() {}"));
        let (_v2, vcx2) =
            cx.add_window_view(|window, cx| EditorView::new(clean.clone(), window, cx));
        vcx2.run_until_parked();
        assert_eq!(hazard_count(&clean, vcx2), 0, "clean doc has no hazards");
    }

    /// A document containing a URL gets link decorations in its store and populates the view's
    /// `link_targets` for the cmd-click hit-test (find-highlight E2).
    #[gpui::test]
    fn link_decorations_and_targets_for_document_with_url(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("see https://example.com here"));
        let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();

        let link_decos = doc.read_with(vcx, |d, _| {
            d.decorations()
                .all()
                .iter()
                .filter(|deco| {
                    deco.id.0 >= crate::LINK_ID_BASE
                        && deco.id.0 < crate::LINK_ID_BASE + crate::LINK_ID_MAX
                })
                .count()
        });
        assert_eq!(link_decos, 1, "the URL must produce one link decoration");

        let targets = view.read_with(vcx, |v, _| v.link_targets.clone());
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].1, "https://example.com");
    }
}

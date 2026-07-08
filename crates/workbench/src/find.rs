//! `find` — buffer-local find (⌘F, spec §3.5, P6-D5/D12).
//!
//! `FindState` computes match byte-ranges over the ACTIVE buffer's text (no project walk —
//! that is ⌘⇧F from Phase 5), reusing `lini_search`'s `Query`/`QueryKind` literal+regex
//! semantics over one in-memory string. It tracks next/prev with wraparound and the match
//! count. `FindView` (Task C5) drives it from keystrokes and paints highlights through the
//! editor's decoration path.

use std::ops::Range;

use lini_search::{Query, QueryKind};
use thiserror::Error;

/// Errors from compiling/running a buffer-local find query.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FindError {
    /// The regex query did not compile.
    #[error("invalid find regex: {0}")]
    Regex(String),
}

/// Buffer-local find state: the ordered match ranges + the active match index.
#[derive(Debug, Clone, Default)]
pub struct FindState {
    /// Match byte ranges in ascending start order; empty when there is no query/no match.
    matches: Vec<Range<usize>>,
    /// Index of the active match within `matches`, or `None` when `matches` is empty.
    active: Option<usize>,
}

impl FindState {
    /// An empty find state (no query run yet).
    pub fn new() -> Self {
        Self::default()
    }

    /// Recompute the matches of `query` over `text`. On success the active match is reset to
    /// the first match at-or-after `cursor` (so ⌘F from the caret jumps forward naturally),
    /// wrapping to 0 if none follow the caret. A `Word` query wraps the escaped pattern in
    /// `\b...\b` word-boundary anchors.
    ///
    /// When `scope` is `Some(range)`, only matches fully contained within that byte range are
    /// kept — this is used for "replace in selection" (spec FH-D3).
    pub fn search(
        &mut self,
        text: &str,
        query: &Query,
        cursor: usize,
        scope: Option<Range<usize>>,
    ) -> Result<(), FindError> {
        let re = build_regex(query)?;
        let mut matches: Vec<Range<usize>> = re
            .find_iter(text)
            .filter(|m| m.start() != m.end()) // skip zero-width hits (e.g. `x*`)
            .map(|m| m.start()..m.end())
            .filter(|r| {
                scope
                    .as_ref()
                    .is_none_or(|sc| r.start >= sc.start && r.end <= sc.end)
            })
            .collect();
        matches.sort_by_key(|r| r.start);
        self.active = if matches.is_empty() {
            None
        } else {
            Some(matches.iter().position(|r| r.start >= cursor).unwrap_or(0))
        };
        self.matches = matches;
        Ok(())
    }

    /// All (range, replacement-text) edits for a replace-all, emitted **right-to-left** so
    /// earlier byte offsets stay valid inside a single `Transaction` (spec FH-D3). Capture
    /// groups in `replace` are expanded via [`regex::Captures::expand`].
    ///
    /// When `preserve_case` is `true` each replacement text is case-shaped to match the
    /// captured text (all-upper / all-lower / Title / unchanged) via
    /// [`lini_text::apply_case_of`].
    pub fn replacements_all(
        &self,
        text: &str,
        query: &Query,
        replace: &str,
        preserve_case: bool,
    ) -> Vec<(Range<usize>, String)> {
        let re = match build_regex(query) {
            Ok(r) => r,
            Err(_) => return Vec::new(),
        };
        self.matches
            .iter()
            .rev()
            .filter_map(|r| {
                let slice = &text[r.clone()];
                let caps = re.captures(slice)?;
                let mut buf = String::new();
                caps.expand(replace, &mut buf);
                let final_text = if preserve_case {
                    lini_text::apply_case_of(slice, &buf)
                } else {
                    buf
                };
                Some((r.clone(), final_text))
            })
            .collect()
    }

    /// The active match's (range, replacement-text), or `None` when there is no active match or
    /// the regex does not capture.
    pub fn replacement_at_active(
        &self,
        text: &str,
        query: &Query,
        replace: &str,
        preserve_case: bool,
    ) -> Option<(Range<usize>, String)> {
        let r = self.active_match()?;
        let re = build_regex(query).ok()?;
        let slice = &text[r.clone()];
        let caps = re.captures(slice)?;
        let mut buf = String::new();
        caps.expand(replace, &mut buf);
        let final_text = if preserve_case {
            lini_text::apply_case_of(slice, &buf)
        } else {
            buf
        };
        Some((r, final_text))
    }

    /// Clear all matches (find bar closed / query emptied).
    pub fn clear(&mut self) {
        self.matches.clear();
        self.active = None;
    }

    /// Total match count.
    pub fn count(&self) -> usize {
        self.matches.len()
    }

    /// All match ranges (for the decoration/highlight pass).
    pub fn matches(&self) -> &[Range<usize>] {
        &self.matches
    }

    /// The active match range, if any.
    pub fn active_match(&self) -> Option<Range<usize>> {
        self.active.and_then(|i| self.matches.get(i).cloned())
    }

    /// The 1-based active-match ordinal for the `"3 of 7"` readout, or `None` when empty.
    pub fn active_ordinal(&self) -> Option<usize> {
        self.active.map(|i| i + 1)
    }

    /// Advance to the next match (wraparound). No-op when there are no matches.
    pub fn next(&mut self) {
        if let Some(i) = self.active {
            self.active = Some((i + 1) % self.matches.len());
        }
    }

    /// Step to the previous match (wraparound). No-op when there are no matches.
    pub fn prev(&mut self) {
        if let Some(i) = self.active {
            self.active = Some((i + self.matches.len() - 1) % self.matches.len());
        }
    }
}

/// Compile a `regex::Regex` for a buffer-local query: `Literal` is escaped, `Word` is escaped
/// and wrapped in `\b...\b` word-boundary anchors, `Regex` is used verbatim; case-insensitive
/// to mirror the search panel's default (D9 parity).
fn build_regex(query: &Query) -> Result<regex::Regex, FindError> {
    let body = match query.kind {
        QueryKind::Literal => regex::escape(&query.pattern),
        QueryKind::Word => format!(r"\b{}\b", regex::escape(&query.pattern)),
        QueryKind::Regex => query.pattern.clone(),
    };
    regex::RegexBuilder::new(&body)
        .case_insensitive(true)
        .build()
        .map_err(|e| FindError::Regex(e.to_string()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    fn lit(p: &str) -> Query {
        Query {
            pattern: p.into(),
            kind: QueryKind::Literal,
        }
    }

    #[test]
    fn literal_find_collects_all_ranges_in_order() {
        let mut s = FindState::new();
        let text = "needle and needle and Needle";
        s.search(text, &lit("needle"), 0, None).unwrap();
        assert_eq!(s.count(), 3, "case-insensitive: 'Needle' counts too");
        assert_eq!(
            s.matches(),
            &[0..6, 11..17, 22..28],
            "ranges are ascending byte offsets"
        );
        assert_eq!(
            s.active_ordinal(),
            Some(1),
            "first match active from cursor 0"
        );
    }

    #[test]
    fn next_prev_wrap_around() {
        let mut s = FindState::new();
        s.search("a a a", &lit("a"), 0, None).unwrap();
        assert_eq!(s.active_ordinal(), Some(1));
        s.next();
        assert_eq!(s.active_ordinal(), Some(2));
        s.next();
        s.next(); // 3 → wrap → 1
        assert_eq!(s.active_ordinal(), Some(1));
        s.prev(); // wrap back → 3
        assert_eq!(s.active_ordinal(), Some(3));
    }

    #[test]
    fn search_from_cursor_picks_first_match_at_or_after() {
        let mut s = FindState::new();
        // matches at 0, 4, 8; cursor at 5 → first at-or-after is the one starting at 8.
        s.search(
            "xx  xx  xx",
            &Query {
                pattern: "xx".into(),
                kind: QueryKind::Literal,
            },
            5,
            None,
        )
        .unwrap();
        assert_eq!(s.active_match(), Some(8..10));
    }

    #[test]
    fn regex_query_matches_and_bad_regex_errors() {
        let mut s = FindState::new();
        s.search(
            "a1 b2 c3",
            &Query {
                pattern: r"[a-z]\d".into(),
                kind: QueryKind::Regex,
            },
            0,
            None,
        )
        .unwrap();
        assert_eq!(s.count(), 3);
        let err = s.search(
            "x",
            &Query {
                pattern: "(".into(),
                kind: QueryKind::Regex,
            },
            0,
            None,
        );
        assert!(
            matches!(err, Err(FindError::Regex(_))),
            "an unbalanced regex errors, no panic"
        );
    }

    #[test]
    fn no_match_clears_active() {
        let mut s = FindState::new();
        s.search("hello", &lit("zzz"), 0, None).unwrap();
        assert_eq!(s.count(), 0);
        assert_eq!(s.active_match(), None);
        assert_eq!(s.active_ordinal(), None);
    }

    #[test]
    fn word_query_treated_as_literal_escape() {
        let mut s = FindState::new();
        // "." in a Word query should be escaped (literal dot), not "any char".
        s.search(
            "a.b axb",
            &Query {
                pattern: "a.b".into(),
                kind: QueryKind::Word,
            },
            0,
            None,
        )
        .unwrap();
        assert_eq!(
            s.count(),
            1,
            "Word query escapes the dot; 'axb' must not match"
        );
        assert_eq!(s.active_match(), Some(0..3));
    }

    #[test]
    fn clear_resets_all_state() {
        let mut s = FindState::new();
        s.search("hello world", &lit("hello"), 0, None).unwrap();
        assert_eq!(s.count(), 1);
        s.clear();
        assert_eq!(s.count(), 0);
        assert_eq!(s.matches(), &[] as &[std::ops::Range<usize>]);
        assert_eq!(s.active_match(), None);
        assert_eq!(s.active_ordinal(), None);
    }

    #[test]
    fn next_and_prev_no_op_when_empty() {
        let mut s = FindState::new();
        s.next(); // must not panic
        s.prev(); // must not panic
        assert_eq!(s.active_ordinal(), None);
    }

    #[test]
    fn zero_width_matches_skipped() {
        let mut s = FindState::new();
        // "x*" matches zero-width between every char; only the "xx" at byte 0 has width > 0.
        s.search(
            "xx y",
            &Query {
                pattern: "x*".into(),
                kind: QueryKind::Regex,
            },
            0,
            None,
        )
        .unwrap();
        for r in s.matches() {
            assert!(r.start != r.end, "zero-width hit leaked through: {r:?}");
        }
    }

    #[test]
    fn cursor_past_all_matches_wraps_to_first() {
        let mut s = FindState::new();
        // matches at 0..2 and 3..5; cursor at 10 (past end) → wraps to first
        s.search("ab ab", &lit("ab"), 10, None).unwrap();
        assert_eq!(
            s.active_ordinal(),
            Some(1),
            "cursor past all matches wraps to index 0"
        );
    }

    #[test]
    fn case_insensitive_regex() {
        let mut s = FindState::new();
        s.search(
            "Hello WORLD hello world",
            &Query {
                pattern: "hello".into(),
                kind: QueryKind::Regex,
            },
            0,
            None,
        )
        .unwrap();
        assert_eq!(
            s.count(),
            2,
            "case-insensitive regex: both Hello and hello match"
        );
    }

    #[test]
    fn replace_all_edits_are_right_to_left_with_capture_groups() {
        let mut s = FindState::new();
        let text = "a1 b2 c3";
        let q = Query {
            pattern: r"([a-z])(\d)".into(),
            kind: QueryKind::Regex,
        };
        s.search(text, &q, 0, None).unwrap();
        let edits = s.replacements_all(text, &q, "$2$1", false);
        // three matches, emitted right-to-left so earlier byte offsets stay valid.
        assert_eq!(edits.len(), 3);
        assert!(
            edits[0].0.start > edits[1].0.start,
            "right-to-left ordering"
        );
        assert_eq!(edits[2].1, "1a", "capture-group swap on the first match");
    }

    #[test]
    fn scope_clips_matches_to_selection() {
        let mut s = FindState::new();
        s.search("aa aa aa", &lit("aa"), 0, Some(3..8)).unwrap();
        assert_eq!(s.count(), 2, "only matches fully inside [3,8) count");
    }
}

// ── FindView + FindEvent ─────────────────────────────────────────────────────────

use gpui::{div, prelude::*, Context, EventEmitter, IntoElement, Pixels, Render, Window};

/// Events the find bar emits to its owning pane.
#[derive(Debug, Clone)]
pub enum FindEvent {
    /// The active match moved to this byte range — the pane scrolls/caret-moves to it.
    RevealRange(std::ops::Range<usize>),
    /// The find bar requests its match ranges be highlighted in the editor (decoration path).
    Highlights(Vec<std::ops::Range<usize>>),
    /// The find bar was dismissed (cancel-on-keystroke / Escape) — clear highlights + focus editor.
    Dismissed,
    /// A batch of (range, replacement-text) edits to apply to the active buffer.
    ///
    /// Emitted by [`FindView::replace_active`] (single edit) and [`FindView::replace_all`]
    /// (all matches, right-to-left). The pane wires this to `Buffer::apply` (B4).
    ApplyEdits(Vec<(std::ops::Range<usize>, String)>),
}

/// The per-pane ⌘F find bar over the active buffer.
///
/// Holds a [`FindState`] + the current buffer text snapshot the pane supplies. Recomputes on
/// each query keystroke, emits [`FindEvent::Highlights`]/`RevealRange` so the pane paints
/// matches through the editor's existing decoration path (Task C6) and reveals the active hit.
/// `dismiss` implements cancel-on-keystroke.
pub struct FindView {
    state: FindState,
    query: String,
    regex_mode: bool,
    /// The replacement template (may contain `$1`-style capture-group references).
    replace_query: String,
    /// When `true`, the query is wrapped in `\b...\b` word-boundary anchors.
    whole_word: bool,
    /// When `true`, each replacement text is case-shaped to match the captured text.
    preserve_case: bool,
    /// When `Some`, only matches fully contained within this byte range are kept.
    scope: Option<std::ops::Range<usize>>,
    /// Per-session search history (oldest at front, newest at back).
    history: std::collections::VecDeque<String>,
    /// Index into `history` for up/down navigation (`None` = not navigating).
    history_idx: Option<usize>,
    buffer_text: String,
    cursor: usize,
    open: bool,
    last_error: Option<FindError>,
}

impl FindView {
    /// Build a closed, empty find bar.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            state: FindState::new(),
            query: String::new(),
            regex_mode: false,
            replace_query: String::new(),
            whole_word: false,
            preserve_case: false,
            scope: None,
            history: std::collections::VecDeque::new(),
            history_idx: None,
            buffer_text: String::new(),
            cursor: 0,
            open: false,
            last_error: None,
        }
    }

    /// Whether the bar is currently open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the bar over the active buffer (⌘F). Re-runs the existing query if any.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        self.recompute(cx);
    }

    /// Install the active buffer's text + caret byte offset (the pane calls this on open and
    /// whenever the active editor changes).
    pub fn set_buffer_text(&mut self, text: String, cursor: usize, cx: &mut Context<Self>) {
        self.buffer_text = text;
        self.cursor = cursor;
        self.recompute(cx);
    }

    /// Set the query string and mode (literal vs regex), then recompute.
    pub fn set_query(&mut self, pattern: &str, regex_mode: bool, cx: &mut Context<Self>) {
        self.query = pattern.to_string();
        self.regex_mode = regex_mode;
        self.recompute(cx);
    }

    /// Build the [`Query`] from the current mode flags: `whole_word` takes precedence over
    /// `regex_mode`, which takes precedence over `Literal`.
    fn current_query(&self) -> Query {
        let kind = if self.whole_word {
            QueryKind::Word
        } else if self.regex_mode {
            QueryKind::Regex
        } else {
            QueryKind::Literal
        };
        Query {
            pattern: self.query.clone(),
            kind,
        }
    }

    /// Recompute match state and emit highlights + reveal for the active match.
    fn recompute(&mut self, cx: &mut Context<Self>) {
        if self.query.is_empty() {
            self.state.clear();
            self.last_error = None;
            cx.emit(FindEvent::Highlights(Vec::new()));
            cx.notify();
            return;
        }
        let query = self.current_query();
        let scope = self.scope.clone();
        match self
            .state
            .search(&self.buffer_text, &query, self.cursor, scope)
        {
            Ok(()) => {
                self.last_error = None;
                cx.emit(FindEvent::Highlights(self.state.matches().to_vec()));
                if let Some(r) = self.state.active_match() {
                    cx.emit(FindEvent::RevealRange(r));
                }
            }
            Err(e) => {
                self.state.clear();
                self.last_error = Some(e);
                cx.emit(FindEvent::Highlights(Vec::new()));
            }
        }
        cx.notify();
    }

    /// Move to the next match and reveal it.
    pub fn go_next(&mut self, cx: &mut Context<Self>) {
        self.state.next();
        if let Some(r) = self.state.active_match() {
            cx.emit(FindEvent::RevealRange(r));
        }
        cx.notify();
    }

    /// Move to the previous match and reveal it.
    pub fn go_prev(&mut self, cx: &mut Context<Self>) {
        self.state.prev();
        if let Some(r) = self.state.active_match() {
            cx.emit(FindEvent::RevealRange(r));
        }
        cx.notify();
    }

    /// Dismiss the bar (Escape / cancel-on-keystroke): close, clear matches + highlights.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.state.clear();
        self.query.clear();
        self.last_error = None;
        cx.emit(FindEvent::Highlights(Vec::new()));
        cx.emit(FindEvent::Dismissed);
        cx.notify();
    }

    /// Match count (for the `"N of M"` readout + tests).
    pub fn match_count(&self) -> usize {
        self.state.count()
    }

    /// The 1-based active-match ordinal, or `None`.
    pub fn active_ordinal(&self) -> Option<usize> {
        self.state.active_ordinal()
    }

    /// The last query error, if the current query failed to compile.
    pub fn last_error(&self) -> Option<&FindError> {
        self.last_error.as_ref()
    }

    /// Set the replacement template (may contain `$1`-style capture-group references).
    pub fn set_replace(&mut self, replace: &str, cx: &mut Context<Self>) {
        self.replace_query = replace.to_string();
        cx.notify();
    }

    /// Toggle whole-word matching and recompute.
    pub fn toggle_whole_word(&mut self, cx: &mut Context<Self>) {
        self.whole_word = !self.whole_word;
        self.recompute(cx);
    }

    /// Toggle preserve-case replacement and recompute (match state does not change, but
    /// a `cx.notify()` refreshes any UI indicator).
    pub fn toggle_preserve_case(&mut self, cx: &mut Context<Self>) {
        self.preserve_case = !self.preserve_case;
        cx.notify();
    }

    /// Seed the find bar from a selection: set the query to `text[range]`, set `scope` to
    /// `range`, open the bar, and recompute. Used by `open_find` when the primary selection is
    /// non-empty (B4).
    pub fn seed_from_selection(
        &mut self,
        text: String,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if range.start < range.end && range.end <= text.len() {
            self.query = text[range.clone()].to_string();
            self.scope = Some(range);
        }
        self.buffer_text = text;
        self.open = true;
        self.recompute(cx);
    }

    /// Emit a single-match replacement edit for the active match.
    pub fn replace_active(&mut self, cx: &mut Context<Self>) {
        let q = self.current_query();
        if let Some(edit) = self.state.replacement_at_active(
            &self.buffer_text,
            &q,
            &self.replace_query,
            self.preserve_case,
        ) {
            cx.emit(FindEvent::ApplyEdits(vec![edit]));
        }
    }

    /// Emit all replacement edits (right-to-left) in one batch.
    pub fn replace_all(&mut self, cx: &mut Context<Self>) {
        let q = self.current_query();
        let edits = self.state.replacements_all(
            &self.buffer_text,
            &q,
            &self.replace_query,
            self.preserve_case,
        );
        if !edits.is_empty() {
            cx.emit(FindEvent::ApplyEdits(edits));
        }
    }

    /// Navigate to the previous search history entry (older).
    pub fn history_prev(&mut self, cx: &mut Context<Self>) {
        if self.history.is_empty() {
            return;
        }
        let new_idx = match self.history_idx {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.history_idx = Some(new_idx);
        if let Some(entry) = self.history.get(new_idx) {
            self.query = entry.clone();
            self.recompute(cx);
        }
    }

    /// Navigate to the next search history entry (newer).
    pub fn history_next(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.history_idx else { return };
        let next = idx + 1;
        if next >= self.history.len() {
            self.history_idx = None;
            self.query.clear();
            self.recompute(cx);
        } else {
            self.history_idx = Some(next);
            if let Some(entry) = self.history.get(next) {
                self.query = entry.clone();
                self.recompute(cx);
            }
        }
    }

    /// The `"3 of 7"` / `"No results"` readout string.
    fn readout(&self) -> String {
        match (self.active_ordinal(), self.match_count()) {
            (Some(i), n) => format!("{i} of {n}"),
            (None, _) => "No results".to_string(),
        }
    }
}

impl EventEmitter<FindEvent> for FindView {}

impl Render for FindView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("find-bar")
            .h(Pixels::from(28.0))
            .w_full()
            .px(Pixels::from(6.0))
            .child(div().child(self.readout()))
    }
}

#[cfg(test)]
mod view_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn find_view_drives_state_and_count(cx: &mut TestAppContext) {
        let (view, vcx) = cx.add_window_view(|_w, c| FindView::new(c));

        // Set the buffer text + query through the view; it recomputes match state.
        view.update(vcx, |v, cx| {
            v.set_buffer_text("foo foo foo".into(), 0, cx);
            v.set_query("foo", false, cx); // literal
        });
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert_eq!(v.match_count(), 3, "three literal matches in the buffer");
            assert_eq!(v.active_ordinal(), Some(1));
        });

        // next() advances the active match (the readout reflects it).
        view.update(vcx, |v, cx| v.go_next(cx));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| assert_eq!(v.active_ordinal(), Some(2)));

        // Cancel-on-keystroke: dismiss closes the bar and clears matches.
        view.update(vcx, |v, cx| v.dismiss(cx));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert!(!v.is_open(), "the find bar is closed after dismiss");
            assert_eq!(v.match_count(), 0, "matches cleared on dismiss");
        });
    }

    #[gpui::test]
    fn find_view_regex_toggle_and_bad_regex_is_non_fatal(cx: &mut TestAppContext) {
        let (view, vcx) = cx.add_window_view(|_w, c| FindView::new(c));
        view.update(vcx, |v, cx| {
            v.set_buffer_text("a1 b2".into(), 0, cx);
            v.set_query(r"[a-z]\d", true, cx); // regex mode
        });
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| assert_eq!(v.match_count(), 2));

        // A malformed regex must NOT panic; it clears matches and records the error.
        view.update(vcx, |v, cx| v.set_query("(", true, cx));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            assert_eq!(
                v.match_count(),
                0,
                "a bad regex yields zero matches, no panic"
            );
            assert!(
                v.last_error().is_some(),
                "the regex error is surfaced, not swallowed"
            );
        });
    }

    #[gpui::test]
    fn replace_all_emits_apply_edits(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = cx.add_window_view(|_w, c| FindView::new(c));
        let edits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = edits.clone();
        view.update(vcx, |v, cx| {
            v.set_buffer_text("foo foo".into(), 0, cx);
            v.set_query("foo", false, cx);
            v.set_replace("bar", cx);
        });
        let _sub = view.update(vcx, |_v, cx| {
            cx.subscribe(&view, move |_, _, e: &FindEvent, _| {
                if let FindEvent::ApplyEdits(es) = e {
                    *sink.borrow_mut() = es.clone();
                }
            })
        });
        view.update(vcx, |v, cx| v.replace_all(cx));
        vcx.run_until_parked();
        assert_eq!(
            edits.borrow().len(),
            2,
            "two replacements emitted for 'foo foo'"
        );
    }
}

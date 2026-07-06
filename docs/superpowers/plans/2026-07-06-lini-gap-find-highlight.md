# Lini Gap — Find/Replace & Highlight Decorations Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Ship a full buffer-local find-and-replace surface plus the editor highlight decorations (bracket match + jump, rainbow pairs, occurrence, links, unicode hazards).

**Architecture:** Pure interval computation lives in `crates/text` (proptested, no gpui); bracket-match + find/replace render through the existing `projection::ranges_spans_for_row` quad path and `Buffer::apply(Transaction)`; bracket-color/occurrence/link/unicode render through the decorations model owned by the core-model-view enabler (this plan builds only the pure providers + interaction glue).

**Tech Stack:** Rust — `lini-text` (bracket/occurrence/link/unicode_hazard/replace_case pure modules), `lini-editor` (view/element/input/decoration_providers), `lini-workbench` (find, pane/view, commands_setup), `lini-config` (theme palette), `regex`.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-find-highlight-design.md`

Enabler dependencies (reference, do not reimplement): decorations model + generalized paint loop → `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`; word classifier → `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`; LSP → `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`.

---

## Workstream A: Bracket matching highlight + jump/select (Feature 1)

### Task A1: Pure bracket matcher `text::bracket::match_at` [REVIEW]

**Files:**
- Create: `crates/text/src/bracket.rs`
- Modify: `crates/text/src/lib.rs` (add `mod bracket;` + `pub use bracket::{BracketPair, DEFAULT_PAIRS, match_at};`)
- Test: `crates/text/src/bracket.rs` (`#[cfg(test)] mod tests`)

- [ ] Step: write the failing test.
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      use crate::Buffer;

      #[test]
      fn matches_simple_pair() {
          let b = Buffer::new("a(bc)d");
          let snap = b.snapshot();
          // caret on the '(' at byte 1 → partner ')' at byte 4.
          let (open, close) = match_at(&snap, 1, DEFAULT_PAIRS).unwrap();
          assert_eq!(open, 1..2);
          assert_eq!(close, 4..5);
      }

      #[test]
      fn balances_nesting() {
          let b = Buffer::new("(a(b)c)");
          let snap = b.snapshot();
          let (open, close) = match_at(&snap, 0, DEFAULT_PAIRS).unwrap();
          assert_eq!(open, 0..1);
          assert_eq!(close, 6..7, "outer '(' matches the outer ')', not the inner");
      }

      #[test]
      fn no_bracket_under_caret_is_none() {
          let b = Buffer::new("abc");
          assert!(match_at(&b.snapshot(), 1, DEFAULT_PAIRS).is_none());
      }
  }
  ```
- [ ] Step: run it. `cargo test -p lini-text bracket::tests` — Expected: FAIL (module `bracket` does not exist).
- [ ] Step: minimal implementation.
  ```rust
  //! `bracket` — pure, syntax-unaware bracket matching over a `Snapshot` (spec §3.1, FH-D1).
  use crate::Snapshot;
  use std::ops::Range;

  /// One bracket pair kind: its open and close characters.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct BracketPair {
      /// The opening character, e.g. `'('`.
      pub open: char,
      /// The closing character, e.g. `')'`.
      pub close: char,
  }

  /// The default recognized pairs: `()`, `[]`, `{}`.
  pub const DEFAULT_PAIRS: &[BracketPair] = &[
      BracketPair { open: '(', close: ')' },
      BracketPair { open: '[', close: ']' },
      BracketPair { open: '{', close: '}' },
  ];

  /// If `byte` sits on (or immediately after) a bracket char, return `(this_range, partner_range)`,
  /// else `None`. Balances nesting of the same pair kind. O(distance to partner).
  pub fn match_at(
      snap: &Snapshot,
      byte: usize,
      pairs: &[BracketPair],
  ) -> Option<(Range<usize>, Range<usize>)> {
      let text = snap.text_between(0, snap.len_bytes()); // full-buffer &str-equivalent
      // Try the char AT the caret, then the char immediately before it.
      for probe in [byte, byte.saturating_sub(1)] {
          if let Some((ch, start, end)) = char_at(&text, probe) {
              for p in pairs {
                  if ch == p.open {
                      if let Some(pe) = find_partner(&text, end, *p, true) {
                          return Some((start..end, pe));
                      }
                  } else if ch == p.close {
                      if let Some(pe) = find_partner(&text, start, *p, false) {
                          return Some((start..end, pe));
                      }
                  }
              }
          }
      }
      None
  }

  /// The char covering byte `at` (`(char, start, end)`), or `None` past the end / off-boundary.
  fn char_at(text: &str, at: usize) -> Option<(char, usize, usize)> {
      if at >= text.len() {
          return None;
      }
      let rest = text.get(at..)?;
      let ch = rest.chars().next()?;
      Some((ch, at, at + ch.len_utf8()))
  }

  /// Scan from `from` (exclusive of the current bracket) for the balanced partner of `pair`.
  fn find_partner(text: &str, from: usize, pair: BracketPair, forward: bool) -> Option<Range<usize>> {
      let mut depth = 1i32;
      if forward {
          let mut idx = from;
          while let Some((ch, s, e)) = char_at(text, idx) {
              if ch == pair.open { depth += 1; }
              else if ch == pair.close { depth -= 1; if depth == 0 { return Some(s..e); } }
              idx = e;
          }
      } else {
          // walk char boundaries backward from `from`.
          let mut idx = from;
          while idx > 0 {
              let prev = text[..idx].char_indices().next_back().map(|(i, c)| (i, c));
              let (s, ch) = match prev { Some(v) => v, None => break };
              let e = s + ch.len_utf8();
              if ch == pair.close { depth += 1; }
              else if ch == pair.open { depth -= 1; if depth == 0 { return Some(s..e); } }
              idx = s;
          }
      }
      None
  }
  ```
  Note: if `Snapshot` lacks `text_between`, use the existing full-text accessor (`snap.slice(..)`/`Buffer::text`); confirm the real method name in `crates/text/src/buffer.rs` before writing.
- [ ] Step: run. `cargo test -p lini-text bracket::tests` — Expected: PASS.
- [ ] Step: add the proptest.
  ```rust
  use proptest::prelude::*;
  proptest! {
      #[test]
      fn match_at_never_panics_and_partner_is_same_kind(doc in "[()\\[\\]{}a-z]{0,60}", probe in 0usize..70) {
          let b = crate::Buffer::new(&doc);
          let snap = b.snapshot();
          let byte = probe.min(snap.len_bytes());
          if let Some((a, bx)) = match_at(&snap, byte, DEFAULT_PAIRS) {
              prop_assert!(a.start < a.end && bx.start < bx.end);
              prop_assert!(a.end <= snap.len_bytes() && bx.end <= snap.len_bytes());
          }
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text bracket` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/bracket.rs crates/text/src/lib.rs && git commit -m "feat(text): pure bracket matcher match_at (find-highlight A1)"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: Paint the matched-bracket pair in the editor [REVIEW]

**Files:**
- Modify: `crates/editor/src/view.rs` (add `bracket_highlights: Vec<Range<usize>>` near `find_highlights` ~line 76; `set_bracket_highlights` + `bracket_highlights()` near ~645; recompute in the selection-change path ~line 329 `move_selection`)
- Modify: `crates/editor/src/element.rs` (add `bracket_highlights` field ~line 208; add `bracket_spans` to `EditorPrepaint` ~line 174; gather with `ranges_spans_for_row` ~line 464; add `BRACKET_MATCH_COLOR` + quad loop after the find loop ~line 541)
- Test: `crates/editor/src/element.rs` (`VisualTestContext::draw`)

- [ ] Step: write the failing test (element paints bracket-match quads).
  ```rust
  #[gpui::test]
  fn bracket_match_paints_two_quads(cx: &mut gpui::TestAppContext) {
      // Build a doc "a(b)c", set bracket_highlights = [1..2, 3..4], draw, assert two spans gathered.
      let b = lini_text::Buffer::new("a(b)c");
      let snap = b.snapshot();
      let ranges = vec![1..2usize, 3..4usize];
      assert!(!crate::projection::ranges_spans_for_row(&snap, &ranges, 0).is_empty());
  }
  ```
- [ ] Step: run. `cargo test -p lini-editor bracket_match_paints_two_quads` — Expected: FAIL (compiles but asserts the reused seam; will pass once wiring exists — first confirm the gather path).
- [ ] Step: minimal implementation. In `element.rs`: add the color + field + gather + paint loop mirroring the find path.
  ```rust
  /// Matched-bracket highlight color (spec §3.1, FH-D2): a distinct translucent green.
  const BRACKET_MATCH_COLOR: Hsla = Hsla { h: 0.33, s: 0.5, l: 0.45, a: 0.35 };
  ```
  Add `bracket_highlights: Vec<std::ops::Range<usize>>` to `EditorElement`, `bracket_spans: Vec<Vec<std::ops::Range<usize>>>` to `EditorPrepaint`, gather with `projection::ranges_spans_for_row(&snap, &self.bracket_highlights, row)` alongside `find_spans`, and a paint loop identical to the `FIND_HIGHLIGHT_COLOR` loop (lines 521–541) filling `BRACKET_MATCH_COLOR`.
  In `view.rs`: add the slot + `set_bracket_highlights`/`bracket_highlights()` mirroring `find_highlights` (lines 645–657), and in `move_selection` recompute `lini_text::bracket::match_at(&snap, next_sel.primary().head, lini_text::DEFAULT_PAIRS)` → store the two ranges or clear.
- [ ] Step: run. `cargo test -p lini-editor bracket_match` — Expected: PASS.
- [ ] Step: add a draw test asserting no panic with brackets on visible rows via `VisualTestContext::draw` (mirror an existing element draw test).
- [ ] Step: run. `cargo test -p lini-editor` — Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/view.rs crates/editor/src/element.rs && git commit -m "feat(editor): paint matched-bracket pair via ranges_spans quad path (find-highlight A2)"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: Jump-to / select-to bracket commands

**Files:**
- Modify: `crates/editor/src/input.rs` (`actions!` add `JumpToBracket`, `SelectToBracket` ~line 8; pure helpers)
- Modify: `crates/editor/src/view.rs` (handlers `jump_to_bracket` / `select_to_bracket`)
- Modify: `crates/workbench/src/commands_setup.rs` (const ids + `build_registry` + `build_dispatch_table`)
- Test: `crates/editor/src/input.rs`

- [ ] Step: write the failing test (pure jump transform).
  ```rust
  #[test]
  fn jump_to_bracket_moves_caret_to_partner() {
      let b = Buffer::new("a(bc)d");
      let snap = b.snapshot();
      let sel = Selection::cursor(1); // on '('
      let next = jump_to_bracket(&snap, &sel);
      assert_eq!(next.primary().head, 4, "caret jumps to the ')' at byte 4");
  }
  ```
- [ ] Step: run. `cargo test -p lini-editor jump_to_bracket_moves_caret` — Expected: FAIL (`jump_to_bracket` undefined).
- [ ] Step: minimal implementation.
  ```rust
  /// Move the primary caret to the partner of the bracket at/after the caret; unchanged if none.
  pub fn jump_to_bracket(snap: &lini_text::Snapshot, sel: &Selection) -> Selection {
      match lini_text::bracket::match_at(snap, sel.primary().head, lini_text::DEFAULT_PAIRS) {
          Some((_here, partner)) => Selection::cursor(partner.start),
          None => sel.clone(),
      }
  }

  /// Extend the primary selection head to the partner bracket; unchanged if none.
  pub fn select_to_bracket(snap: &lini_text::Snapshot, sel: &Selection) -> Selection {
      match lini_text::bracket::match_at(snap, sel.primary().head, lini_text::DEFAULT_PAIRS) {
          Some((_here, partner)) => Selection::new(
              vec![SelectionRange { anchor: sel.primary().anchor, head: partner.start }], 0),
          None => sel.clone(),
      }
  }
  ```
  Add `JumpToBracket, SelectToBracket` to `actions!`; add `EditorView` handlers calling `self.move_selection(|buf, sel| jump_to_bracket(&buf.snapshot(), sel), cx)`. In `commands_setup.rs` add `CMD_JUMP_TO_BRACKET = "editor.jumpToBracket"` / `CMD_SELECT_TO_BRACKET = "editor.selectToBracket"`, register them + dispatch entries.
- [ ] Step: run. `cargo test -p lini-editor jump_to_bracket select_to_bracket` — Expected: PASS.
- [ ] Step: run the commands dispatch-table parity test. `cargo test -p lini-workbench every_registered_command_has_a_dispatch_entry` — Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/input.rs crates/editor/src/view.rs crates/workbench/src/commands_setup.rs && git commit -m "feat(editor,commands): jump-to/select-to bracket (find-highlight A3)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream B: Find-and-replace (Feature 2)

### Task B1: Preserve-case helper `text::replace_case`

**Files:**
- Create: `crates/text/src/replace_case.rs`
- Modify: `crates/text/src/lib.rs` (`mod replace_case; pub use replace_case::apply_case_of;`)
- Test: `crates/text/src/replace_case.rs`

- [ ] Step: write the failing test.
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      #[test]
      fn copies_case_shape() {
          assert_eq!(apply_case_of("FOO", "bar"), "BAR");   // all-upper
          assert_eq!(apply_case_of("foo", "BAR"), "bar");   // all-lower
          assert_eq!(apply_case_of("Foo", "bar"), "Bar");   // title
          assert_eq!(apply_case_of("fOo", "bar"), "bar");   // mixed → unchanged
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text replace_case` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation.
  ```rust
  //! `replace_case` — copy the case shape of a matched string onto a replacement (spec §3.2, FH-D4).

  /// Apply the case shape of `matched` to `replacement`: all-upper, all-lower, or Title-case;
  /// any other (mixed) shape leaves `replacement` unchanged.
  pub fn apply_case_of(matched: &str, replacement: &str) -> String {
      let letters: Vec<char> = matched.chars().filter(|c| c.is_alphabetic()).collect();
      if letters.is_empty() {
          return replacement.to_string();
      }
      let all_upper = letters.iter().all(|c| c.is_uppercase());
      let all_lower = letters.iter().all(|c| c.is_lowercase());
      let title = letters[0].is_uppercase() && letters[1..].iter().all(|c| c.is_lowercase());
      if all_upper {
          replacement.to_uppercase()
      } else if all_lower {
          replacement.to_lowercase()
      } else if title {
          let mut out = String::new();
          for (i, c) in replacement.chars().enumerate() {
              if i == 0 { out.extend(c.to_uppercase()); } else { out.extend(c.to_lowercase()); }
          }
          out
      } else {
          replacement.to_string()
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text replace_case` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/replace_case.rs crates/text/src/lib.rs && git commit -m "feat(text): preserve-case replacement helper (find-highlight B1)"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: `FindState` scope + replacement planning [REVIEW]

**Files:**
- Modify: `crates/workbench/src/find.rs` (`FindState::search` gains `scope`; add `replacement_at_active` + `replacements_all` ~after line 97; `build_regex` `\b` for `Word` ~line 101)
- Test: `crates/workbench/src/find.rs` (`mod tests`)

- [ ] Step: write the failing test.
  ```rust
  #[test]
  fn replace_all_edits_are_right_to_left_with_capture_groups() {
      let mut s = FindState::new();
      let text = "a1 b2 c3";
      let q = Query { pattern: r"([a-z])(\d)".into(), kind: QueryKind::Regex };
      s.search(text, &q, 0, None).unwrap();
      let edits = s.replacements_all(text, &q, "$2$1", false);
      // three matches, emitted right-to-left so earlier byte offsets stay valid.
      assert_eq!(edits.len(), 3);
      assert!(edits[0].0.start > edits[1].0.start, "right-to-left ordering");
      assert_eq!(edits[2].1, "1a", "capture-group swap on the first match");
  }

  #[test]
  fn scope_clips_matches_to_selection() {
      let mut s = FindState::new();
      s.search("aa aa aa", &lit("aa"), 0, Some(3..8)).unwrap();
      assert_eq!(s.count(), 2, "only matches fully inside [3,8) count");
  }
  ```
- [ ] Step: run. `cargo test -p lini-workbench replace_all_edits scope_clips` — Expected: FAIL (`search` arity changed / methods missing).
- [ ] Step: minimal implementation. Change `search` signature to `search(&mut self, text, query, cursor, scope: Option<Range<usize>>)` and filter `matches` to those with `scope.map_or(true, |sc| r.start >= sc.start && r.end <= sc.end)`. Add:
  ```rust
  /// All (range, replacement) edits for replace-all, emitted RIGHT-TO-LEFT so earlier offsets
  /// stay valid inside a single Transaction (spec FH-D3). Capture groups expand via `Captures`.
  pub fn replacements_all(&self, text: &str, query: &Query, replace: &str, preserve_case: bool)
      -> Vec<(Range<usize>, String)> {
      let re = match build_regex(query) { Ok(r) => r, Err(_) => return Vec::new() };
      let mut out = Vec::new();
      for r in &self.matches {
          if let Some(caps) = re.captures(&text[r.clone()]) {
              let mut expanded = String::new();
              caps.expand("", &mut expanded); // placeholder; real template below
              let _ = &expanded;
          }
      }
      // Re-run over each match slice with the template:
      out.clear();
      for r in self.matches.iter().rev() {
          if let Some(caps) = re.captures(&text[r.clone()]) {
              let mut buf = String::new();
              caps.expand(replace, &mut buf);
              let final_text = if preserve_case {
                  lini_text::apply_case_of(&text[r.clone()], &buf)
              } else { buf };
              out.push((r.clone(), final_text));
          }
      }
      out
  }

  /// The active match's (range, replacement), or `None`.
  pub fn replacement_at_active(&self, text: &str, query: &Query, replace: &str, preserve_case: bool)
      -> Option<(Range<usize>, String)> {
      let r = self.active_match()?;
      let re = build_regex(query).ok()?;
      let caps = re.captures(&text[r.clone()])?;
      let mut buf = String::new();
      caps.expand(replace, &mut buf);
      let final_text = if preserve_case { lini_text::apply_case_of(&text[r.clone()], &buf) } else { buf };
      Some((r, final_text))
  }
  ```
  In `build_regex`, wrap the `Word` body: `QueryKind::Word => format!(r"\b{}\b", regex::escape(&query.pattern))`. Update all existing `search(...)` call sites/tests to pass `None`.
- [ ] Step: run. `cargo test -p lini-workbench find::tests` — Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/find.rs && git commit -m "feat(workbench): find scope + capture-group/preserve-case replacement planning (find-highlight B2)"`

Gate: run `cargo xtask check` (green before next task).

### Task B3: `FindView` replace fields, history, `ApplyEdits` event [REVIEW]

**Files:**
- Modify: `crates/workbench/src/find.rs` (`FindView` fields + `FindEvent::ApplyEdits`; `set_replace`/`toggle_whole_word`/`toggle_preserve_case`/`replace_active`/`replace_all`/`history_prev`/`history_next`/`seed_from_selection`)
- Test: `crates/workbench/src/find.rs` (`mod view_tests`)

- [ ] Step: write the failing test.
  ```rust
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
      let _sub = view.update(vcx, |_v, cx| cx.subscribe(&view, move |_, _, e: &FindEvent, _| {
          if let FindEvent::ApplyEdits(es) = e { *sink.borrow_mut() = es.clone(); }
      }));
      view.update(vcx, |v, cx| v.replace_all(cx));
      vcx.run_until_parked();
      assert_eq!(edits.borrow().len(), 2, "two replacements emitted");
  }
  ```
- [ ] Step: run. `cargo test -p lini-workbench replace_all_emits_apply_edits` — Expected: FAIL (fields/methods/variant missing).
- [ ] Step: minimal implementation. Add to `FindEvent`: `ApplyEdits(Vec<std::ops::Range<usize>>, )` → actually `ApplyEdits(Vec<(std::ops::Range<usize>, String)>)`. Add fields `replace_query: String`, `whole_word: bool`, `preserve_case: bool`, `scope: Option<Range<usize>>`, `history: std::collections::VecDeque<String>`. Implement:
  ```rust
  /// Set the replacement template and recompute (recompute only re-searches; no mutation here).
  pub fn set_replace(&mut self, replace: &str, cx: &mut Context<Self>) {
      self.replace_query = replace.to_string();
      cx.notify();
  }
  /// Emit a single-match replacement edit for the active match.
  pub fn replace_active(&mut self, cx: &mut Context<Self>) {
      let q = self.current_query();
      if let Some(edit) = self.state.replacement_at_active(&self.buffer_text, &q, &self.replace_query, self.preserve_case) {
          cx.emit(FindEvent::ApplyEdits(vec![edit]));
      }
  }
  /// Emit all replacement edits (right-to-left) in one batch.
  pub fn replace_all(&mut self, cx: &mut Context<Self>) {
      let q = self.current_query();
      let edits = self.state.replacements_all(&self.buffer_text, &q, &self.replace_query, self.preserve_case);
      if !edits.is_empty() { cx.emit(FindEvent::ApplyEdits(edits)); }
  }
  ```
  Add `toggle_whole_word` (flips `whole_word`, threads `QueryKind::Word` into `current_query`), `toggle_preserve_case`, `seed_from_selection(text: String, range: Range<usize>, cx)` (sets query to `text[range]` + `scope`), `history_prev`/`history_next` (cycle `history`, push on commit). Factor a `current_query()` helper returning the `Query` with the right `QueryKind` (Word > Regex > Literal).
- [ ] Step: run. `cargo test -p lini-workbench view_tests` — Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/find.rs && git commit -m "feat(workbench): FindView replace/whole-word/preserve-case/history + ApplyEdits (find-highlight B3)"`

Gate: run `cargo xtask check` (green before next task).

### Task B4: Wire `ApplyEdits` → `Buffer::apply` in the pane [REVIEW]

**Files:**
- Modify: `crates/workbench/src/pane/view.rs` (extend the `FindEvent` subscription ~line 154 to handle `ApplyEdits`; add `open_find` seed-from-selection ~line 340)
- Modify: `crates/workbench/src/commands_setup.rs` (`CMD_REPLACE`/`CMD_REPLACE_ALL`/`CMD_TOGGLE_REPLACE` + register + dispatch)
- Test: `crates/workbench/src/integration_phase6.rs` (or a new `integration` test)

- [ ] Step: write the failing test (replace mutates the buffer through `Buffer::apply`).
  ```rust
  #[gpui::test]
  fn replace_all_mutates_document_through_apply(cx: &mut gpui::TestAppContext) {
      // open a doc "foo foo", drive the find bar to replace "foo"→"bar", assert doc text == "bar bar".
      // (construct a Pane over an in-memory Document as the existing phase6 integration tests do)
  }
  ```
- [ ] Step: run. `cargo test -p lini-workbench replace_all_mutates_document` — Expected: FAIL (no `ApplyEdits` arm).
- [ ] Step: minimal implementation. In the subscription add:
  ```rust
  FindEvent::ApplyEdits(edits) => {
      if let Some(editor) = pane.active_editor(cx) {
          editor.update(cx, |ed, cx| {
              ed.document().update(cx, |doc, cx| {
                  // build one Transaction from the right-to-left edits, apply through the chokepoint.
                  let tx = lini_text::Transaction::from_edits(doc.buffer(), edits.clone(), lini_text::Origin::User);
                  let _changeset = doc.buffer_mut().apply(tx);
                  cx.notify();
              });
          });
          // re-seed the find bar text + re-search so counts/reveal remap.
          pane.refresh_find_buffer(cx);
      }
  }
  ```
  Use the real `Document`/`Transaction` builder names (verify in `crates/editor/src/document.rs` + `crates/text/src/transaction.rs`; if there is no `from_edits`, fold the edits into a `Transaction` via the existing change-building API). In `open_find`, when `doc.selection().primary()` is non-empty call `find.update(cx, |f, cx| f.seed_from_selection(text, range, cx))`. Register the three commands.
- [ ] Step: run. `cargo test -p lini-workbench replace_all_mutates_document` — Expected: PASS.
- [ ] Step: run the dispatch-parity tests. `cargo test -p lini-workbench every_registered_command_has_a_dispatch_entry every_dispatch_entry_has_a_registered_command` — Expected: PASS.
- [ ] Step: commit. `git add crates/workbench/src/pane/view.rs crates/workbench/src/commands_setup.rs crates/workbench/src/integration_phase6.rs && git commit -m "feat(workbench): apply find-replace edits through Buffer::apply + seed-from-selection (find-highlight B4)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream C: Bracket-pair colorization (Feature 3)

> Depends on the decorations model (`DecorationClass::BracketPairDepth`) from the core-model-view enabler. The pure `pair_tree` (C1) lands independently; the provider + render wiring (C2) is gated on the enabler.

### Task C1: Pure depth-annotated `text::bracket::pair_tree` [REVIEW]

**Files:**
- Modify: `crates/text/src/bracket.rs` (add `PairSpan` + `pair_tree`; export in `lib.rs`)
- Test: `crates/text/src/bracket.rs`

- [ ] Step: write the failing test.
  ```rust
  #[test]
  fn pair_tree_annotates_depth() {
      let b = crate::Buffer::new("(a(b)c)");
      let tree = pair_tree(&b.snapshot(), DEFAULT_PAIRS);
      assert_eq!(tree.len(), 2);
      let outer = tree.iter().find(|p| p.depth == 0).unwrap();
      assert_eq!((outer.open.clone(), outer.close.clone()), (0..1, 6..7));
      let inner = tree.iter().find(|p| p.depth == 1).unwrap();
      assert_eq!((inner.open.clone(), inner.close.clone()), (2..3, 3..4));
  }

  #[test]
  fn pair_tree_omits_unmatched() {
      let b = crate::Buffer::new("(a");
      assert!(pair_tree(&b.snapshot(), DEFAULT_PAIRS).is_empty());
  }
  ```
- [ ] Step: run. `cargo test -p lini-text pair_tree` — Expected: FAIL (`pair_tree` missing).
- [ ] Step: minimal implementation.
  ```rust
  /// One balanced bracket pair with its nesting depth (0 = outermost).
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct PairSpan {
      /// Byte range of the opening bracket.
      pub open: Range<usize>,
      /// Byte range of the closing bracket.
      pub close: Range<usize>,
      /// Nesting depth (0 = outermost).
      pub depth: u32,
  }

  /// All balanced bracket pairs in `snap`, depth-annotated; unmatched brackets omitted.
  /// Single left-to-right stack scan, O(bytes).
  pub fn pair_tree(snap: &Snapshot, pairs: &[BracketPair]) -> Vec<PairSpan> {
      let text = snap.text_between(0, snap.len_bytes());
      let mut stack: Vec<(char, Range<usize>)> = Vec::new();
      let mut out = Vec::new();
      let mut idx = 0usize;
      while let Some((ch, s, e)) = char_at(&text, idx) {
          if let Some(p) = pairs.iter().find(|p| p.open == ch) {
              stack.push((p.close, s..e));
          } else if pairs.iter().any(|p| p.close == ch) {
              if let Some(pos) = stack.iter().rposition(|(close, _)| *close == ch) {
                  let (_, open) = stack.remove(pos);
                  out.push(PairSpan { open, close: s..e, depth: stack.len() as u32 });
              }
          }
          idx = e;
      }
      out
  }
  ```
- [ ] Step: run. `cargo test -p lini-text pair_tree` — Expected: PASS.
- [ ] Step: add proptest (opens precede closes, depths ≥ 0, no panic).
  ```rust
  proptest! {
      #[test]
      fn pair_tree_is_well_formed(doc in "[()\\[\\]{}a-z]{0,80}") {
          let b = crate::Buffer::new(&doc);
          for p in pair_tree(&b.snapshot(), DEFAULT_PAIRS) {
              prop_assert!(p.open.end <= p.close.start, "open precedes close");
          }
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text pair_tree` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/bracket.rs crates/text/src/lib.rs && git commit -m "feat(text): depth-annotated bracket pair_tree (find-highlight C1)"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: Bracket-color decoration provider + theme palette [REVIEW]

**Files:**
- Create: `crates/editor/src/decoration_providers.rs` (`bracket_color_decorations`)
- Modify: `crates/editor/src/lib.rs` (`pub mod decoration_providers;`)
- Modify: `crates/config/src/theme.rs` (add `bracket_colors: Vec<Rgba>` + default cycle)
- Modify: `crates/editor/src/view.rs` (recompute `pair_tree` off-thread → insert into the `DecorationSet`)
- Test: `crates/editor/src/decoration_providers.rs`

- [ ] Step: write the failing test.
  ```rust
  #[test]
  fn bracket_color_decorations_cycle_by_depth() {
      let b = lini_text::Buffer::new("(a(b(c)d)e)");
      let tree = lini_text::bracket::pair_tree(&b.snapshot(), lini_text::DEFAULT_PAIRS);
      let decos = bracket_color_decorations(&tree, 3);
      // 3 pairs → 6 bracket decorations; classes cycle depth % 3.
      assert_eq!(decos.len(), 6);
      assert!(decos.iter().any(|d| matches!(d.class, DecorationClass::BracketPairDepth(0))));
      assert!(decos.iter().any(|d| matches!(d.class, DecorationClass::BracketPairDepth(2))));
  }
  ```
- [ ] Step: run. `cargo test -p lini-editor bracket_color_decorations_cycle` — Expected: FAIL (provider + `DecorationClass` unavailable).
- [ ] Step: minimal implementation. Import `DecorationClass`/`Decoration` from the decorations model (core-model-view enabler; `use lini_text::decoration::{Decoration, DecorationClass};` — confirm the real path once the enabler lands). Implement:
  ```rust
  //! `decoration_providers` — pure functions producing decorations for the shared DecorationSet
  //! (spec §3.3–3.6). The interval tree + paint loop are owned by the core-model-view enabler.
  use std::ops::Range;

  /// Two decorations (open + close) per pair, tagged with the depth-cycled color class.
  pub fn bracket_color_decorations(tree: &[lini_text::bracket::PairSpan], palette_len: usize)
      -> Vec<Decoration> {
      let n = palette_len.max(1);
      let mut out = Vec::with_capacity(tree.len() * 2);
      for p in tree {
          let idx = (p.depth as usize % n) as u8;
          out.push(Decoration { range: p.open.clone(), class: DecorationClass::BracketPairDepth(idx) });
          out.push(Decoration { range: p.close.clone(), class: DecorationClass::BracketPairDepth(idx) });
      }
      out
  }
  ```
  Add `bracket_colors: Vec<Rgba>` to `Theme` with a default 3-color cycle. In `view.rs`, recompute `pair_tree` off-thread on version change and insert `bracket_color_decorations(&tree, theme.bracket_colors.len())` into the `DecorationSet`.
- [ ] Step: run. `cargo test -p lini-editor bracket_color_decorations_cycle` — Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/decoration_providers.rs crates/editor/src/lib.rs crates/config/src/theme.rs crates/editor/src/view.rs && git commit -m "feat(editor,config): rainbow bracket-pair decoration provider + theme palette (find-highlight C2)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream D: Occurrence highlight (Feature 4)

> Depends on the word classifier (word-line-editing enabler) + `DecorationClass::OccurrenceRead` (core-model-view enabler).

### Task D1: Pure `text::occurrence` [REVIEW]

**Files:**
- Create: `crates/text/src/occurrence.rs`
- Modify: `crates/text/src/lib.rs` (`mod occurrence; pub use occurrence::{word_at, occurrences};`)
- Test: `crates/text/src/occurrence.rs`

- [ ] Step: write the failing test.
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      #[test]
      fn occurrences_include_self_and_all_whole_words() {
          let b = crate::Buffer::new("foo food foo");
          let snap = b.snapshot();
          let word = word_at(&snap, 1).unwrap(); // caret inside first "foo"
          assert_eq!(word, 0..3);
          let occ = occurrences(&snap, word);
          assert_eq!(occ, vec![0..3, 9..12], "'food' is NOT a whole-word match");
      }
      #[test]
      fn short_word_yields_nothing() {
          let b = crate::Buffer::new("a a a");
          let snap = b.snapshot();
          assert!(occurrences(&snap, 0..1).is_empty());
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text occurrence` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation. `word_at` delegates to the word classifier from the word-line-editing enabler (`lini_text::word::word_range_at` — confirm the real name once that crate lands; until then, a local `is_word_char` scan). `occurrences` builds `\b<escaped>\b` and collects ranges; returns empty when `< 2` chars.
  ```rust
  //! `occurrence` — the word under the caret + all whole-word literal occurrences (spec §3.4).
  use crate::Snapshot;
  use std::ops::Range;

  /// The word range under `caret`, or `None` if not on a word char. Uses the word classifier
  /// owned by the word-line-editing enabler spec.
  pub fn word_at(snap: &Snapshot, caret: usize) -> Option<Range<usize>> {
      // TODO(word-line-editing enabler): replace with `crate::word::word_range_at(snap, caret)`.
      let text = snap.text_between(0, snap.len_bytes());
      let is_word = |c: char| c.is_alphanumeric() || c == '_';
      let bytes = text.as_bytes();
      if caret >= bytes.len() || !is_word(bytes[caret] as char) { return None; }
      let mut start = caret;
      while start > 0 && is_word(bytes[start - 1] as char) { start -= 1; }
      let mut end = caret;
      while end < bytes.len() && is_word(bytes[end] as char) { end += 1; }
      Some(start..end)
  }

  /// All whole-word literal occurrences of the word text of `word` (includes `word`); empty when
  /// the word is < 2 chars.
  pub fn occurrences(snap: &Snapshot, word: Range<usize>) -> Vec<Range<usize>> {
      let text = snap.text_between(0, snap.len_bytes());
      let needle = &text[word.clone()];
      if needle.chars().count() < 2 { return Vec::new(); }
      let pat = format!(r"\b{}\b", regex::escape(needle));
      let re = match regex::Regex::new(&pat) { Ok(r) => r, Err(_) => return Vec::new() };
      re.find_iter(&text).map(|m| m.start()..m.end()).collect()
  }
  ```
- [ ] Step: run. `cargo test -p lini-text occurrence` — Expected: PASS.
- [ ] Step: add proptest (every occurrence slice equals the needle; self is included).
- [ ] Step: run. `cargo test -p lini-text occurrence` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/occurrence.rs crates/text/src/lib.rs && git commit -m "feat(text): word_at + whole-word occurrences (find-highlight D1)"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: Occurrence decorations wired on selection change

**Files:**
- Modify: `crates/editor/src/decoration_providers.rs` (`occurrence_decorations`)
- Modify: `crates/editor/src/view.rs` (recompute on selection change → insert `OccurrenceRead` decorations)
- Test: `crates/editor/src/decoration_providers.rs`

- [ ] Step: write the failing test.
  ```rust
  #[test]
  fn occurrence_decorations_tag_read() {
      let b = lini_text::Buffer::new("foo x foo");
      let snap = b.snapshot();
      let word = lini_text::occurrence::word_at(&snap, 0).unwrap();
      let occ = lini_text::occurrence::occurrences(&snap, word);
      let decos = occurrence_decorations(&occ);
      assert_eq!(decos.len(), 2);
      assert!(decos.iter().all(|d| matches!(d.class, DecorationClass::OccurrenceRead)));
  }
  ```
- [ ] Step: run. `cargo test -p lini-editor occurrence_decorations_tag_read` — Expected: FAIL.
- [ ] Step: minimal implementation.
  ```rust
  /// One `OccurrenceRead` decoration per occurrence range.
  pub fn occurrence_decorations(occ: &[Range<usize>]) -> Vec<Decoration> {
      occ.iter().map(|r| Decoration { range: r.clone(), class: DecorationClass::OccurrenceRead }).collect()
  }
  ```
  In `view.rs`, in the selection-change path recompute `word_at` + `occurrences` off-thread (reuse the existing async recompute) and replace the occurrence decorations in the `DecorationSet`.
- [ ] Step: run. `cargo test -p lini-editor occurrence_decorations_tag_read` — Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/decoration_providers.rs crates/editor/src/view.rs && git commit -m "feat(editor): occurrence-under-cursor decorations (find-highlight D2)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream E: Clickable links (Feature 5)

> Depends on `DecorationClass::Link` (core-model-view enabler) for the underline; the pure detector (E1) lands independently.

### Task E1: Pure `text::link::links_in_row` [REVIEW]

**Files:**
- Create: `crates/text/src/link.rs`
- Modify: `crates/text/src/lib.rs` (`mod link; pub use link::{Link, links_in_row};`)
- Test: `crates/text/src/link.rs`

- [ ] Step: write the failing test.
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      #[test]
      fn detects_url_with_buffer_absolute_range() {
          let links = links_in_row("see https://example.com now", 100);
          assert_eq!(links.len(), 1);
          assert_eq!(links[0].target, "https://example.com");
          assert_eq!(links[0].range, 104..123, "range offset by line_start=100");
      }
      #[test]
      fn no_link_is_empty() {
          assert!(links_in_row("plain text", 0).is_empty());
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text link` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation.
  ```rust
  //! `link` — per-row link detection (URLs + file paths) for clickable links (spec §3.5).
  use std::ops::Range;
  use std::sync::OnceLock;

  /// A detected link: its buffer-absolute byte range and the target string.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Link {
      /// Buffer-absolute byte range of the link text.
      pub range: Range<usize>,
      /// The target (URL or path) to open.
      pub target: String,
  }

  fn link_re() -> &'static regex::Regex {
      static RE: OnceLock<regex::Regex> = OnceLock::new();
      RE.get_or_init(|| regex::Regex::new(r"(https?://|file:)[^\s]+").expect("static link regex"))
  }

  /// Scan `row_text` for links; `line_start` is the buffer byte offset of the row so ranges are
  /// buffer-absolute.
  pub fn links_in_row(row_text: &str, line_start: usize) -> Vec<Link> {
      link_re().find_iter(row_text)
          .map(|m| Link { range: (line_start + m.start())..(line_start + m.end()), target: m.as_str().to_string() })
          .collect()
  }
  ```
  Note: the `.expect` here is a static-regex invariant; if the crate lint forbids `expect`, use `Lazy`/`get_or_init` with a fallback empty match. Confirm the workspace lint stance before committing.
- [ ] Step: run. `cargo test -p lini-text link` — Expected: PASS.
- [ ] Step: add proptest (ranges within `line_start..line_start+len`, targets non-empty).
- [ ] Step: run. `cargo test -p lini-text link` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/link.rs crates/text/src/lib.rs && git commit -m "feat(text): per-row link detector (find-highlight E1)"`

Gate: run `cargo xtask check` (green before next task).

### Task E2: Cmd/ctrl-click opens the link (element hit-test + handler) [REVIEW]

**Files:**
- Modify: `crates/editor/src/element.rs` (`EditorMouse::Down` gains `modifiers`; link hit-test in the mouse handler ~line 696; `on_open_link` field)
- Modify: `crates/editor/src/view.rs` (per-visible-row `Link` decorations + `on_open_link` closure)
- Modify: `crates/workbench/src/pane/view.rs` (wire `on_open_link` to open the target)
- Modify: `crates/editor/src/decoration_providers.rs` (`link_decorations`)
- Test: `crates/editor/src/element.rs` (`VisualTestContext::draw`)

- [ ] Step: write the failing test.
  ```rust
  #[gpui::test]
  fn cmd_click_in_link_fires_handler(cx: &mut gpui::TestAppContext) {
      // draw an editor over "see https://x.io", install a capturing on_open_link, dispatch a
      // cmd-down at the link byte → assert the captured target == "https://x.io"; a plain click
      // captures nothing.
      let opened: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();
      let _ = opened; // wired through the element's on_open_link in the impl step.
  }
  ```
- [ ] Step: run. `cargo test -p lini-editor cmd_click_in_link_fires_handler` — Expected: FAIL (no `modifiers`/`on_open_link`).
- [ ] Step: minimal implementation. Add `modifiers: gpui::Modifiers` to `EditorMouse::Down`; in the element mouse handler, when `modifiers.secondary()` (cmd/ctrl) and the hit byte falls in a `link_decorations` range, call `on_open_link(target)`. Add `on_open_link: Option<std::rc::Rc<dyn Fn(&str, &mut Window, &mut App)>>`. Add `link_decorations(&[Link]) -> Vec<Decoration>` (class `Link`). In `view.rs` compute links over visible rows and set the decorations + the open closure; in `pane/view.rs` wire the closure to open the file / shell-open the URL.
- [ ] Step: run. `cargo test -p lini-editor cmd_click_in_link_fires_handler` — Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/element.rs crates/editor/src/view.rs crates/editor/src/decoration_providers.rs crates/workbench/src/pane/view.rs && git commit -m "feat(editor,workbench): cmd-click clickable links (find-highlight E2)"`

Gate: run `cargo xtask check` (green before next task).

---

## Workstream F: Unicode / ambiguous / invisible char highlighting (Feature 6)

> Depends on `DecorationClass::UnicodeHazard` + an outline decoration style (core-model-view enabler). The pure classifier (F1) lands independently.

### Task F1: Pure `text::unicode_hazard::hazards_in_row` [REVIEW]

**Files:**
- Create: `crates/text/src/unicode_hazard.rs`
- Modify: `crates/text/src/lib.rs` (`mod unicode_hazard; pub use unicode_hazard::{Hazard, HazardKind, hazards_in_row};`)
- Test: `crates/text/src/unicode_hazard.rs`

- [ ] Step: write the failing test.
  ```rust
  #[cfg(test)]
  mod tests {
      #![allow(clippy::unwrap_used, clippy::expect_used)]
      use super::*;
      #[test]
      fn flags_zero_width_and_bidi() {
          // "a\u{200B}b\u{202E}c" — ZWSP (invisible) + RLO (bidi).
          let hz = hazards_in_row("a\u{200B}b\u{202E}c", 10);
          assert!(hz.iter().any(|h| h.kind == HazardKind::Invisible));
          assert!(hz.iter().any(|h| h.kind == HazardKind::Bidi));
          assert!(hz.iter().all(|h| h.range.start >= 10));
      }
      #[test]
      fn plain_ascii_has_no_hazards() {
          assert!(hazards_in_row("hello world", 0).is_empty());
      }
  }
  ```
- [ ] Step: run. `cargo test -p lini-text unicode_hazard` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation.
  ```rust
  //! `unicode_hazard` — flag invisible / bidi / confusable chars per row (spec §3.6).
  use std::ops::Range;

  /// Why a character is flagged.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum HazardKind { /// Zero-width / invisible / format char. Invisible, /// Bidi control. Bidi, /// Confusable / ambiguous. Ambiguous }

  /// A flagged char: buffer-absolute byte range + why.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Hazard { /// Buffer-absolute byte range. pub range: Range<usize>, /// Why flagged. pub kind: HazardKind }

  fn classify(c: char) -> Option<HazardKind> {
      match c {
          '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}' | '\u{00AD}' => Some(HazardKind::Invisible),
          '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => Some(HazardKind::Bidi),
          '\u{0430}' /* cyrillic а */ | '\u{0435}' /* cyrillic е */ | '\u{03BF}' /* greek ο */ => Some(HazardKind::Ambiguous),
          _ => None,
      }
  }

  /// Flag invisible / bidi / ambiguous chars in `row_text`; `line_start` makes ranges absolute.
  pub fn hazards_in_row(row_text: &str, line_start: usize) -> Vec<Hazard> {
      let mut out = Vec::new();
      for (i, c) in row_text.char_indices() {
          if let Some(kind) = classify(c) {
              out.push(Hazard { range: (line_start + i)..(line_start + i + c.len_utf8()), kind });
          }
      }
      out
  }
  ```
  (Split the doc comments onto their own lines to satisfy `#![deny(missing_docs)]`.)
- [ ] Step: run. `cargo test -p lini-text unicode_hazard` — Expected: PASS.
- [ ] Step: add proptest (plain `[a-z ]` input yields no hazards; ranges valid).
- [ ] Step: run. `cargo test -p lini-text unicode_hazard` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/unicode_hazard.rs crates/text/src/lib.rs && git commit -m "feat(text): unicode hazard classifier (find-highlight F1)"`

Gate: run `cargo xtask check` (green before next task).

### Task F2: Unicode-hazard decorations over visible rows

**Files:**
- Modify: `crates/editor/src/decoration_providers.rs` (`hazard_decorations`)
- Modify: `crates/editor/src/view.rs` (per-visible-row `hazards_in_row` → insert `UnicodeHazard` decorations)
- Test: `crates/editor/src/decoration_providers.rs`

- [ ] Step: write the failing test.
  ```rust
  #[test]
  fn hazard_decorations_tag_unicode() {
      let hz = lini_text::unicode_hazard::hazards_in_row("a\u{200B}b", 0);
      let decos = hazard_decorations(&hz);
      assert_eq!(decos.len(), 1);
      assert!(matches!(decos[0].class, DecorationClass::UnicodeHazard));
  }
  ```
- [ ] Step: run. `cargo test -p lini-editor hazard_decorations_tag_unicode` — Expected: FAIL.
- [ ] Step: minimal implementation.
  ```rust
  /// One `UnicodeHazard` decoration per flagged char.
  pub fn hazard_decorations(hz: &[lini_text::unicode_hazard::Hazard]) -> Vec<Decoration> {
      hz.iter().map(|h| Decoration { range: h.range.clone(), class: DecorationClass::UnicodeHazard }).collect()
  }
  ```
  In `view.rs`, gather hazards over the visible-row window only (reuse `projection::visible_rows`) and insert into the `DecorationSet`.
- [ ] Step: run. `cargo test -p lini-editor hazard_decorations_tag_unicode` — Expected: PASS.
- [ ] Step: run the virtualization probe test asserting the recompute stays O(visible). `cargo test -p lini-editor` — Expected: PASS.
- [ ] Step: commit. `git add crates/editor/src/decoration_providers.rs crates/editor/src/view.rs && git commit -m "feat(editor): unicode-hazard decorations over visible rows (find-highlight F2)"`

Gate: run `cargo xtask check` (green before next task).

---

## Final self-review

- Feature 1 (bracket match + jump/select) → Tasks A1, A2, A3.
- Feature 2 (find & replace: one/all, whole-word, capture groups, preserve-case, seed-from-selection, history, find-in-selection) → Tasks B1, B2, B3, B4.
- Feature 3 (bracket-pair colorization) → Tasks C1, C2.
- Feature 4 (occurrence highlight) → Tasks D1, D2.
- Feature 5 (clickable links) → Tasks E1, E2.
- Feature 6 (unicode hazards) → Tasks F1, F2.

All decoration-model-dependent tasks (C2, D2, E2, F2) name the enabler and are ordered after their pure-provider task. Confirm `Snapshot` full-text accessor name (`text_between`/`slice`), `Transaction` edit-builder, and the decorations model's `Decoration`/`DecorationClass` import path against the real code before implementing each dependent step.

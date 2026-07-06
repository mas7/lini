# Lini Gap — IntelliSense: Completions, Signatures, Snippets Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Ship VS Code-grade IntelliSense in lini — fuzzy completion widget, parameter/signature hints, a pure snippet engine with tabstops, and inline ghost-text completions.
**Architecture:** Pure snippet engine in `text` (L1) and pure completion model in `search` (L2), both proptested; a snippet controller + inline ghost-text provider seam + rendering in `editor` (L4); suggest and signature widgets in `workbench` (L5) rendered through the widgets-ui content-widget framework and fed by the language-features LSP client. All edits funnel through `Buffer::apply`; ghost/placeholder decorations reuse the per-visible-row quad paint path.
**Tech Stack:** Rust — `lini-text`, `lini-search` (nucleo), `lini-editor` (gpui), `lini-workbench` (gpui), `lini-commands`.
**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-intellisense-design.md`

## Workstream A: Snippet engine (pure, `lini-text`)

### Task A1: Snippet parser (`Snippet::parse` → AST)
**Files:**
- Create: `crates/text/src/snippet.rs`
- Modify: `crates/text/src/lib.rs` (add `pub mod snippet;` and re-exports)
- Test: in-module `#[cfg(test)]` in `crates/text/src/snippet.rs`

- [ ] Step: write the failing test.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    #[test]
    fn parses_tabstops_placeholders_choices_variables() {
        let s = Snippet::parse("fn ${1:name}($2) {\n\t$0\n}");
        // exact element stream
        assert_eq!(s.elements()[0], SnippetElement::Text("fn ".into()));
        assert_eq!(
            s.elements()[1],
            SnippetElement::Placeholder { index: 1, body: vec![SnippetElement::Text("name".into())] }
        );
        assert!(matches!(s.elements()[3], SnippetElement::Tabstop { index: 2 }));
    }
    #[test]
    fn choice_and_escapes() {
        let s = Snippet::parse(r"${1|a,b,c|} \$notvar \}");
        assert_eq!(s.elements()[0], SnippetElement::Choice { index: 1, options: vec!["a".into(),"b".into(),"c".into()] });
        // `\$` and `\}` are literal text
        assert!(matches!(&s.elements()[1], SnippetElement::Text(t) if t.contains('$') && t.contains('}')));
    }
}
```
- [ ] Step: run it. `cargo test -p lini-text snippet::tests::parses_tabstops_placeholders_choices_variables` — Expected: FAIL (module `snippet` does not exist).
- [ ] Step: minimal implementation — the AST + a hand-written recursive-descent parser.
```rust
//! Pure TextMate/LSP snippet parser + session (spec §3.3). No GPUI, proptested.
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnippetElement {
    Text(String),
    Tabstop { index: usize },
    Placeholder { index: usize, body: Vec<SnippetElement> },
    Choice { index: usize, options: Vec<String> },
    Variable { name: String, default: Vec<SnippetElement> },
}

/// A parsed snippet. `parse` never errors: malformed `${` degrades to literal text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet { elements: Vec<SnippetElement> }

impl Snippet {
    pub fn elements(&self) -> &[SnippetElement] { &self.elements }
    pub fn parse(input: &str) -> Snippet {
        let mut p = Parser { s: input.as_bytes(), i: 0, src: input };
        Snippet { elements: p.parse_seq(None) }
    }
}

struct Parser<'a> { s: &'a [u8], i: usize, src: &'a str }
impl<'a> Parser<'a> {
    // Parse a sequence until EOF or (when `stop` = Some(b'}')) a closing brace.
    fn parse_seq(&mut self, stop: Option<u8>) -> Vec<SnippetElement> {
        let mut out = Vec::new();
        let mut text = String::new();
        while self.i < self.s.len() {
            let c = self.s[self.i];
            if Some(c) == stop { break; }
            match c {
                b'\\' if self.i + 1 < self.s.len() => { // escape
                    text.push(self.s[self.i + 1] as char); self.i += 2;
                }
                b'$' => {
                    if let Some(el) = self.try_parse_dollar() {
                        if !text.is_empty() { out.push(SnippetElement::Text(std::mem::take(&mut text))); }
                        out.push(el);
                    } else { text.push('$'); self.i += 1; }
                }
                _ => {
                    // push one UTF-8 char
                    let ch = self.src[self.i..].chars().next().unwrap_or('\u{0}');
                    text.push(ch); self.i += ch.len_utf8();
                }
            }
        }
        if !text.is_empty() { out.push(SnippetElement::Text(text)); }
        out
    }
    fn try_parse_dollar(&mut self) -> Option<SnippetElement> {
        let start = self.i; // at '$'
        self.i += 1;
        if self.i >= self.s.len() { self.i = start; return None; }
        if self.s[self.i] == b'{' { return self.parse_braced(start); }
        // $1 or $NAME
        if self.s[self.i].is_ascii_digit() {
            let n = self.read_int();
            return Some(SnippetElement::Tabstop { index: n });
        }
        if let Some(name) = self.read_ident() {
            return Some(SnippetElement::Variable { name, default: Vec::new() });
        }
        self.i = start; None
    }
    fn parse_braced(&mut self, start: usize) -> Option<SnippetElement> {
        self.i += 1; // consume '{'
        if self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
            let index = self.read_int();
            match self.s.get(self.i).copied() {
                Some(b'}') => { self.i += 1; Some(SnippetElement::Tabstop { index }) }
                Some(b':') => { self.i += 1; let body = self.parse_seq(Some(b'}')); self.expect_brace(); Some(SnippetElement::Placeholder { index, body }) }
                Some(b'|') => { self.i += 1; let options = self.read_choices(); self.expect_brace(); Some(SnippetElement::Choice { index, options }) }
                _ => { self.i = start; None }
            }
        } else if let Some(name) = self.read_ident() {
            match self.s.get(self.i).copied() {
                Some(b'}') => { self.i += 1; Some(SnippetElement::Variable { name, default: Vec::new() }) }
                Some(b':') => { self.i += 1; let default = self.parse_seq(Some(b'}')); self.expect_brace(); Some(SnippetElement::Variable { name, default }) }
                _ => { self.i = start; None }
            }
        } else { self.i = start; None }
    }
    fn expect_brace(&mut self) { if self.s.get(self.i) == Some(&b'}') { self.i += 1; } }
    fn read_int(&mut self) -> usize {
        let a = self.i;
        while self.i < self.s.len() && self.s[self.i].is_ascii_digit() { self.i += 1; }
        self.src[a..self.i].parse().unwrap_or(0)
    }
    fn read_ident(&mut self) -> Option<String> {
        let a = self.i;
        while self.i < self.s.len() && (self.s[self.i] == b'_' || self.s[self.i].is_ascii_alphanumeric()) { self.i += 1; }
        if self.i > a { Some(self.src[a..self.i].to_string()) } else { None }
    }
    fn read_choices(&mut self) -> Vec<String> {
        let mut opts = Vec::new(); let mut cur = String::new();
        while self.i < self.s.len() && self.s[self.i] != b'|' {
            if self.s[self.i] == b',' { opts.push(std::mem::take(&mut cur)); self.i += 1; }
            else if self.s[self.i] == b'\\' && self.i + 1 < self.s.len() { cur.push(self.s[self.i+1] as char); self.i += 2; }
            else { let ch = self.src[self.i..].chars().next().unwrap_or('\u{0}'); cur.push(ch); self.i += ch.len_utf8(); }
        }
        opts.push(cur);
        if self.s.get(self.i) == Some(&b'|') { self.i += 1; }
        opts
    }
}
```
  Add to `crates/text/src/lib.rs`: `pub mod snippet;` and `pub use snippet::{Snippet, SnippetElement};`.
- [ ] Step: run — `cargo test -p lini-text snippet::` — Expected: PASS.
- [ ] Step: commit. `git add crates/text/src/snippet.rs crates/text/src/lib.rs && git commit -m "feat(text): snippet parser AST (tabstops, placeholders, choice, variables)"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

### Task A2: Render + variable resolution (`Snippet::render` → text + tabstop spans)
**Files:**
- Modify: `crates/text/src/snippet.rs`
- Test: in-module tests

- [ ] Step: write the failing test.
```rust
#[test]
fn render_produces_text_and_ordered_tabstops() {
    struct R; impl VariableResolver for R { fn resolve(&self, n:&str)->Option<String>{ (n=="NAME").then(|| "foo".into()) } }
    let s = Snippet::parse("let ${1:x} = $NAME;$0");
    let r = s.render(&R);
    assert_eq!(r.text, "let x = foo;");
    // tabstops in visit order: $1 then $0
    assert_eq!(r.tabstops[0].index, 1);
    assert_eq!(r.tabstops[0].ranges, vec![4..5]); // "x"
    assert_eq!(r.tabstops.last().unwrap().index, 0);
    assert_eq!(r.tabstops.last().unwrap().ranges, vec![12..12]); // $0 at end
}
#[test]
fn mirrored_tabstops_share_one_group() {
    let r = Snippet::parse("$1 = $1").render(&NoVars);
    let g = r.tabstops.iter().find(|t| t.index == 1).unwrap();
    assert_eq!(g.ranges.len(), 2);
}
```
  (Add a `struct NoVars; impl VariableResolver for NoVars { fn resolve(&self,_:&str)->Option<String>{None} }` test helper.)
- [ ] Step: run it. `cargo test -p lini-text snippet::tests::render_produces_text_and_ordered_tabstops` — Expected: FAIL (`render`/`VariableResolver` missing).
- [ ] Step: minimal implementation.
```rust
pub trait VariableResolver { fn resolve(&self, name: &str) -> Option<String>; }

pub struct RenderedSnippet { pub text: String, pub tabstops: Vec<TabstopSpan> }
#[derive(Clone, Debug)]
pub struct TabstopSpan { pub index: usize, pub ranges: Vec<Range<usize>> }

impl Snippet {
    pub fn render(&self, resolver: &dyn VariableResolver) -> RenderedSnippet {
        let mut text = String::new();
        let mut groups: Vec<TabstopSpan> = Vec::new();
        fn push_range(groups: &mut Vec<TabstopSpan>, index: usize, r: Range<usize>) {
            match groups.iter_mut().find(|g| g.index == index) {
                Some(g) => g.ranges.push(r),
                None => groups.push(TabstopSpan { index, ranges: vec![r] }),
            }
        }
        fn walk(els: &[SnippetElement], text: &mut String, groups: &mut Vec<TabstopSpan>, res: &dyn VariableResolver) {
            for el in els {
                match el {
                    SnippetElement::Text(t) => text.push_str(t),
                    SnippetElement::Tabstop { index } => { let at = text.len(); push_range(groups, *index, at..at); }
                    SnippetElement::Placeholder { index, body } => {
                        let start = text.len(); walk(body, text, groups, res); push_range(groups, *index, start..text.len());
                    }
                    SnippetElement::Choice { index, options } => {
                        let start = text.len(); if let Some(first) = options.first() { text.push_str(first); }
                        push_range(groups, *index, start..text.len());
                    }
                    SnippetElement::Variable { name, default } => match res.resolve(name) {
                        Some(v) => text.push_str(&v),
                        None => walk(default, text, groups, res),
                    },
                }
            }
        }
        walk(&self.elements, &mut text, &mut groups, resolver);
        // Visit order: ascending index, but $0 always LAST. Ensure a trailing $0 exists.
        if !groups.iter().any(|g| g.index == 0) { let at = text.len(); groups.push(TabstopSpan { index: 0, ranges: vec![at..at] }); }
        groups.sort_by_key(|g| if g.index == 0 { usize::MAX } else { g.index });
        RenderedSnippet { text, tabstops: groups }
    }
}
```
- [ ] Step: run — `cargo test -p lini-text snippet::` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(text): snippet render — text + ordered tabstop spans, \$0 last, mirrored groups"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: `SnippetSession` — tabstop navigation + live remap via `ChangeSet::map_pos`
**Files:**
- Modify: `crates/text/src/snippet.rs`, `crates/text/src/lib.rs` (export `SnippetSession`, `RenderedSnippet`, `VariableResolver`)
- Test: in-module tests

- [ ] Step: write the failing test.
```rust
#[test]
fn session_navigates_and_remaps_through_edits() {
    use crate::ChangeSet;
    let r = Snippet::parse("f(${1:a}, ${2:b})$0").render(&NoVars); // "f(a, b)"
    let mut sess = SnippetSession::start(&r, 0).unwrap();
    assert_eq!(sess.current(), &[2..3]);           // $1 = "a"
    // user types "xy" replacing the placeholder "a" (bytes 2..3)
    let c = ChangeSet::replace(r.text.len(), 2..3, "xy").unwrap();
    sess.remap(&c);
    assert_eq!(sess.current(), &[2..4]);           // $1 grew to "xy"
    assert!(sess.advance());
    assert_eq!(sess.current(), &[6..7]);           // $2 = "b" shifted right by 1
    assert!(sess.advance());                        // now on $0
    assert!(sess.is_final());
    assert!(!sess.advance());                       // stepping past $0 ends the session
}
```
- [ ] Step: run it. `cargo test -p lini-text snippet::tests::session_navigates_and_remaps_through_edits` — Expected: FAIL (`SnippetSession` missing).
- [ ] Step: minimal implementation (reuse `map_pos` with the same bias policy as `Selection::map`).
```rust
use crate::ChangeSet;
use lini_core::Bias;

pub struct SnippetSession { stops: Vec<TabstopSpan>, active: usize }
impl SnippetSession {
    pub fn start(r: &RenderedSnippet, offset: usize) -> Option<SnippetSession> {
        if r.tabstops.is_empty() { return None; }
        let stops = r.tabstops.iter().map(|g| TabstopSpan {
            index: g.index,
            ranges: g.ranges.iter().map(|x| offset + x.start..offset + x.end).collect(),
        }).collect();
        Some(SnippetSession { stops, active: 0 })
    }
    pub fn remap(&mut self, c: &ChangeSet) {
        for g in &mut self.stops {
            for r in &mut g.ranges {
                *r = c.map_pos(r.start, Bias::Left)..c.map_pos(r.end, Bias::Right);
            }
        }
    }
    pub fn current(&self) -> &[Range<usize>] { &self.stops[self.active].ranges }
    pub fn advance(&mut self) -> bool {
        if self.is_final() { return false; }
        self.active += 1; true
    }
    pub fn retreat(&mut self) -> bool { if self.active == 0 { false } else { self.active -= 1; true } }
    pub fn is_final(&self) -> bool { self.stops[self.active].index == 0 }
}
```
  Export from `lib.rs`: `pub use snippet::{RenderedSnippet, SnippetSession, TabstopSpan, VariableResolver};`
- [ ] Step: run — `cargo test -p lini-text snippet::` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(text): SnippetSession — tabstop nav + live remap via ChangeSet::map_pos"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

### Task A4: Snippet proptests (parse-never-panics, render-in-range, remap invariants)
**Files:**
- Modify: `crates/text/src/snippet.rs` (proptest block)

- [ ] Step: write the failing test.
```rust
use proptest::prelude::*;
proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]
    #[test]
    fn parse_never_panics(input in ".{0,80}") { let _ = Snippet::parse(&input); }

    #[test]
    fn render_spans_in_range(idx in prop::collection::vec(1usize..4, 0..4)) {
        let body: String = idx.iter().map(|i| format!("${{{i}:x}}")).collect::<Vec<_>>().join(" ");
        let r = Snippet::parse(&body).render(&NoVars);
        for g in &r.tabstops { for rng in &g.ranges {
            prop_assert!(rng.start <= rng.end && rng.end <= r.text.len());
        }}
    }

    #[test]
    fn remap_keeps_ranges_sorted_within_len(
        doc_extra in "[a-z]{0,10}", at in 0usize..6, ins in "[a-z]{0,4}"
    ) {
        use crate::ChangeSet;
        let r = Snippet::parse("(${1:ab}, ${2:cd})$0").render(&NoVars);
        let full = format!("{}{}", r.text, doc_extra);
        let Some(mut sess) = SnippetSession::start(&r, 0) else { return Ok(()); };
        let pos = at.min(full.len());
        let c = ChangeSet::replace(full.len(), pos..pos, &ins).unwrap();
        sess.remap(&c);
        for i in 0..sess.stops_len() {
            for rng in sess.ranges_at(i) { prop_assert!(rng.start <= rng.end); }
        }
    }
}
```
  Add small `#[cfg(test)]` accessors `stops_len`/`ranges_at` on `SnippetSession` if not already public.
- [ ] Step: run it. `cargo test -p lini-text snippet::tests::remap_keeps_ranges_sorted_within_len` — Expected: FAIL (accessors missing) then iterate to green.
- [ ] Step: minimal implementation — add the test-only accessors; fix any invariant violations surfaced.
- [ ] Step: run — `cargo test -p lini-text snippet::` and `cargo llvm-cov -p lini-text --summary-only` (or the repo's coverage task) — Expected: PASS, `snippet` ≥90%.
- [ ] Step: commit. `git add -A && git commit -m "test(text): snippet proptests — parse/​render/​remap invariants (≥90% cov)"`

Gate: run `cargo xtask check` (green before next task).

## Workstream B: Completion model (pure, `lini-search`)

### Task B1: `CompletionItem` + `CompletionModel::refilter` (fuzzy rank reusing nucleo)
**Files:**
- Create: `crates/search/src/completion.rs`
- Modify: `crates/search/src/lib.rs` (`pub mod completion;` + re-exports)
- Test: in-module tests

- [ ] Step: write the failing test.
```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    fn item(label: &str) -> CompletionItem {
        CompletionItem { label: label.into(), insert_text: label.into(), is_snippet: false,
            detail: None, documentation: None, kind: CompletionKind::Text,
            filter_text: None, sort_text: None, commit_characters: vec![], replace: 0..0 }
    }
    #[test]
    fn refilter_ranks_prefix_first_and_filters() {
        let mut m = CompletionModel::new(vec![item("format"), item("fooqoo"), item("zzz")]);
        let mut fm = FuzzyMatcher::new();
        m.refilter("foo", &mut fm);
        let labels: Vec<&str> = m.ranked().map(|(it,_)| it.label.as_str()).collect();
        assert_eq!(labels, vec!["fooqoo", "format"]); // both match; prefix-ier wins; "zzz" gone
    }
    #[test]
    fn empty_prefix_lists_all_in_order() {
        let mut m = CompletionModel::new(vec![item("b"), item("a")]);
        let mut fm = FuzzyMatcher::new();
        m.refilter("", &mut fm);
        assert_eq!(m.ranked().count(), 2);
    }
}
```
- [ ] Step: run it. `cargo test -p lini-search completion::tests::refilter_ranks_prefix_first_and_filters` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation.
```rust
//! Pure completion model (spec §3.1): fuzzy filter + rank + MRU memory. Reuses FuzzyMatcher.
use crate::{Candidate, FuzzyMatcher, Scored};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind { Function, Method, Field, Variable, Class, Keyword, Snippet, Module, Constant, Text }

#[derive(Clone, Debug)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub is_snippet: bool,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub kind: CompletionKind,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub commit_characters: Vec<char>,
    pub replace: std::ops::Range<usize>,
}

pub struct CompletionModel { items: Vec<CompletionItem>, order: Vec<Scored>, selected: usize, mru: Vec<String> }

impl CompletionModel {
    pub fn new(items: Vec<CompletionItem>) -> Self { Self { items, order: Vec::new(), selected: 0, mru: Vec::new() } }
    pub fn refilter(&mut self, prefix: &str, fm: &mut FuzzyMatcher) {
        let cands: Vec<Candidate> = self.items.iter().enumerate()
            .map(|(i, it)| Candidate { id: i as u32, text: it.filter_text.clone().unwrap_or_else(|| it.label.clone()) })
            .collect();
        let mut scored = fm.match_candidates(&cands, prefix);
        // Stable secondary keys: sort_text asc, then MRU recency, then label asc.
        scored.sort_by(|a, b| {
            b.score.cmp(&a.score)
                .then_with(|| self.sort_key(a.candidate_id).cmp(&self.sort_key(b.candidate_id)))
                .then_with(|| self.mru_rank(a.candidate_id).cmp(&self.mru_rank(b.candidate_id)))
                .then_with(|| self.items[a.candidate_id as usize].label.cmp(&self.items[b.candidate_id as usize].label))
        });
        self.order = scored; self.selected = 0;
    }
    fn sort_key(&self, id: u32) -> &str { self.items[id as usize].sort_text.as_deref().unwrap_or("") }
    fn mru_rank(&self, id: u32) -> usize {
        let l = &self.items[id as usize].label;
        self.mru.iter().position(|m| m == l).map(|p| p).unwrap_or(usize::MAX)
    }
    pub fn selected(&self) -> Option<&CompletionItem> { self.order.get(self.selected).map(|s| &self.items[s.candidate_id as usize]) }
    pub fn select_next(&mut self) { if !self.order.is_empty() { self.selected = (self.selected + 1).min(self.order.len() - 1); } }
    pub fn select_prev(&mut self) { self.selected = self.selected.saturating_sub(1); }
    pub fn record_accept(&mut self, label: &str) { self.mru.retain(|m| m != label); self.mru.insert(0, label.to_string()); }
    pub fn ranked(&self) -> impl Iterator<Item = (&CompletionItem, &[u32])> {
        self.order.iter().map(move |s| (&self.items[s.candidate_id as usize], s.match_indices.as_slice()))
    }
    pub fn len(&self) -> usize { self.order.len() }
    pub fn is_empty(&self) -> bool { self.order.is_empty() }
    pub fn selected_index(&self) -> usize { self.selected }
}
```
  `crates/search/src/lib.rs`: `pub mod completion; pub use completion::{CompletionItem, CompletionKind, CompletionModel};`
- [ ] Step: run — `cargo test -p lini-search completion::` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(search): pure CompletionModel — fuzzy rank via nucleo + sort_text/MRU tie-break"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

### Task B2: MRU memory + ranking proptests
**Files:**
- Modify: `crates/search/src/completion.rs` (tests)

- [ ] Step: write the failing test.
```rust
#[test]
fn record_accept_bumps_equal_scored_item() {
    let mut m = CompletionModel::new(vec![item("alpha"), item("alpine")]);
    let mut fm = FuzzyMatcher::new();
    m.record_accept("alpine");
    m.refilter("alp", &mut fm);
    // equal-ish scores → the recently-accepted "alpine" must not rank below "alpha"
    let first = m.ranked().next().unwrap().0.label.clone();
    assert_eq!(first, "alpine");
}
use proptest::prelude::*;
proptest! {
    #[test]
    fn ranked_is_deterministic(labels in prop::collection::vec("[a-z]{1,8}", 1..10), q in "[a-z]{0,4}") {
        let mk = || CompletionModel::new(labels.iter().map(|l| item(l)).collect());
        let mut a = mk(); let mut b = mk(); let mut fm = FuzzyMatcher::new();
        a.refilter(&q, &mut fm); b.refilter(&q, &mut fm);
        let la: Vec<_> = a.ranked().map(|(i,_)| i.label.clone()).collect();
        let lb: Vec<_> = b.ranked().map(|(i,_)| i.label.clone()).collect();
        prop_assert_eq!(la, lb);
    }
}
```
- [ ] Step: run it. `cargo test -p lini-search completion::tests::record_accept_bumps_equal_scored_item` — Expected: FAIL if MRU tie-break is wrong; iterate.
- [ ] Step: minimal implementation — fix `mru_rank`/comparator ordering until both tests pass.
- [ ] Step: run — `cargo test -p lini-search completion::` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "test(search): CompletionModel MRU + determinism proptests"`

Gate: run `cargo xtask check` (green before next task).

## Workstream C: Snippet controller in the editor (`lini-editor`)

### Task C1: `SnippetState` + `EditorView::insert_snippet` + remap-on-edit
**Files:**
- Create: `crates/editor/src/snippet_state.rs`
- Modify: `crates/editor/src/lib.rs` (`mod snippet_state;`), `crates/editor/src/view.rs` (field `snippet: Option<snippet_state::SnippetState>`, `insert_snippet`, hook in `edit_with`)
- Test: `crates/editor/src/view.rs` (gpui test)

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn insert_snippet_selects_first_tabstop(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str(""));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view);
    view.update(vcx, |v, cx| v.insert_snippet("fn ${1:name}() {\n\t$0\n}", cx));
    vcx.run_until_parked();
    // text inserted
    assert_eq!(doc.read_with(vcx, |d,_| d.snapshot().text()), "fn name() {\n\t\n}");
    // first tabstop "name" (bytes 3..7) is selected
    let r = doc.read_with(vcx, |d,_| d.selection().primary());
    assert_eq!((r.anchor.min(r.head), r.anchor.max(r.head)), (3, 7));
}
```
- [ ] Step: run it. `cargo test -p lini-editor insert_snippet_selects_first_tabstop` — Expected: FAIL (`insert_snippet` missing).
- [ ] Step: minimal implementation.
```rust
// crates/editor/src/snippet_state.rs
use lini_text::SnippetSession;
pub struct SnippetState { pub session: SnippetSession }

// crates/editor/src/view.rs — add field + methods
impl EditorView {
    /// Insert a snippet at the primary caret: render, insert through the edit chokepoint,
    /// start a session, and select the first tabstop (spec §3.4).
    pub fn insert_snippet(&mut self, src: &str, cx: &mut Context<Self>) {
        let (offset, rendered) = {
            let doc = self.document.read(cx);
            let off = doc.selection().primary().min();
            let snip = lini_text::Snippet::parse(src);
            (off, snip.render(&PlainVars))
        };
        let text = rendered.text.clone();
        self.edit_with(move |buf, sel| {
            let r = sel.primary(); crate::input::insert_text_at(buf, r.min()..r.max(), &text)
        }, cx);
        if let Some(session) = lini_text::SnippetSession::start(&rendered, offset) {
            let sel = ranges_to_selection(session.current());
            self.document.update(cx, |d, _| d.set_selection(sel));
            self.snippet = Some(crate::snippet_state::SnippetState { session });
            cx.notify();
        }
    }
}
struct PlainVars; impl lini_text::VariableResolver for PlainVars { fn resolve(&self, _n: &str) -> Option<String> { None } }
fn ranges_to_selection(ranges: &[std::ops::Range<usize>]) -> lini_text::Selection {
    let rs = ranges.iter().map(|r| lini_text::SelectionRange { anchor: r.start, head: r.end }).collect();
    lini_text::Selection::new(rs, 0)
}
```
  Add `input::insert_text_at(buf, range, text)` (a small variant of `insert_text` that takes an explicit range). In `edit_with`, after `applied = Some((change, ..))`, add: `if let Some(s) = self.snippet.as_mut() { s.session.remap(&change); }` (guard: only when not the snippet's own insert; simplest is to remap on every applied change and let navigation re-read).
- [ ] Step: run — `cargo test -p lini-editor insert_snippet_selects_first_tabstop` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(editor): SnippetState + insert_snippet, first-tabstop selection, remap-on-edit"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

### Task C2: Tab / Shift-Tab navigation + `inSnippet` context + placeholder highlight
**Files:**
- Modify: `crates/editor/src/input.rs` (actions `SnippetNext`, `SnippetPrev` + bindings), `crates/editor/src/view.rs` (handlers, clear-on-final, `inSnippet` key context, feed `snippet_highlights` to element), `crates/editor/src/element.rs` (`snippet_highlights` field + paint loop)
- Test: `crates/editor/src/view.rs` gpui test + `crates/editor/src/element.rs` gather test

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn tab_advances_through_tabstops(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(crate::input::default_keymap()));
    let doc = cx.new(|_cx| Document::from_str(""));
    let (view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.focus(&view);
    view.update(vcx, |v, cx| v.insert_snippet("f(${1:a}, ${2:b})$0", cx));
    vcx.run_until_parked();
    view.update(vcx, |v, cx| v.on_snippet_next(&crate::input::SnippetNext, &mut *vcx_window(), cx)); // or simulate "tab"
    vcx.run_until_parked();
    let r = doc.read_with(vcx, |d,_| d.selection().primary());
    assert_eq!((r.min(), r.max()), (6, 7)); // $2 = "b"
}
```
  (Prefer driving via `vcx.simulate_keystrokes("tab")` once the binding is added, gated `when: inSnippet`.)
- [ ] Step: run it. `cargo test -p lini-editor tab_advances_through_tabstops` — Expected: FAIL (action/handler missing).
- [ ] Step: minimal implementation — add to the `actions!` set `SnippetNext, SnippetPrev`; `bind_command` arms `editor.snippetNext`/`editor.snippetPrev`; keymap TOML binds `tab`/`shift-tab` with `when: inSnippet`. Handlers:
```rust
fn on_snippet_next(&mut self, _: &SnippetNext, _w: &mut Window, cx: &mut Context<Self>) {
    let done = if let Some(s) = self.snippet.as_mut() { !s.session.advance() } else { return };
    if done { self.snippet = None; }
    else if let Some(s) = self.snippet.as_ref() {
        let sel = ranges_to_selection(s.session.current());
        self.document.update(cx, |d,_| d.set_selection(sel));
    }
    self.push_snippet_highlights(cx);
    cx.notify();
}
```
  `push_snippet_highlights` collects all non-active tabstop ranges into `EditorElement`'s new `snippet_highlights` field (mirror `set_find_highlights`). In `element.rs`, add `snippet_highlights: Vec<Range<usize>>` and a paint block cloned from the `find_spans` loop with a distinct color const `SNIPPET_HIGHLIGHT_COLOR`. Emit `inSnippet` in the view's key context when `self.snippet.is_some()` (add `.key_context(...)` conditional or a second context flag).
- [ ] Step: run — `cargo test -p lini-editor` (snippet tests) — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(editor): snippet Tab/Shift-Tab nav, inSnippet context, placeholder highlights"`

Gate: run `cargo xtask check` (green before next task).

## Workstream D: Completion pipeline + suggest widget (`lini-workbench`)

> Depends on the widgets-ui content-widget framework (`docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`) and the language-features LSP client (`…-language-features-design.md`). Build against the `CompletionSource` seam; a stub source keeps these tasks testable before the real client lands.

### Task D1: `CompletionSource` seam + `SuggestView` model host (open/filter/navigate)
**Files:**
- Create: `crates/workbench/src/completion/mod.rs`, `crates/workbench/src/completion/source.rs`, `crates/workbench/src/completion/suggest.rs`
- Modify: `crates/workbench/src/lib.rs` (`mod completion;`)
- Test: `crates/workbench/src/completion/suggest.rs` gpui tests

- [ ] Step: write the failing test.
```rust
#[gpui::test]
async fn suggest_opens_filters_and_navigates(cx: &mut TestAppContext) {
    let items = vec![ci("format!"), ci("for"), ci("foobar")];
    let view = cx.new(|cx| SuggestView::new(StubSource(items), cx));
    view.update(cx, |v, cx| v.open_with_prefix("fo", cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert!(v.model().len() >= 2));
    view.update(cx, |v, cx| v.select_next(cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.model().selected_index(), 1));
}
```
  (`ci(label)` builds a `CompletionItem`; `StubSource` returns a fixed list.)
- [ ] Step: run it. `cargo test -p lini-workbench suggest_opens_filters_and_navigates` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation — `source.rs` defines `pub trait CompletionSource { fn request(&self, snap: &Snapshot, offset: usize) -> Vec<CompletionItem>; }` (sync stub form; the async LSP form wraps `Task`). `suggest.rs`:
```rust
pub struct SuggestView<S: CompletionSource> { source: S, model: CompletionModel, matcher: FuzzyMatcher, open: bool, prefix: String }
impl<S: CompletionSource> SuggestView<S> {
    pub fn new(source: S, _cx: &mut Context<Self>) -> Self { Self { source, model: CompletionModel::new(vec![]), matcher: FuzzyMatcher::new(), open: false, prefix: String::new() } }
    pub fn open_with_items(&mut self, items: Vec<CompletionItem>, prefix: &str, cx: &mut Context<Self>) {
        self.model = CompletionModel::new(items); self.prefix = prefix.into();
        self.model.refilter(prefix, &mut self.matcher); self.open = true; cx.notify();
    }
    pub fn set_prefix(&mut self, p: &str, cx: &mut Context<Self>) { self.prefix = p.into(); self.model.refilter(p, &mut self.matcher); cx.notify(); }
    pub fn select_next(&mut self, cx: &mut Context<Self>) { self.model.select_next(); cx.notify(); }
    pub fn select_prev(&mut self, cx: &mut Context<Self>) { self.model.select_prev(); cx.notify(); }
    pub fn model(&self) -> &CompletionModel { &self.model }
    pub fn is_open(&self) -> bool { self.open }
    pub fn close(&mut self, cx: &mut Context<Self>) { self.open = false; cx.notify(); }
}
```
- [ ] Step: run — `cargo test -p lini-workbench suggest_` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(workbench): CompletionSource seam + SuggestView (open/filter/navigate)"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

### Task D2: Accept (literal + accept-as-snippet) + commit characters
**Files:**
- Modify: `crates/workbench/src/completion/suggest.rs`, `crates/workbench/src/pane/*` (wire `SuggestView` next to `FindView`; accept calls the active `EditorView`)
- Test: `crates/workbench/src/completion/suggest.rs` + a pane integration gpui test

- [ ] Step: write the failing test.
```rust
#[gpui::test]
async fn accept_inserts_over_replace_range_and_routes_snippet(cx: &mut TestAppContext) {
    // plain item
    let mut it = ci("println"); it.replace = 0..2; // replaces "pr"
    let view = cx.new(|cx| SuggestView::new(StubSource(vec![it.clone()]), cx));
    view.update(cx, |v, cx| v.open_with_items(vec![it], "pr", cx));
    cx.run_until_parked();
    let accepted = view.update(cx, |v, cx| v.take_accept(cx)).unwrap();
    assert_eq!(accepted.replace, 0..2);
    assert_eq!(accepted.text, "println");
    assert!(!accepted.as_snippet);
}
#[test]
fn commit_char_flag_is_recognized() {
    let mut it = ci("map"); it.commit_characters = vec!['('];
    assert!(is_commit_char(&it, '('));
    assert!(!is_commit_char(&it, 'x'));
}
```
- [ ] Step: run it. `cargo test -p lini-workbench accept_inserts_over_replace_range_and_routes_snippet` — Expected: FAIL.
- [ ] Step: minimal implementation — `AcceptedCompletion { replace: Range<usize>, text: String, as_snippet: bool }`; `SuggestView::take_accept` reads `model.selected()`, calls `model.record_accept(label)`, returns the accepted payload and closes. The pane, on accept, calls either `editor_view.insert_snippet(&text, cx)` (when `as_snippet`) or an `editor_view.replace_range(replace, &text, cx)` helper (a thin `edit_with`). Commit-char path (INT-D7): when the widget is open and the typed char is in the selected item's `commit_characters`, the pane accepts then re-dispatches the char.
- [ ] Step: run — `cargo test -p lini-workbench accept_ commit_char_` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(workbench): suggest accept (literal + snippet route) + commit characters"`

Gate: run `cargo xtask check` (green before next task).

### Task D3: Suggest widget render (content widget) + docs panel + O(visible) gate + trigger keymap
**Files:**
- Modify: `crates/workbench/src/completion/suggest.rs` (Render impl via widgets-ui content widget), `crates/commands/src/*` (keymap: `editor.triggerSuggest` = `ctrl-space`; `up`/`down` gated `when: suggestOpen`), `crates/workbench/src/*` context keys (`suggestOpen`)
- Test: `crates/workbench/src/completion/suggest.rs` draw/probe test

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn suggest_list_realizes_only_visible_rows(cx: &mut TestAppContext) {
    // 5000 items, 20-row viewport → bounded realized rows, independent of N
    let small = realized_rows(cx, 50);
    let huge  = realized_rows(cx, 5000);
    assert_eq!(small, huge);
    assert!(huge <= 22);
}
```
  (`realized_rows` draws the suggest content widget via `VisualTestContext::draw` and reads a `suggest_realized()` probe mirroring `overlay_realized`.)
- [ ] Step: run it. `cargo test -p lini-workbench suggest_list_realizes_only_visible_rows` — Expected: FAIL (no render/probe).
- [ ] Step: minimal implementation — implement `Render` for `SuggestView` mounting a widgets-ui content widget anchored at `model.selected().replace.start`; virtualize rows with the `overlay::element` O(visible) approach and add a `suggest_realized` probe (gated `#[cfg(any(test, feature = "perf-probe"))]`). Each row: kind icon + label with matched-char emphasis (`ranked()` match indices) + right-aligned `detail`; render `documentation` in a side panel when the selected item has it. Add `suggestOpen` context key set by the pane while the widget is open; add the keymap bindings.
- [ ] Step: run — `cargo test -p lini-workbench suggest_` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(workbench): suggest content-widget render + docs panel + O(visible) gate + ⌃Space"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

## Workstream E: Signature / parameter hints (`lini-workbench`)

### Task E1: `SignatureState` active-parameter model + `SignatureView` content widget
**Files:**
- Create: `crates/workbench/src/completion/signature.rs`
- Modify: `crates/workbench/src/completion/mod.rs`, `crates/commands/src/*` (keymap: `editor.triggerParameterHints` = `ctrl-shift-space`)
- Test: `crates/workbench/src/completion/signature.rs` tests

- [ ] Step: write the failing test.
```rust
#[test]
fn active_parameter_from_comma_count() {
    // "foo(a, b, |c)" → caret after 2 commas inside the call → active param 2
    assert_eq!(active_param_for_offset("foo(a, b, c)", 9), 2);
    assert_eq!(active_param_for_offset("foo(a)", 4), 0);
}
#[gpui::test]
fn signature_view_emphasizes_active_param(cx: &mut TestAppContext) {
    let sig = SignatureInfo { label: "fn f(a: u8, b: u8)".into(), parameters: vec![5..10, 12..17], documentation: None };
    let view = cx.new(|cx| SignatureView::new(cx));
    view.update(cx, |v, cx| v.show(SignatureState { signatures: vec![sig], active_signature: 0, active_parameter: 1 }, cx));
    cx.run_until_parked();
    view.read_with(cx, |v, _| assert_eq!(v.active_param_range(), Some(12..17)));
}
```
- [ ] Step: run it. `cargo test -p lini-workbench active_parameter_from_comma_count` — Expected: FAIL (module missing).
- [ ] Step: minimal implementation — `SignatureInfo`, `SignatureState`, `active_param_for_offset` (scan from the enclosing `(` counting top-level commas, respecting nested parens), and `SignatureView` with `show`/`hide` rendering the active signature label through a widgets-ui content widget anchored above the caret, emphasizing `parameters[active_parameter]` (bold/underline run) with an `n/m` overload counter.
- [ ] Step: run — `cargo test -p lini-workbench signature active_param` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(workbench): signature hints — active-param model + content-widget view"`

Gate: run `cargo xtask check` (green before next task).

### Task E2: Signature triggering (`(` / `,` open, `)` / escape dismiss) via `SignatureSource`
**Files:**
- Modify: `crates/workbench/src/completion/signature.rs` (+ `SignatureSource` trait), `crates/workbench/src/pane/*` (trigger wiring)
- Test: pane gpui test

- [ ] Step: write the failing test.
```rust
#[gpui::test]
async fn typing_open_paren_shows_signature(cx: &mut TestAppContext) {
    // pane with a doc "foo" + a stub SignatureSource; type '(' → SignatureView visible
    let (pane, vcx) = new_pane_with_doc(cx, "foo");
    vcx.simulate_keystrokes("(");
    vcx.run_until_parked();
    pane.read_with(vcx, |p, cx| assert!(p.signature_view().read(cx).is_visible()));
}
```
- [ ] Step: run it. `cargo test -p lini-workbench typing_open_paren_shows_signature` — Expected: FAIL.
- [ ] Step: minimal implementation — `SignatureSource::request(snap, offset) -> Option<SignatureState>`; the pane observes editor edits, and on `(`/`,` requests + `show`, on `)`/escape/caret-leaves-call `hide`. Re-request updates `active_parameter` as commas are typed.
- [ ] Step: run — `cargo test -p lini-workbench typing_open_paren_shows_signature` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(workbench): signature triggering on ( and , via SignatureSource"`

Gate: run `cargo xtask check` (green before next task).

## Workstream F: Inline (ghost-text) AI completions (`lini-editor`)

### Task F1: `InlineCompletionProvider` seam + `EditorView` ghost state (epoch-guarded)
**Files:**
- Create: `crates/editor/src/inline_completion.rs`
- Modify: `crates/editor/src/lib.rs` (`mod inline_completion;`), `crates/editor/src/view.rs` (provider + ghost fields, request+debounce, clear-on-edit)
- Test: `crates/editor/src/view.rs` gpui test

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn provider_sets_ghost_and_edit_clears_it(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("let x = "));
    let (view, vcx) = cx.add_window_view(|window, cx| {
        let mut v = EditorView::new(doc.clone(), window, cx);
        v.set_inline_provider(Box::new(StaticInlineProvider { text: "42;".into() }));
        v
    });
    vcx.focus(&view);
    view.update(vcx, |v, cx| v.request_inline_completion(cx));
    vcx.run_until_parked();
    view.read_with(vcx, |v, _| assert_eq!(v.ghost().map(|g| g.text.as_str()), Some("42;")));
    // any edit clears the ghost
    view.update(vcx, |v, cx| v.edit_insert("z", cx));
    vcx.run_until_parked();
    view.read_with(vcx, |v, _| assert!(v.ghost().is_none()));
}
```
- [ ] Step: run it. `cargo test -p lini-editor provider_sets_ghost_and_edit_clears_it` — Expected: FAIL (seam missing).
- [ ] Step: minimal implementation.
```rust
// crates/editor/src/inline_completion.rs
use lini_text::Snapshot;
#[derive(Clone, Debug)]
pub struct InlineCompletion { pub text: String, pub range: std::ops::Range<usize> }
pub trait InlineCompletionProvider: 'static { fn request(&self, snap: &Snapshot, offset: usize) -> Option<InlineCompletion>; }
#[cfg(test)]
pub struct StaticInlineProvider { pub text: String }
#[cfg(test)]
impl InlineCompletionProvider for StaticInlineProvider {
    fn request(&self, _snap: &Snapshot, offset: usize) -> Option<InlineCompletion> {
        Some(InlineCompletion { text: self.text.clone(), range: offset..offset })
    }
}
```
  `EditorView`: fields `inline: Option<Box<dyn InlineCompletionProvider>>`, `ghost: Option<InlineCompletion>`, `inline_epoch: u64`. `request_inline_completion` snapshots + caret, runs the provider off-thread (`cx.background_executor().spawn`) under an epoch guard (mirror `spawn_reparse`), installs `ghost` only if current, `cx.notify()`. Clear `ghost` at the top of `edit_with` and `move_selection` (unless the edit is the accept itself). Expose `ghost()` + `set_inline_provider`.
- [ ] Step: run — `cargo test -p lini-editor provider_sets_ghost_and_edit_clears_it` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(editor): InlineCompletionProvider seam + epoch-guarded ghost state"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

### Task F2: Ghost-text rendering in `EditorElement` (dimmed run, O(visible) gate)
**Files:**
- Modify: `crates/editor/src/element.rs` (`ghost_text: Option<GhostText>` field + paint block + `GHOST_COLOR`), `crates/editor/src/view.rs` (pass ghost to element in `render`)
- Test: `crates/editor/src/element.rs` VisualTestContext draw tests

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn ghost_text_paints_without_panic_and_is_bounded(cx: &mut TestAppContext) {
    let text = "x\n".repeat(5000);
    let doc = cx.new(|_cx| Document::from_str(&text));
    let (_v, vcx) = cx.add_window_view(|_w, _c| gpui::Empty);
    let space = size(AvailableSpace::Definite(px(800.0)), AvailableSpace::Definite(px(280.0)));
    bytes_shaped_reset();
    vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _c| {
        let mut el = EditorElement::new(doc.clone(), 0.0, std::rc::Rc::new(std::cell::Cell::new(1.0)),
            None, std::rc::Rc::new(lini_config::default_dark_theme()), None, None, Vec::new());
        el.set_ghost_text(Some(GhostText { row: 0, col: 1, text: "GHOST\nLINE".into() }));
        el
    });
    assert!(bytes_shaped() <= 16 * MAX_SHAPED_BYTES); // still O(visible)
}
```
- [ ] Step: run it. `cargo test -p lini-editor ghost_text_paints_without_panic_and_is_bounded` — Expected: FAIL (`GhostText`/`set_ghost_text` missing).
- [ ] Step: minimal implementation — add `pub struct GhostText { pub row: usize, pub col: usize, pub text: String }`, a `ghost_text: Option<GhostText>` field + `set_ghost_text` (or a `new` arg), and a paint block AFTER the glyph lines: if `ghost.row` is within `visible`, for each ghost line shape a single dimmed `TextRun` (`GHOST_COLOR`, low alpha) via `window.text_system().shape_line` and `line.paint` at `(x_for_index(col) for first line / bounds.left for continuations, row_top(row+k))`; `note_bytes_shaped(ghost_line.len())` so the ghost counts toward the budget. Suppress when the row is scrolled out (like the caret). In `view.rs::render`, compute `GhostText` from `self.ghost` (`snap.byte_to_point(range.start)`) and pass it in.
- [ ] Step: run — `cargo test -p lini-editor ghost_text_` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(editor): ghost-text render — dimmed shape_line run, O(visible) budgeted"`

Gate: run `cargo xtask check` (green before next task).

### Task F3: Accept ghost text (`tab`) + word-accept + trigger keymap
**Files:**
- Modify: `crates/editor/src/input.rs` (`AcceptInlineCompletion`, `AcceptInlineWord`, `RequestInlineCompletion` actions + bindings), `crates/editor/src/view.rs` (handlers), `crates/commands/src/*` (keymap: `tab` `when: hasGhostText && !inSnippet && !suggestOpen`; `alt-\` request)
- Test: `crates/editor/src/view.rs` gpui test

- [ ] Step: write the failing test.
```rust
#[gpui::test]
fn tab_accepts_ghost_text(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.bind_keys(crate::input::default_keymap()));
    let doc = cx.new(|_cx| Document::from_str("let x = "));
    let (view, vcx) = cx.add_window_view(|window, cx| {
        let mut v = EditorView::new(doc.clone(), window, cx);
        v.set_inline_provider(Box::new(StaticInlineProvider { text: "42;".into() }));
        v
    });
    vcx.focus(&view);
    view.update(vcx, |v, cx| { let end = doc.read(cx).snapshot().len_bytes();
        doc.update(cx, |d,_| d.set_selection(lini_text::Selection::cursor(end))); v.request_inline_completion(cx); });
    vcx.run_until_parked();
    view.update(vcx, |v, cx| v.on_accept_inline(&crate::input::AcceptInlineCompletion, &mut *vcx_window(), cx));
    vcx.run_until_parked();
    assert_eq!(doc.read_with(vcx, |d,_| d.snapshot().text()), "let x = 42;");
}
```
  (Prefer `vcx.simulate_keystrokes("tab")` once the binding + `hasGhostText` context are wired.)
- [ ] Step: run it. `cargo test -p lini-editor tab_accepts_ghost_text` — Expected: FAIL (action/handler missing).
- [ ] Step: minimal implementation — add the actions to `actions!` + `bind_command`; keymap TOML bindings with the `when` guards; `hasGhostText` context in the view. `on_accept_inline` inserts `ghost.text` over `ghost.range` via `edit_with` (marking the edit so it does not clear the ghost prematurely, then clears `ghost`); `on_accept_inline_word` inserts only the first word (first run up to a word boundary — use the word-line-editing classifier if available, else the local `is_word` from `view::word_range`). `RequestInlineCompletion` calls `request_inline_completion`.
- [ ] Step: run — `cargo test -p lini-editor tab_accepts_ghost_text` — Expected: PASS.
- [ ] Step: commit. `git add -A && git commit -m "feat(editor): accept ghost text (tab / word) + inline trigger keybindings"`

Gate: run `cargo xtask check` (green before next task). [REVIEW]

## Final self-review (feature → task coverage)

- Feature 1 (Completion pipeline + suggest widget) → **B1, B2, D1, D2, D3**.
- Feature 2 (Signature / parameter hints) → **E1, E2**.
- Feature 3 (Snippet engine) → **A1, A2, A3, A4** (pure) + **C1, C2** (editor wiring).
- Feature 4 (Inline ghost-text completions) → **F1, F2, F3**.

All four features map to at least one task; pure cores (snippet in `text`, completion in `search`) are built and proptested before any GPUI wiring; the two enabler-dependent workstreams (D, E) build against explicit source seams so they compile and test against stubs before the widgets-ui + LSP-client enablers land.

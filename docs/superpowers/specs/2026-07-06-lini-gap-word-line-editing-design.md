# Lini Gap — Word & Line Editing (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 1

**Goal:** Give lini the everyday text-manipulation verbs a code editor is judged by — real word/subword motion and deletion, Tab/indent handling, auto-indent on newline, and the full family of line operations (move, duplicate, delete, join, sort, case, comment) — built as pure, proptested transforms in `text` and wired through the existing `Buffer::apply` chokepoint.

---

## 1. Summary

Today lini moves the caret one grapheme at a time and edits one grapheme at a time. `WordLeft`/`WordRight` are *bound* (`alt-left`/`alt-right`) but stubbed to single-grapheme motion (`crates/editor/src/view.rs` ~L531–539), there is no notion of a "word" boundary, no Tab handling beyond inserting a literal tab, no auto-indent, and none of the line verbs (move/duplicate/delete/join/sort/comment/case) exist. This area fills that gap.

The work fits lini's layering cleanly:

- **`text` (L1, pure, proptested)** gains the **word/subword boundary classifier** (`motion::word_boundary`, this area's owned enabler) and a new `edit_ops` module of pure line/word/case/comment/indent **transforms**. Each transform takes `(&Buffer, &Selection, params)` and returns a `Transaction` — no GPUI, fully headless, proptestable against string oracles.
- **`syntax` (L2)** gains a tiny **per-language config table** (`lang_config`) mapping `LanguageId` → indent unit + comment tokens. This is the minimal config the auto-indent (feature 3) and comment-toggle (feature 7) features need; it lives next to `grammar`/`language_for_path` because comment/indent conventions are a property of the grammar. The *pure* transforms in `text` never see `LanguageId` — they take plain params (`&str` comment token, `IndentConfig`), so L1 stays language-agnostic.
- **`editor` (L4)** wires new `actions!` + `on_*` handlers that call the pure transforms and funnel every result through `EditorView::edit_with` → `Document::apply` → `Buffer::apply`. Motions call `move_selection`; edits call `edit_with`. No new render path is needed — these are all buffer edits.
- **`commands`** gains data-driven keymap rows in `crates/commands/keymaps/default.toml`.

**What it unlocks:** the muscle-memory verbs (`⌥←/→`, `⌥⌫`, `Tab`/`⇧Tab`, `⌥↑/↓`, `⇧⌥↑/↓`, `⌘⇧K`, `⌘/`, `⌘↵`, sort/case/join). **What it depends on:** the usable **multi-cursor core** (`docs/superpowers/specs/2026-07-06-lini-gap-cursor-selection-design.md`) is the eventual driver for applying these over *all* selection ranges; this area operates on `sel.primary()` today but structures every transform to be range-list-ready (WLE-D8). No decorations/view-model/widget enablers are needed. This area **owns** the word/subword classifier and the per-language indent/comment config; other areas reference them rather than redefining them.

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| WLE-D1 | Where does the word-boundary classifier live? | **`text::motion` as `CharClass` + `Buffer::{next,prev}_word_boundary` (recommended).** Pure, proptestable, reused by motion *and* delete. Not in `editor` (would not be proptestable) and not tree-sitter-driven (over-kill; boundaries are lexical). |
| WLE-D2 | Subword (camel/snake) — how exposed? | **Separate `WordPartLeft/Right` + `DeleteWordPartLeft/Right` actions** backed by `Buffer::{next,prev}_subword_boundary`. Keeps plain word motion cheap; subword is opt-in (`⌃←/→` on macOS, `⌥` chords elsewhere). |
| WLE-D3 | Where do indent-unit / comment-token configs live? | **A `syntax::lang_config` table (`LanguageId → IndentConfig + CommentConfig`); the pure `text` transforms take plain params.** Recommended: keeps L1 language-agnostic, keeps the language table next to the grammar table. |
| WLE-D4 | Default indentation? | **Soft tabs, width 4 (`IndentConfig { use_spaces: true, tab_width: 4 }`).** A compile-time default now; the field set is shaped to later be sourced from `lini_config` (noted, not built here). |
| WLE-D5 | How is a multi-line line-op expressed as an edit? | **One contiguous `ChangeSet::replace` over the affected line block** (`[start_of_first_line .. end_of_last_line]`), transforming that block's text. Uses the single `Buffer::apply` chokepoint, is O(edit), and never needs multi-region compose. Recommended. |
| WLE-D6 | Auto-indent algorithm? | **Whitespace-continuation + one extra unit after an "opener" line** (line ends with `{`/`(`/`[` or, for colon-block languages, `:`). Heuristic, no tree-sitter indent queries (deferred to the language-features area). |
| WLE-D7 | Comment-toggle semantics? | **VS Code style:** if every non-blank line in the selection is already line-commented, *uncomment*; otherwise *comment* at the minimum indent column. Block comment wraps/unwraps the exact selection span. |
| WLE-D8 | Multi-cursor scope now? | **Operate on `sel.primary()`, but every transform is written to fold over `sel.ranges()`** (each returns a `Transaction` built from a composed/max-region change). Full N-range execution lands with the cursor-selection enabler; this area does not block on it. |
| WLE-D9 | Case-transform / transpose target when no selection? | **The word under the caret** (via the new word classifier) for case transforms; the two graphemes straddling the caret for transpose. |
| WLE-D10 | `Home` behavior? | **Smart-home toggle:** first press → first non-whitespace column; second press (already there) → column 0. Rebinds `editor.lineStart`. |

## 3. Architecture

All pure transforms live in a new `crates/text/src/edit_ops.rs` and return `lini_text::Transaction` (fields are public: `changes`, `selection`, `origin`, `add_to_history`). They build the change with `ChangeSet::replace(buf.len_bytes(), lo..hi, &new_text)` and set an explicit post-edit `Selection`. The editor wires each with a thin `on_*` handler that calls `edit_with` (edits) or `move_selection` (motions), reusing the exact seams `on_backspace`/`on_move_left` already use.

### 3.1 Real word motion + word/subword delete (Feature 1)

**Pure model (`crates/text/src/motion.rs`, extended):** a lexical character classifier and four boundary probes.

```rust
/// Character class for word-wise motion (VS Code / CodeMirror lexical model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass { Whitespace, Word, Punctuation }

/// Classify a scalar: word = alphanumeric or `_` or any non-ASCII alphabetic; space/tab/newline
/// = whitespace; everything else = punctuation.
pub fn classify(c: char) -> CharClass { /* is_alphanumeric()||'_'||(!is_ascii()&&is_alphabetic()) → Word … */ }

impl Buffer {
    /// End of the next word to the right: skip a run of whitespace, then consume one run of a
    /// single non-whitespace class. Clamped to `len_bytes()`; always lands on a char boundary.
    pub fn next_word_boundary(&self, byte: usize) -> usize { /* windowed char scan, mirrors next_grapheme_boundary */ }
    /// Start of the previous word to the left (symmetric).
    pub fn prev_word_boundary(&self, byte: usize) -> usize { /* … */ }
    /// Subword variant: additionally breaks at camelCase humps (lower→Upper), digit↔letter
    /// transitions, and `_` runs (snake_case).
    pub fn next_subword_boundary(&self, byte: usize) -> usize { /* … */ }
    pub fn prev_subword_boundary(&self, byte: usize) -> usize { /* … */ }
}
```

The windowed-scan shape copies `next_grapheme_boundary` (char-aligned window that widens if the run exceeds it), so multibyte text stays boundary-safe.

**Render/interaction (`crates/editor/src/input.rs` + `view.rs`):** replace the stubs. New pure `input` fns and handlers:

```rust
// input.rs
pub fn word_left(buf: &Buffer, sel: &Selection) -> Selection {
    let p = buf.prev_word_boundary(sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: p, head: p }], 0)
}
pub fn word_right(buf: &Buffer, sel: &Selection) -> Selection { /* next_word_boundary */ }
pub fn select_word_left(buf: &Buffer, sel: &Selection) -> Selection { /* keep anchor, head=prev_word_boundary */ }
pub fn delete_word_left(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError> {
    let r = sel.primary(); let (lo, hi) = (r.min(), r.max());
    if lo != hi { return Transaction::edit(buf.len_bytes(), lo..hi, "", Origin::Command); }
    let start = buf.prev_word_boundary(lo);
    Transaction::edit(buf.len_bytes(), start..lo, "", Origin::Command)
}
```

`view.rs`: `on_word_left`/`on_word_right` now call `word_left`/`word_right`; new `on_select_word_left/right`, `on_delete_word_left/right`, `on_word_part_left/right`, `on_delete_word_part_left/right`. New `actions!`: `SelectWordLeft, SelectWordRight, DeleteWordLeft, DeleteWordRight, WordPartLeft, WordPartRight, DeleteWordPartLeft, DeleteWordPartRight`. `word_range()` in `view.rs` (double-click) is refactored to reuse `classify`.

**Files:** Modify `crates/text/src/motion.rs`; modify `crates/editor/src/input.rs` (actions, bind_command, fns); modify `crates/editor/src/view.rs` (handlers, `.on_action`); modify `crates/commands/keymaps/default.toml`.

### 3.2 Indentation: Tab, soft tabs, indent/outdent (Feature 2)

**Pure model (`text::edit_ops`):** an `IndentConfig` (defined in `syntax::lang_config`, imported by params only) plus three transforms.

```rust
// syntax/src/lang_config.rs
#[derive(Debug, Clone, Copy)]
pub struct IndentConfig { pub use_spaces: bool, pub tab_width: usize }
impl Default for IndentConfig { fn default() -> Self { Self { use_spaces: true, tab_width: 4 } } }

// text/src/edit_ops.rs — plain params, no LanguageId
/// The literal string one Tab inserts: `tab_width` spaces (soft) or "\t" (hard), aligned to the
/// next tab stop from `col` when soft.
pub fn tab_insert(buf: &Buffer, sel: &Selection, use_spaces: bool, tab_width: usize) -> Result<Transaction, TextError>;
/// Indent every line touched by the selection by one unit (block edit, WLE-D5).
pub fn indent_lines(buf: &Buffer, sel: &Selection, use_spaces: bool, tab_width: usize) -> Result<Transaction, TextError>;
/// Remove up to one unit of leading whitespace from every touched line.
pub fn outdent_lines(buf: &Buffer, sel: &Selection, tab_width: usize) -> Result<Transaction, TextError>;
```

`tab_insert` with a non-empty selection delegates to `indent_lines` (Tab-indents a block, VS Code behavior). Outdent strips `min(leading_ws, tab_width)` columns worth of leading spaces or one leading `\t`.

**Interaction:** `Tab` → `editor.tab` (was: literal tab via `on_key_down`); `⇧Tab` → `editor.outdent`. New `actions!`: `Tab, Outdent`. Handlers call `edit_with`. Selection after indent/outdent preserves the block selection (shifted by the inserted/removed columns) via `Transaction.selection`.

**Files:** Create `crates/text/src/edit_ops.rs`; modify `crates/text/src/lib.rs`; create `crates/syntax/src/lang_config.rs`; modify `crates/syntax/src/lib.rs`; modify `crates/editor/src/input.rs`, `view.rs`, `default.toml`.

### 3.3 Auto-indent on newline (Feature 3)

**Pure model (`text::edit_ops`):**

```rust
/// Newline that continues the current line's leading whitespace, plus one extra unit when the
/// line before the caret ends with an opener (`{`/`(`/`[`) or, for colon-block langs, `:`.
pub fn newline_with_indent(
    buf: &Buffer, sel: &Selection, cfg: IndentConfig, colon_blocks: bool,
) -> Result<Transaction, TextError>;
```

It reads the caret's line, copies leading whitespace up to the caret, appends one `indent_unit` if the char immediately left of the caret is an opener (or the line's last non-ws is `:` when `colon_blocks`). Inserts `"\n" + indent` and places the caret after the indent.

**Language input:** `colon_blocks` and `cfg` come from `syntax::lang_config::indent_config(lang)` (Python/YAML → colon blocks; braces for the rest). The view stores the resolved `IndentConfig`/`colon_blocks` (from its `Option<LanguageId>`); plain-text mode uses `IndentConfig::default()` with `colon_blocks=false`, giving pure whitespace continuation.

**Interaction:** `on_insert_newline` swaps `insert_text(buf, sel, "\n")` for `edit_ops::newline_with_indent(buf, sel, self.indent_cfg, self.colon_blocks)`.

**Files:** modify `crates/text/src/edit_ops.rs`; add `indent_config()` to `crates/syntax/src/lang_config.rs`; add `indent_cfg: IndentConfig` + `colon_blocks: bool` fields to `EditorView` (`view.rs`); modify `on_insert_newline`.

### 3.4 Line operations: move, duplicate, delete, copy, join (Feature 4)

**Pure model (`text::edit_ops`):** each is a single block `replace` (WLE-D5). Helper `line_block(buf, sel) -> (start, end, first_row, last_row)` returns the byte span covering all lines the selection touches (from `line_start` of the first to the char after the terminator of the last, or `len_bytes` for the final line).

```rust
pub fn move_lines(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError>; // swap block with neighbor row
pub fn duplicate_lines(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError>;
pub fn delete_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError>;
pub fn copy_line(buf: &Buffer, sel: &Selection, dir: LineDir) -> Result<Transaction, TextError>; // == duplicate for a caret
pub fn join_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError>; // collapse breaks to single spaces

#[derive(Clone, Copy)] pub enum LineDir { Up, Down }
```

`move_lines(Up)` replaces the two-line block `[prev_line_start .. block_end]` with `block_text + prev_line`; the post-edit selection is re-anchored onto the moved block so repeated presses keep moving it. `join_lines` replaces each interior line terminator (and its trailing indent) with a single space, trimming.

**Interaction:** new `actions!`: `MoveLineUp, MoveLineDown, DuplicateLineUp, DuplicateLineDown, DeleteLine, CopyLineUp, CopyLineDown, JoinLines`. Handlers call `edit_with`. Bindings: `⌥↑/↓`, `⇧⌥↑/↓`, `⌘⇧K`, `⌃⇧J`/`⌘J`.

**Files:** modify `crates/text/src/edit_ops.rs`, `crates/editor/src/input.rs`, `view.rs`, `default.toml`.

### 3.5 Sort, reverse, dedup, trim trailing whitespace, insert final newline (Feature 5)

**Pure model (`text::edit_ops`):** each computes over the selected line block (or the whole document when the selection is a bare caret, for trim/final-newline) and emits one `replace`.

```rust
pub fn sort_lines(buf: &Buffer, sel: &Selection, ascending: bool) -> Result<Transaction, TextError>;
pub fn reverse_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError>;
pub fn dedup_lines(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError>;      // drop consecutive/global dups
pub fn trim_trailing_whitespace(buf: &Buffer) -> Result<Transaction, TextError>;          // whole doc, per line
pub fn insert_final_newline(buf: &Buffer) -> Result<Transaction, TextError>;              // ensure exactly one
```

Line splitting preserves the original terminator style per line; `sort`/`reverse`/`dedup` reorder the *content* rows and re-emit terminators so a trailing-newline-less final line is handled. `trim` / `final_newline` are identity (skipped by `edit_with`'s `is_identity` guard) when already clean.

**Interaction:** new `actions!`: `SortLinesAsc, SortLinesDesc, ReverseLines, DedupLines, TrimTrailingWhitespace, InsertFinalNewline`. Palette-only (no default chord for most, per VS Code); registered in `default.toml` with `when = "editorFocused"` but empty/optional keys where VS Code has none. Handlers call `edit_with`.

**Files:** modify `crates/text/src/edit_ops.rs`, `crates/editor/src/input.rs`, `view.rs`, `default.toml`.

### 3.6 Case transforms, transpose, smart-home, insert-line-above/below (Feature 6)

**Pure model (`text::edit_ops`):**

```rust
#[derive(Clone, Copy)] pub enum CaseKind { Upper, Lower, Title, Snake, Camel }
/// Transform the selection, or the word under the caret when collapsed (WLE-D9).
pub fn transform_case(buf: &Buffer, sel: &Selection, kind: CaseKind) -> Result<Transaction, TextError>;
/// Swap the grapheme before the caret with the one after it (caret advances).
pub fn transpose(buf: &Buffer, sel: &Selection) -> Result<Transaction, TextError>;
/// Open a blank, auto-indented line above/below and move the caret onto it.
pub fn insert_line_above(buf: &Buffer, sel: &Selection, cfg: IndentConfig) -> Result<Transaction, TextError>;
pub fn insert_line_below(buf: &Buffer, sel: &Selection, cfg: IndentConfig) -> Result<Transaction, TextError>;
```

`transform_case` uses `classify`/word boundaries to find the word span; Title upper-cases the first letter of each word run; Snake/Camel convert between `snake_case`↔`camelCase` on the token. Smart-home (WLE-D10) is a *motion* in `input.rs`:

```rust
pub fn smart_home(buf: &Buffer, sel: &Selection) -> Selection; // toggle first-non-ws ↔ col 0
```

**Interaction:** new `actions!`: `UpperCase, LowerCase, TitleCase, SnakeCase, CamelCase, Transpose, InsertLineAbove, InsertLineBelow`. Rebind `editor.lineStart` → `smart_home`. Bindings: `⌃T` transpose, `⌘↵` insert-line-below, `⌘⇧↵` insert-line-above, case transforms palette-only.

**Files:** modify `crates/text/src/edit_ops.rs`, `crates/editor/src/input.rs` (`smart_home`, replace `line_start` binding), `view.rs`, `default.toml`.

### 3.7 Toggle line comment / block comment (Feature 7)

**Pure model (`text::edit_ops`):** plain-param transforms; the tokens come from `syntax::lang_config::comment_config(lang)`.

```rust
// syntax/src/lang_config.rs
#[derive(Debug, Clone, Copy)]
pub struct CommentConfig { pub line: Option<&'static str>, pub block: Option<(&'static str, &'static str)> }
pub fn comment_config(lang: LanguageId) -> CommentConfig; // Rust → "//" + ("/*","*/"); Python → "#"; …

// text/src/edit_ops.rs
/// Toggle line comment (WLE-D7): if every non-blank touched line starts (after indent) with
/// `token`, remove it everywhere; else insert `token+" "` at the minimum indent column of all lines.
pub fn toggle_line_comment(buf: &Buffer, sel: &Selection, token: &str) -> Result<Transaction, TextError>;
/// Wrap the selection in `open`/`close`, or unwrap when it is already exactly wrapped.
pub fn toggle_block_comment(buf: &Buffer, sel: &Selection, open: &str, close: &str) -> Result<Transaction, TextError>;
```

Line-comment is a single block `replace`; it aligns insertion to the shared minimum indent so a block comments as a rectangle. Languages without a `line` token fall back to `block` for the line-comment action (VS Code behavior).

**Interaction:** new `actions!`: `ToggleLineComment, ToggleBlockComment`. The view resolves the token from its `Option<LanguageId>` (stored comment config); plain-text/unknown → no-op (returns an identity transaction, skipped). Bindings: `⌘/` line, `⌥⇧A` block.

**Files:** modify `crates/text/src/edit_ops.rs`; add `comment_config()` + `CommentConfig` to `crates/syntax/src/lang_config.rs`; add `comment: CommentConfig` field to `EditorView`; modify `input.rs`, `view.rs`, `default.toml`.

## 4. Definition of Done

- **F1 Word motion/delete:** `⌥←/→` move by real word boundaries (proptest: boundary set matches a `unicode-segmentation` word oracle for the ASCII+punct+multibyte alphabet); `⇧⌥←/→` extend; `⌥⌫`/`⌥Delete` delete word; `⌃←/→` + `⌃⌫` operate on subwords (camel/snake). Boundary probes are total (no panic past `len_bytes()`).
- **F2 Indentation:** `Tab` inserts `tab_width` spaces to the next tab stop (soft) or `\t` (hard); `Tab` with a selection indents the block; `⇧Tab` outdents up to one unit per line; selection is preserved across indent/outdent.
- **F3 Auto-indent:** `Enter` continues leading whitespace; after a `{`/`(`/`[` (or `:` in colon-block langs) it adds one unit; plain-text mode continues whitespace only. Proptest: result's leading whitespace equals the source line's up to caret (+ unit when opener).
- **F4 Line ops:** move up/down (repeatable, selection follows), duplicate up/down, delete line, copy line up/down, join lines — each a single `is_well_formed` change; round-trips under undo.
- **F5 Filters:** sort asc/desc, reverse, dedup, trim trailing ws, insert final newline — proptest each against a `Vec<&str>` split/transform/join oracle; trim/final-newline are no-ops when already clean.
- **F6 Case/transpose/home/open-line:** upper/lower/title/snake/camel over selection-or-word; transpose swaps graphemes and advances the caret; smart-home toggles first-non-ws ↔ col 0; `⌘↵`/`⌘⇧↵` open indented lines.
- **F7 Comment:** `⌘/` toggles line comments (rectangular at min indent; uncomments when all commented); `⌥⇧A` toggles a block comment; language token resolved from `lang_config`; unknown language → no-op.
- **Cross-cutting:** every new action has a `default.toml` row and a `bind_command` arm; `cargo xtask check` green; `text` crate coverage stays ≥ 90%; no `unwrap`/`expect` outside `#[cfg(test)]`.

## 5. Non-goals / explicitly deferred

- **Multi-cursor execution** over all N ranges (owned by the cursor-selection area). Transforms are range-list-ready but driven from `primary()` here.
- **Tree-sitter indentation queries** (`indents.scm`) and reindent-on-paste — the heuristic (WLE-D6) is intentionally lexical; real indent queries belong to the language-features area.
- **Clipboard**-backed cut/copy line (needs the clipboard subsystem, not in scope). `copy_line` here means *duplicate*, not system-clipboard copy.
- **Config-sourced** tab width / insert-spaces / detect-indentation — the `IndentConfig` field set anticipates `lini_config` but the wire-up is deferred.
- **Electric characters** (auto-outdent on typing `}`) and **on-type formatting**.
- **Goal-column memory** interplay (already deferred in `move_vertical`).

## 6. Testing strategy

- **Headless proptests (`text`, the bulk):** classifier boundary probes vs a `unicode-segmentation` word oracle over `[a-zA-Z0-9_ .,;😀é]{0,40}`; each `edit_ops` transform vs a `Vec<String>` split/transform/join oracle (sort/reverse/dedup/move/indent/comment), asserting the applied buffer text equals the oracle *and* the change `is_well_formed`. Totality proptests (no panic for any byte offset / any doc) mirror `motion_fns_are_total_no_panic`. Undo round-trip proptest: `apply(tx); undo()` restores the source for every transform.
- **`syntax::lang_config`:** unit tests pinning each `LanguageId`'s indent/comment tokens.
- **`editor` VisualTestContext::draw dispatch tests:** bind `default_keymap()`, `simulate_keystrokes("alt-right")` / `"tab"` / `"cmd-/"` / `"alt-up"` and assert the resulting `doc.snapshot().text()` / `selection().primary()`, mirroring `arrow_motions_via_dispatch`. One test per feature's headline binding.
- **Keymap migration guard:** extend the existing `default.toml` ↔ `default_keymap()` snapshot oracle so every new binding appears in both.
- **Probe/gate:** no new perf probe needed — every edit is a single `replace`, already covered by the `apply_into` O(edit) gate; add an assertion that block line-ops move only the block's bytes (reuse `bytes_moved`).

## 7. Risks & mitigations

- **CRLF / Unicode line terminators** in line ops: reuse `Buffer::line_end` (strips the full Unicode terminator set) and `line_start` rather than splitting on `'\n'`; proptest the line alphabet with `\r\n` mixed in (as `crlf_never_split_by_edits` does).
- **Boundary safety in the classifier:** copy the char-aligned widening-window discipline of `next_grapheme_boundary`; totality proptest guards against mid-multibyte slices.
- **Selection drift after block edits:** set an explicit post-edit `Selection` on each `Transaction` (don't rely on `map`) so move/indent keep the block selected and repeatable; proptest that a second application keeps moving.
- **Language-config layering leak:** enforce that `text::edit_ops` signatures take only plain params (`&str`, `IndentConfig`), never `LanguageId`; the compiler prevents `text`→`syntax` deps (L1 can't see L2).
- **Comment idempotency:** toggle-then-toggle must restore the original bytes; unit + proptest that `toggle∘toggle == identity` for line and block comment on already-clean input.
- **Empty/last-line edge cases** (no trailing newline, blank lines, caret past end): unit-pin each, and lean on `is_identity`/`is_well_formed` guards so a degenerate transform is skipped rather than corrupting the buffer.

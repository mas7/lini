# Lini Gap — Language Intelligence (LSP Client + Providers) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use markdown checkbox syntax for tracking.

**Goal:** Ship a charter-first `lini-lsp` client crate plus eight language-intelligence features (hover, diagnostics, rename, format, code actions, inlay hints, semantic tokens) wired through the decorations model and widgets onto the existing editor.

**Architecture:** `lini-lsp` (new L3, GPU-free) owns a pure JSON-RPC codec, LSP protocol types, position-encoding conversion over `Snapshot`, and a runtime-agnostic `LspClient` reducer behind an injectable `Transport`. `workbench` (L5) owns the `LspSession` entity that pumps the transport off-thread (the `async_query`/`spawn_reparse` pattern) and translates results into decorations and widgets pushed to `EditorView` — the editor never depends on `lini-lsp`. All buffer mutations funnel through `Buffer::apply`; rendering stays O(visible).

**Tech Stack:** Rust — new crate `lini-lsp` (`serde`, `serde_json`, `thiserror`); modifies `lini-text` (only via existing `Snapshot` API), `lini-editor`, `lini-workbench`, `lini-commands`, `xtask`.

**Spec:** `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md`

---

## Workstream A: `lini-lsp` crate foundation (Feature 1 — LSP client seam)

### Task A1: Scaffold the charter-first `lini-lsp` crate [REVIEW]

**Files:**
- Create: `crates/lsp/AGENTS.md`, `crates/lsp/Cargo.toml`, `crates/lsp/src/lib.rs` (via `cargo xtask new-crate lsp`)
- Modify: `xtask/src/preflight.rs` (`CRATE_DEPS` ~L262–305 add `("lsp", &["core","text","config"])`; `LAYERS` ~L317–329 add `("lsp", 3)`; append `"lsp"` to `workbench`'s allowed dep slice ~L276–287)
- Modify: `Cargo.toml` (workspace already lists `serde`/`serde_json`/`thiserror`)
- Test: `crates/lsp/tests/charter_layering.rs`

- [ ] Step: Run `cargo xtask new-crate lsp` to scaffold charter + Cargo.toml + `lib.rs` with `#![deny(missing_docs)]` and workspace lints.
- [ ] Step: Edit `crates/lsp/AGENTS.md` — state Purpose (headless LSP client core, L3, GPU-free), Public API contract (frame/protocol/convert/client/transport), Allowed dependencies (`core`, `text`, `config`; external `serde`, `serde_json`, `thiserror`; NO `gpui`).
- [ ] Step: Add deps to `crates/lsp/Cargo.toml`:
  ```toml
  [dependencies]
  lini-core = { path = "../core" }
  lini-text = { path = "../text" }
  lini-config = { path = "../config" }
  serde = { workspace = true }
  serde_json = { workspace = true }
  thiserror = { workspace = true }
  ```
- [ ] Step: write the failing layering test:
  ```rust
  // crates/lsp/tests/charter_layering.rs
  #[test]
  fn lsp_manifest_declares_only_allowed_internal_deps() {
      let toml = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
      assert!(toml.contains("lini-core"));
      assert!(toml.contains("lini-text"));
      assert!(!toml.contains("gpui"), "lini-lsp must stay GPU-free");
      assert!(!toml.contains("lini-editor"), "no upward edge");
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp charter_layering` — Expected: FAIL (deps not yet added / crate not wired).
- [ ] Step: Wire the `CRATE_DEPS`/`LAYERS`/`workbench` rows in `xtask/src/preflight.rs` as above; add `#![allow(clippy::unwrap_used, clippy::expect_used)]` at the test module top.
- [ ] Step: run `cargo test -p lini-lsp charter_layering` and `cargo xtask preflight` — Expected: PASS.
- [ ] Step: commit — `git add crates/lsp xtask/src/preflight.rs Cargo.toml && git commit -m "feat(lsp): scaffold charter-first lini-lsp crate at L3"`

Gate: run `cargo xtask check` (green before next task).

### Task A2: JSON-RPC framing codec (`frame.rs`)

**Files:**
- Create: `crates/lsp/src/frame.rs`
- Modify: `crates/lsp/src/lib.rs` (`pub mod frame;`)
- Test: in-module `#[cfg(test)]`

- [ ] Step: write the failing test:
  ```rust
  // crates/lsp/src/frame.rs  #[cfg(test)] mod tests
  #[test]
  fn decode_recovers_encoded_body_split_at_every_boundary() {
      let body = br#"{"jsonrpc":"2.0","id":1}"#;
      let framed = super::encode(body);
      for cut in 0..framed.len() {
          let mut d = super::FrameDecoder::new();
          d.feed(&framed[..cut]);
          d.feed(&framed[cut..]);
          assert_eq!(d.next_message().as_deref(), Some(&body[..]));
      }
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp frame` — Expected: FAIL (no `encode`/`FrameDecoder`).
- [ ] Step: minimal implementation:
  ```rust
  //! JSON-RPC `Content-Length` framing (pure).
  /// Frame a JSON body with the LSP `Content-Length` header.
  pub fn encode(body: &[u8]) -> Vec<u8> {
      let mut out = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
      out.extend_from_slice(body);
      out
  }
  /// Incremental byte accumulator that yields complete message bodies.
  #[derive(Default)]
  pub struct FrameDecoder { buf: Vec<u8> }
  impl FrameDecoder {
      /// A fresh decoder.
      pub fn new() -> Self { Self::default() }
      /// Append received bytes.
      pub fn feed(&mut self, bytes: &[u8]) { self.buf.extend_from_slice(bytes); }
      /// Pop the next complete body, or `None` if incomplete.
      pub fn next_message(&mut self) -> Option<Vec<u8>> {
          let sep = self.buf.windows(4).position(|w| w == b"\r\n\r\n")?;
          let header = std::str::from_utf8(&self.buf[..sep]).ok()?;
          let len: usize = header.lines()
              .find_map(|l| l.strip_prefix("Content-Length:"))?.trim().parse().ok()?;
          let start = sep + 4;
          if self.buf.len() < start + len { return None; }
          let body = self.buf[start..start + len].to_vec();
          self.buf.drain(..start + len);
          Some(body)
      }
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp frame` — Expected: PASS.
- [ ] Step: add a proptest `encode/decode round-trips for arbitrary bodies` over `proptest::collection::vec(any::<u8>(), 0..2048)` wrapped in a valid JSON envelope; run — Expected: PASS.
- [ ] Step: commit — `git add crates/lsp/src/frame.rs crates/lsp/src/lib.rs && git commit -m "feat(lsp): Content-Length framing codec (proptested)"`

Gate: run `cargo xtask check` (green before next task).

### Task A3: Position-encoding conversion (`convert.rs`) [REVIEW]

**Files:**
- Create: `crates/lsp/src/convert.rs`
- Modify: `crates/lsp/src/lib.rs`
- Test: in-module `#[cfg(test)]`

- [ ] Step: write the failing test:
  ```rust
  // crates/lsp/src/convert.rs  #[cfg(test)] mod tests
  use lini_text::Buffer;
  #[test]
  fn position_byte_round_trips_including_astral() {
      let b = Buffer::new("fn 𝔸() {}\nlet x = 1;"); // astral 𝔸 = 2 UTF-16 units
      let snap = b.snapshot();
      for byte in 0..=snap.len_bytes() {
          let clipped = snap.utf16_to_byte(snap.byte_to_utf16(byte));
          let pos = super::byte_to_position(&snap, byte);
          assert_eq!(super::position_to_byte(&snap, pos), clipped);
      }
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp convert` — Expected: FAIL (no `convert`).
- [ ] Step: minimal implementation — the `Position`, `position_to_byte`, `byte_to_position` from spec §3.1 (reusing `Snapshot::byte_offset_for_line`/`byte_to_utf16`/`utf16_to_byte`/`byte_to_point`).
- [ ] Step: run `cargo test -p lini-lsp convert` — Expected: PASS.
- [ ] Step: add proptest over random `"[a-z𝔸\n]{0,120}"` ropes asserting `line`/`character` are in-range and round-trip; run — Expected: PASS.
- [ ] Step: commit — `git add crates/lsp/src/convert.rs crates/lsp/src/lib.rs && git commit -m "feat(lsp): UTF-16 position<->byte conversion over Snapshot"`

Gate: run `cargo xtask check` (green before next task).

### Task A4: LSP protocol types (`protocol.rs`)

**Files:**
- Create: `crates/lsp/src/protocol.rs`
- Modify: `crates/lsp/src/lib.rs`
- Test: in-module `#[cfg(test)]`

- [ ] Step: write the failing test:
  ```rust
  #[test]
  fn parses_publish_diagnostics_params() {
      let v: super::PublishDiagnosticsParams = serde_json::from_str(
          r#"{"uri":"file:///a.rs","version":3,"diagnostics":[
             {"range":{"start":{"line":0,"character":0},"end":{"line":0,"character":2}},
              "severity":1,"message":"boom"}]}"#).unwrap();
      assert_eq!(v.diagnostics[0].message, "boom");
      assert_eq!(v.diagnostics[0].severity, Some(super::DiagnosticSeverity::Error));
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp protocol` — Expected: FAIL.
- [ ] Step: minimal implementation — `serde` structs/enums: `RequestId`, `Position`(reuse convert's), `Range`, `TextEdit`, `WorkspaceEdit`, `Diagnostic`, `DiagnosticSeverity`, `Hover`, `MarkupContent`, `InlayHint`, `SemanticTokens`, `SemanticTokensLegend`, `CodeAction`, `Command`, `ServerCapabilities`, `TextDocumentSyncKind`, `PublishDiagnosticsParams`. `#[serde(rename_all = "camelCase")]`; `DiagnosticSeverity` via `#[serde(from = "u8")]`.
- [ ] Step: run `cargo test -p lini-lsp protocol` — Expected: PASS.
- [ ] Step: commit — `git add crates/lsp/src/protocol.rs crates/lsp/src/lib.rs && git commit -m "feat(lsp): LSP protocol types (feature subset)"`

Gate: run `cargo xtask check` (green before next task).

### Task A5: The `LspClient` reducer + document sync (`client.rs`) [REVIEW]

**Files:**
- Create: `crates/lsp/src/client.rs`
- Modify: `crates/lsp/src/lib.rs`
- Test: in-module `#[cfg(test)]`

- [ ] Step: write the failing test:
  ```rust
  #[test]
  fn initialize_then_on_initialized_stores_caps() {
      let mut c = super::LspClient::new();
      let (id, bytes) = c.initialize("file:///w", Default::default());
      assert!(!bytes.is_empty());
      let resp = format!(r#"{{"jsonrpc":"2.0","id":{},"result":{{"capabilities":{{}}}}}}"#, id.as_i64());
      let events = c.on_message(resp.as_bytes());
      assert!(matches!(events.as_slice(), [super::ClientEvent::Initialized(_)]));
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp client` — Expected: FAIL.
- [ ] Step: minimal implementation — `LspClient` with `new`, `initialize`, `request(method, params, kind)`, `did_open`, `did_change` (full-text branch first), `on_message` returning `Vec<ClientEvent>` (`Initialized`, `PublishDiagnostics`, `Response`, `ServerError`); `next_id`/`pending`/`caps`/`doc_versions` bookkeeping. Bodies built with `serde_json::json!`, framed via `frame::encode`.
- [ ] Step: run `cargo test -p lini-lsp client` — Expected: PASS.
- [ ] Step: write the failing incremental-sync test:
  ```rust
  #[test]
  fn did_change_incremental_matches_full_for_a_changeset() {
      // Apply a small edit to a buffer, build a ChangeSet, and assert did_change emits
      // one contentChange whose range+text reconstructs `after` from `before`.
      // (Server negotiated Incremental via a prior caps install.)
  }
  ```
- [ ] Step: run — Expected: FAIL; implement the incremental branch of `did_change` deriving `contentChanges` from `ChangeSet` (fallback to full when sync kind != Incremental); run — Expected: PASS.
- [ ] Step: commit — `git add crates/lsp/src/client.rs crates/lsp/src/lib.rs && git commit -m "feat(lsp): LspClient reducer + document sync (full+incremental)"`

Gate: run `cargo xtask check` (green before next task).

### Task A6: `Transport` trait + `StdioTransport` + `FakeServer` (`transport.rs`)

**Files:**
- Create: `crates/lsp/src/transport.rs`
- Modify: `crates/lsp/src/lib.rs`
- Test: `crates/lsp/tests/stdio_roundtrip.rs`

- [ ] Step: write the failing test (scripted echo child):
  ```rust
  // crates/lsp/tests/stdio_roundtrip.rs
  #![allow(clippy::unwrap_used, clippy::expect_used)]
  #[test]
  fn stdio_transport_round_trips_one_message() {
      // Spawn `cat` (echoes stdin→stdout); send a framed body; assert recv() returns it.
      let mut t = lini_lsp::StdioTransport::spawn("cat", &[], std::path::Path::new(".")).unwrap();
      t.send(&lini_lsp::frame::encode(b"{\"id\":1}")).unwrap();
      assert_eq!(t.recv().unwrap().as_deref(), Some(&b"{\"id\":1}"[..]));
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp --test stdio_roundtrip` — Expected: FAIL.
- [ ] Step: minimal implementation — `trait Transport { send; recv }`; `StdioTransport::spawn` (`std::process::Command` piped stdin/stdout + a `FrameDecoder` drained by `recv`); `FakeServer` over in-memory `VecDeque` with a scripted responder for unit tests.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/lsp/src/transport.rs crates/lsp/src/lib.rs crates/lsp/tests/stdio_roundtrip.rs && git commit -m "feat(lsp): Transport trait + StdioTransport + FakeServer"`

Gate: run `cargo xtask check` (green before next task).

## Workstream B: Workbench `LspSession` driver (Feature 1 — session lifecycle)

### Task B1: `LspSession` entity — spawn, pump off-thread, install on UI thread [REVIEW]

**Files:**
- Create: `crates/workbench/src/lsp_session.rs`
- Modify: `crates/workbench/src/lib.rs`, `crates/workbench/Cargo.toml` (add `lini-lsp = { path = "../lsp" }`)
- Test: in-module `#[gpui::test]`

- [ ] Step: write the failing test:
  ```rust
  #[gpui::test]
  fn session_completes_initialize_against_fake_server(cx: &mut gpui::TestAppContext) {
      let (session, _) = cx.add_window_view(|_w, cx|
          LspSession::with_transport(Box::new(lini_lsp::FakeServer::echo_initialize()), cx));
      cx.run_until_parked();
      assert!(session.read_with(cx, |s, _| s.is_initialized()));
  }
  ```
- [ ] Step: run `cargo test -p lini-workbench session_completes_initialize` — Expected: FAIL.
- [ ] Step: minimal implementation — `LspSession { client: LspClient, /* writer */ }`; constructor spawns a background reader loop via `cx.spawn` + `cx.background_executor().spawn(move || transport.recv())`, forwarding each body to `this.update(|s| s.client.on_message(&body))` on the UI thread; `handle_event` dispatches `ClientEvent`s; `is_initialized()` accessor. Outbound requests built on the UI thread and written to the transport.
- [ ] Step: run — Expected: PASS.
- [ ] Step: write a staleness test: a `Response` for an old document version is dropped (assert no push); run — Expected: FAIL → add the version-gate check → PASS.
- [ ] Step: commit — `git add crates/workbench/src/lsp_session.rs crates/workbench/src/lib.rs crates/workbench/Cargo.toml && git commit -m "feat(workbench): LspSession driver (off-thread pump, UI-thread install)"`

Gate: run `cargo xtask check` (green before next task).

### Task B2: Session registry + did_open on file open

**Files:**
- Modify: `crates/workbench/src/workbench.rs` (~L144–355 constructor + open wiring), `crates/workbench/src/lsp_session.rs`
- Create: `crates/lsp/src/config.rs` (languageId → command table)
- Test: in-module `#[gpui::test]`

- [ ] Step: write the failing test: opening a `.rs` file spawns/reuses one session keyed by `(root, "rust")` and sends `didOpen`.
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — `LspRegistry: HashMap<(PathBuf, String), Entity<LspSession>>`; on `SplitView::open_in_focused`, look up languageId → `ServerCommand` (config table), spawn/reuse the session, call `did_open` with the buffer text; on close, `didClose`.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench crates/lsp/src/config.rs && git commit -m "feat(workbench): per-(root,language) session registry + didOpen"`

Gate: run `cargo xtask check` (green before next task).

## Workstream C: Diagnostics (Feature 3)

### Task C1: Diagnostic store + squiggle decoration spans [REVIEW]

**Files:**
- Create: `crates/workbench/src/diagnostics.rs`
- Modify: `crates/workbench/src/lsp_session.rs` (route `PublishDiagnostics`), `crates/editor/src/view.rs` (add `set_diagnostic_spans`, sibling of `set_find_highlights` ~L645), `crates/editor/src/element.rs` (squiggle quad loop in `paint` ~L518–541)
- Test: `crates/editor` element test + workbench test

- [ ] Step: write the failing element test:
  ```rust
  // crates/editor/src/element.rs tests
  #[gpui::test]
  fn diagnostic_squiggles_paint_only_on_visible_rows(cx: &mut gpui::TestAppContext) {
      // Long doc, one diagnostic on row 0 and one on row 500; draw; assert the squiggle
      // quad count corresponds to visible rows only (reuse the lines_shaped probe idea).
  }
  ```
- [ ] Step: run `cargo test -p lini-editor diagnostic_squiggles` — Expected: FAIL.
- [ ] Step: minimal implementation — `EditorElement` gains `diagnostic_spans: Vec<(Range<usize>, Severity)>`; in `paint`, a per-visible-row loop maps span endpoints via `x_for_index` and emits a wavy underline as a short quad series at the row baseline (severity → color). `EditorView::set_diagnostic_spans` stores + `cx.notify()`.
- [ ] Step: run — Expected: PASS.
- [ ] Step: implement `DiagnosticStore` (workbench) + on `PublishDiagnostics` convert ranges to byte spans against the active `Snapshot` and push to the visible editor; write a `#[gpui::test]` asserting a pushed diagnostic reaches the view; run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/diagnostics.rs crates/editor/src/view.rs crates/editor/src/element.rs crates/workbench/src/lsp_session.rs && git commit -m "feat(diagnostics): store + squiggle decoration on visible rows"`

Gate: run `cargo xtask check` (green before next task).

### Task C2: Go-to-next / go-to-prev problem

**Files:**
- Create: `crates/workbench/src/problems.rs`
- Modify: `crates/workbench/src/workbench.rs`, `crates/commands/src/*` default keymap (`editor.gotoNextProblem`=`f8`, `editor.gotoPrevProblem`=`shift-f8`)
- Test: in-module proptest + `#[gpui::test]`

- [ ] Step: write the failing pure test:
  ```rust
  // crates/workbench/src/problems.rs tests
  #[test]
  fn next_problem_after_caret_wraps() {
      let diags = vec![(0usize,5usize),(20,25)]; // (start,end) byte spans, sorted
      assert_eq!(super::next_problem(&diags, 10), Some(20));
      assert_eq!(super::next_problem(&diags, 30), Some(0)); // wrap
      assert_eq!(super::prev_problem(&diags, 10), Some(0));
  }
  ```
- [ ] Step: run `cargo test -p lini-workbench next_problem` — Expected: FAIL.
- [ ] Step: minimal implementation — pure `next_problem`/`prev_problem(spans, caret) -> Option<usize>` (document order, wrap); wire the two commands to move caret + `scroll_into_view` in the focused pane.
- [ ] Step: run — Expected: PASS; add a `#[gpui::test]` dispatching `f8` to move the caret.
- [ ] Step: commit — `git add crates/workbench/src/problems.rs crates/workbench/src/workbench.rs crates/commands && git commit -m "feat(diagnostics): gotoNext/PrevProblem commands (F8/shift-F8)"`

Gate: run `cargo xtask check` (green before next task).

## Workstream D: Hover (Feature 2)

### Task D1: Markup model (`markup.rs`)

**Files:**
- Create: `crates/lsp/src/markup.rs`
- Modify: `crates/lsp/src/lib.rs`
- Test: in-module `#[cfg(test)]`

- [ ] Step: write the failing test:
  ```rust
  #[test]
  fn parses_paragraph_and_fenced_code_block() {
      let blocks = super::parse_markup("doc line\n\n```rust\nlet x=1;\n```");
      assert!(matches!(blocks[0], super::MarkupBlock::Paragraph(_)));
      assert!(matches!(blocks[1], super::MarkupBlock::CodeBlock{..}));
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp markup` — Expected: FAIL.
- [ ] Step: minimal implementation — `MarkupBlock::{Paragraph(Vec<MarkupSpan>), CodeBlock{lang,text}}`, `MarkupSpan::{Text(String),Code(String)}`, `parse_markup(&str) -> Vec<MarkupBlock>` (fenced blocks + inline backtick spans; everything else plain).
- [ ] Step: run — Expected: PASS; add a corpus proptest that parse never panics on arbitrary input.
- [ ] Step: commit — `git add crates/lsp/src/markup.rs crates/lsp/src/lib.rs && git commit -m "feat(lsp): minimal hover markup model"`

Gate: run `cargo xtask check` (green before next task).

### Task D2: Hover request + content widget

**Files:**
- Create: `crates/workbench/src/hover.rs`
- Modify: `crates/workbench/src/lsp_session.rs`, `crates/commands` (`editor.showHover`=`ctrl-k ctrl-i`)
- Test: `#[gpui::test]`

- [ ] Step: write the failing test: requesting hover at the caret over `FakeServer` (returns a `Hover`) opens a content-widget view holding the parsed blocks.
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — on `showHover`, build `textDocument/hover` params from caret `byte_to_position`; on `Response{Hover}`, parse `MarkupContent` via `parse_markup`, position a **content widget** (widgets-ui) at the hover range using `x_for_index`/`row_top`; paint blocks with `shape_line` (code blocks get a fill quad). Dismiss on scroll/edit/escape.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/hover.rs crates/workbench/src/lsp_session.rs crates/commands && git commit -m "feat(hover): textDocument/hover content widget with markdown"`

Gate: run `cargo xtask check` (green before next task).

## Workstream E: Rename (Feature 4)

### Task E1: Multi-buffer WorkspaceEdit applier [REVIEW]

**Files:**
- Create: `crates/workbench/src/workspace_edit.rs`
- Modify: `crates/workbench/src/lib.rs`
- Test: `#[gpui::test]`

- [ ] Step: write the failing test:
  ```rust
  #[gpui::test]
  fn workspace_edit_applies_per_buffer_and_undoes_atomically(cx: &mut gpui::TestAppContext) {
      // Two in-memory buffers via BufferStore; a WorkspaceEdit renames `foo`→`bar` in both;
      // apply; assert both texts changed; a single undo reverts BOTH.
  }
  ```
- [ ] Step: run `cargo test -p lini-workbench workspace_edit_applies` — Expected: FAIL.
- [ ] Step: minimal implementation — `apply_workspace_edit(edit, store, cx)`: per URI resolve/open `Document`, convert each `TextEdit` range → bytes against that `Snapshot`, sort descending by start, reject overlaps (message-bar error), build ONE `Transaction` per buffer, `Document::apply`; tag all with one undo-group id.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/workspace_edit.rs crates/workbench/src/lib.rs && git commit -m "feat(workbench): multi-buffer WorkspaceEdit applier (single-undo)"`

Gate: run `cargo xtask check` (green before next task).

### Task E2: F2 inline-rename input + rename request

**Files:**
- Create: `crates/workbench/src/rename.rs`
- Modify: `crates/workbench/src/lsp_session.rs`, `crates/commands` (`editor.rename`=`f2`)
- Test: `#[gpui::test]`

- [ ] Step: write the failing test: `f2` opens an inline input seeded with the identifier at the caret (prepareRename range or word-classifier fallback); submitting `bar` sends `rename` and applies the returned `WorkspaceEdit`.
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — `RenameView` (inline-input widget) seeded from `prepareRename` (or the word/subword classifier range); on submit send `textDocument/rename{newName}`; on `Response{WorkspaceEdit}` call `apply_workspace_edit`.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/rename.rs crates/workbench/src/lsp_session.rs crates/commands && git commit -m "feat(rename): F2 inline input + workspace rename"`

Gate: run `cargo xtask check` (green before next task).

## Workstream F: Format (Feature 5)

### Task F1: Format document / selection

**Files:**
- Modify: `crates/workbench/src/lsp_session.rs`, `crates/commands` (`editor.formatDocument`=`shift-alt-f`, `editor.formatSelection`)
- Test: `#[gpui::test]`

- [ ] Step: write the failing test: `formatDocument` over `FakeServer` (returns `[TextEdit]`) applies the edits via `apply_workspace_edit` (whole-doc = one-URI edit).
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — `format_document`/`format_selection` build `textDocument/formatting`/`rangeFormatting` params (selection → `Range`); on response reuse the §E1 applier.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/lsp_session.rs crates/commands && git commit -m "feat(format): document + selection formatting"`

Gate: run `cargo xtask check` (green before next task).

### Task F2: On-type formatting

**Files:**
- Modify: `crates/workbench/src/lsp_session.rs`, `crates/editor/src/view.rs` (surface an insert-completed hook, near `edit_with` ~L286–326)
- Test: `#[gpui::test]`

- [ ] Step: write the failing test: typing a server-advertised trigger char (e.g. `}`) issues `onTypeFormatting` and applies the returned edits as a separate (independently undoable) transaction.
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — workbench subscribes to the editor's insert-completed event; when the inserted char ∈ `documentOnTypeFormattingProvider` triggers, send `onTypeFormatting` and apply results as a fresh transaction.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/lsp_session.rs crates/editor/src/view.rs && git commit -m "feat(format): on-type formatting on advertised triggers"`

Gate: run `cargo xtask check` (green before next task).

## Workstream G: Code actions / quick fix (Feature 6)

### Task G1: Code-action request + lightbulb + menu

**Files:**
- Create: `crates/workbench/src/code_actions.rs`
- Modify: `crates/editor/src/element.rs` (lightbulb glyph quad on the flagged row, gutter region), `crates/workbench/src/lsp_session.rs`, `crates/commands` (`editor.quickFix`=`ctrl-.`)
- Test: element test + `#[gpui::test]`

- [ ] Step: write the failing test: `ctrl-.` on a line with actions (from `FakeServer`) opens the context menu; selecting an action applies its `WorkspaceEdit`.
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — request `textDocument/codeAction{range: caret line, context: overlapping diagnostics}`; store actions + set a lightbulb flag on the caret row (element paints a glyph quad in the gutter); `quickFix` opens the **context menu** (widgets-ui) of titles; selecting applies `edit` via §E1 and/or sends `command` via `workspace/executeCommand`.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/code_actions.rs crates/editor/src/element.rs crates/workbench/src/lsp_session.rs crates/commands && git commit -m "feat(code-actions): lightbulb + quick-fix menu + apply"`

Gate: run `cargo xtask check` (green before next task).

## Workstream H: Inlay hints (Feature 7)

### Task H1: Inlay-hint request + inline virtual text [REVIEW]

**Files:**
- Create: `crates/workbench/src/inlay_hints.rs`
- Modify: `crates/editor/src/view.rs` (accept an inline-decoration set), `crates/editor/src/element.rs` (interleave a non-editable styled run at the hint column)
- Test: element test + `#[gpui::test]`

- [ ] Step: write the failing element test:
  ```rust
  #[gpui::test]
  fn inlay_hint_shifts_glyph_x_but_not_caret(cx: &mut gpui::TestAppContext) {
      // Insert a virtual ": i32" hint at a column; assert the shaped row width grows
      // but `byte_at`/caret byte math is unchanged (virtual text is not in the buffer).
  }
  ```
- [ ] Step: run `cargo test -p lini-editor inlay_hint_shifts` — Expected: FAIL.
- [ ] Step: minimal implementation — `EditorElement` accepts `inline_hints: Vec<(usize /*byte*/, String)>` per frame; the per-row run builder injects a dim, non-editable run at the hint column (shifting subsequent x); caret/`byte_at` math continues to use buffer bytes only. `EditorView::set_inline_hints` push + notify.
- [ ] Step: run — Expected: PASS.
- [ ] Step: implement the workbench side — request `inlayHint{range: visibleRange}` (debounced via `async_query` epoch), convert positions to bytes, push; add a `#[gpui::test]`; run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/inlay_hints.rs crates/editor/src/view.rs crates/editor/src/element.rs && git commit -m "feat(inlay-hints): viewport inlay hints as inline virtual text"`

Gate: run `cargo xtask check` (green before next task).

## Workstream I: Semantic tokens (Feature 8)

### Task I1: Semantic-token decoder + delta (`semantic.rs`) [REVIEW]

**Files:**
- Create: `crates/lsp/src/semantic.rs`
- Modify: `crates/lsp/src/lib.rs`
- Test: in-module `#[cfg(test)]`

- [ ] Step: write the failing test:
  ```rust
  #[test]
  fn delta_apply_equals_full_reencode() {
      let legend = super::Legend::new(vec!["variable".into(),"function".into()], vec![]);
      let full = super::decode_full(&[0,0,3,0,0, 0,4,2,1,0], &legend); // 2 tokens
      // apply an edit-delta and assert it equals decoding the equivalent full payload.
  }
  ```
- [ ] Step: run `cargo test -p lini-lsp semantic` — Expected: FAIL.
- [ ] Step: minimal implementation — `Legend`, `SemToken { line, start_char, len, token_type, modifiers }`, `decode_full(&[u32], &Legend) -> Vec<SemToken>` (expand the relative 5-tuple encoding), `apply_delta(prev, &SemanticTokensDelta) -> Vec<SemToken>`.
- [ ] Step: run — Expected: PASS; add a proptest `apply_delta == decode_full` for random edits.
- [ ] Step: commit — `git add crates/lsp/src/semantic.rs crates/lsp/src/lib.rs && git commit -m "feat(lsp): semantic-token decoder + delta (proptested)"`

Gate: run `cargo xtask check` (green before next task).

### Task I2: Semantic overlay above tree-sitter

**Files:**
- Create: `crates/workbench/src/semantic_tokens.rs`
- Modify: `crates/editor/src/syntax_state.rs` (or a sibling `semantic_state.rs`) for overlay resolution, `crates/workbench/src/lsp_session.rs`
- Test: element test + `#[gpui::test]`

- [ ] Step: write the failing test: a semantic token over a span wins over the tree-sitter run on overlap; absent tokens → tree-sitter unchanged.
- [ ] Step: run — Expected: FAIL.
- [ ] Step: minimal implementation — map `token_type` → `StyleId`/scope (legend→theme, reusing `HighlightMap`-style resolution); the per-row run builder overlays semantic runs above `TokenRun`s (provider wins on overlap). Workbench requests `semanticTokens/full` (+ `full/delta`), caches the token set, converts to per-row runs, pushes to the view.
- [ ] Step: run — Expected: PASS.
- [ ] Step: commit — `git add crates/workbench/src/semantic_tokens.rs crates/editor/src/syntax_state.rs crates/workbench/src/lsp_session.rs && git commit -m "feat(semantic-tokens): provider highlighting overlaid on tree-sitter"`

Gate: run `cargo xtask check` (green before next task).

## Workstream J: Integration & DoD gate

### Task J1: End-to-end FakeServer integration + DoD gate [REVIEW]

**Files:**
- Create: `crates/workbench/tests/lsp_integration.rs`
- Modify: `docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md` (check the DoD boxes)
- Test: the integration file

- [ ] Step: write the failing integration test: a scripted `FakeServer` drives the full flow — didOpen → publishDiagnostics (squiggles) → hover → rename (multi-buffer, single-undo) → format → code-action apply → inlay hints → semantic overlay — asserting each user-visible effect.
- [ ] Step: run `cargo test -p lini-workbench --test lsp_integration` — Expected: FAIL (until all pieces wired).
- [ ] Step: fix any wiring gaps surfaced; run — Expected: PASS.
- [ ] Step: run the probe gate: assert `lini_editor::lines_shaped` and the new decoration paints stay O(visible) under a large doc with diagnostics/inlay/semantic active.
- [ ] Step: check the spec DoD boxes; commit — `git add crates/workbench/tests/lsp_integration.rs docs/superpowers/specs/2026-07-06-lini-gap-language-features-design.md && git commit -m "test(lsp): end-to-end FakeServer DoD gate"`

Gate: run `cargo xtask check` (green before next task).

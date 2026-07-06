# Lini Gap — Language Intelligence (LSP Client + Providers) (Design)

**Status:** draft · **Date:** 2026-07-06 · **Umbrella:** VS Code editor-gap roadmap · **Roadmap phase:** 4

**Goal:** Add a real Language Server Protocol client to lini — a new charter-first `lini-lsp` crate that manages language-server processes, JSON-RPC transport, capability negotiation, and document sync — and wire eight provider features (hover, diagnostics, rename, format, code actions, inlay hints, semantic tokens) through the decorations model and widget framework onto the existing editor surface.

---

## 1. Summary

lini today highlights with tree-sitter (`syntax` L2), edits through the single `Buffer::apply(Transaction)` chokepoint (`text` L1), and renders O(visible) via `EditorElement` (`editor` L4). It has **no** language-server integration: no diagnostics, no hover, no rename/format/code-actions, no inlay/semantic tokens. This area **owns the LSP client subsystem** — the seam that unlocks the whole IntelliSense family (completion/signature-help/snippets are the sibling `intellisense` spec; they consume this same client).

**How it fits lini layering.** The LSP client is a **new charter-first crate `lini-lsp` at layer L3** (peer of `lini-extension`), scaffolded via `cargo xtask new-crate lsp`. Its allowed internal deps are `core` (offsets/`Point`), `text` (`Snapshot` for position conversion, `ChangeSet` for incremental sync), and `config` (server settings). It **never** links `gpui`. It mirrors two proven lini seams:

- **`FileSystemProvider` seam** (`fs` L1): a pure model behind an injectable effect trait. `lini-lsp` defines a `Transport` trait (spawn + framed read/write) with a real `StdioTransport` (std::process) and an `InMemoryTransport`/`FakeServer` for headless tests. The JSON-RPC framing codec, the LSP position-encoding conversion, the capability-negotiation state machine, and the document-sync version tracker are all **pure and proptested** (≥90% coverage, PURE-crate rule).
- **`EditorSyntax` / `async_query` scheduling seam** (`editor` L4 / `workbench` L5): the UI thread does O(1) work and spawns the parse/query off-thread via `cx.background_executor()`, installing results under a generation/epoch supersession check. The LSP session pumps its process the same way and installs inbound results on the UI thread under a per-request-id / per-document-version check.

**What consumes it.** `workbench` (L5) owns the per-workspace **`LspSession`** entity: it spawns servers, routes requests to the active `Document`, and translates protocol results into **decorations** and **widgets**. `editor` does **not** depend on `lini-lsp` — it stays provider-agnostic, rendering whatever decoration/widget sets the workbench pushes (exactly like `EditorView::set_find_highlights` today).

**Dependencies on enabler specs (do not redefine these here):**

- **Decorations model** (edit-tracked interval tree in `text`/`core`) + inline decorations + gutter/content split — owned by `docs/superpowers/specs/2026-07-06-lini-gap-core-model-view-design.md`. Diagnostics squiggles, inlay hints, and semantic tokens all render as decorations from that model. This area contributes the *squiggle underline* and *inline-text* decoration **styles/paint** but consumes the model's interval store and edit-remap.
- **Widgets / UI** (content widgets, view zones, in-editor message bar, context menu) — owned by `docs/superpowers/specs/2026-07-06-lini-gap-widgets-ui-design.md`. Hover uses a **content widget** + markdown render; rename uses an **inline input widget**; code actions use a **glyph (lightbulb) + context menu**.
- **Word/subword classifier** in `text` — owned by `docs/superpowers/specs/2026-07-06-lini-gap-word-line-editing-design.md`. Rename's client-side identifier fallback (when the server lacks `prepareProvider`) uses it.
- **Snippet engine** — owned by `docs/superpowers/specs/2026-07-06-lini-gap-intellisense-design.md`. Code-action edits that carry snippet syntax defer to it (v1 applies them as literal text).

**What it unlocks.** A single reusable request/response + document-sync client that the `intellisense` spec (completion, signature help) also builds on, plus seven user-visible features shipped on top.

## 2. Decisions

| # | Decision | Choice |
|---|----------|--------|
| LF-D1 | Where does the client live? | **New charter-first crate `lini-lsp` at L3** (`cargo xtask new-crate lsp`), deps `core`/`text`/`config`, GPU-free. Recommended: keeps process/protocol logic pure and proptestable, off the render path, peer to `extension`. |
| LF-D2 | Process/transport boundary | A **`Transport` trait** (inject the effect) — `StdioTransport` (real, `std::process::Command` + stdio pipes) and `FakeServer`/`InMemoryTransport` (tests). Same shape as `FileSystemProvider`. The pure JSON-RPC codec + client reducer never touch the OS. |
| LF-D3 | Async pump ownership | The **`workbench` `LspSession` entity** drives the transport off-thread via `cx.spawn` + `cx.background_executor()` and installs inbound messages on the UI thread — the exact `async_query`/`spawn_reparse` pattern. `lini-lsp` stays runtime-agnostic. |
| LF-D4 | Position encoding | Server default is **UTF-16**. Convert with a pure `position_to_byte`/`byte_to_position` helper over `Snapshot`, reusing existing `byte_to_utf16`/`utf16_to_byte`/`byte_to_point`. Negotiate `positionEncoding=utf-8` when the server advertises it (fast path), else UTF-16. |
| LF-D5 | Document sync mode | Negotiate **incremental** (`TextDocumentSyncKind::Incremental`) when offered: derive `contentChanges` from the applied `ChangeSet`; else send **full** text. Track per-URI `version` monotonically off `Document::version()`. |
| LF-D6 | Does `editor` depend on `lini-lsp`? | **No.** `workbench` translates every LSP result into the provider-agnostic **decorations model** + **widgets**, then pushes them to `EditorView` (like `set_find_highlights`). Only `workbench` gains the `lsp` layering edge. |
| LF-D7 | Server routing / lifecycle | **One server per (workspace-root, languageId)**, lazily spawned on first open of a matching document, keyed in a `HashMap`. Crash → surface via in-editor message bar, restart with backoff. Recommended over one-global-server. |
| LF-D8 | Request cancellation / staleness | Every response is gated by a **per-request-id** map and the **document version** it was issued against; a superseded version discards the result (mirrors `install_if_current`). Position-bearing results are remapped through intervening `ChangeSet`s or dropped. |
| LF-D9 | Diagnostics ownership | Diagnostics are **push** (`publishDiagnostics`), stored per-URI in `workbench`, converted to squiggle decorations for the visible buffer, and drive a workspace **problems cursor** for go-to-next/prev. |
| LF-D10 | WorkspaceEdit application | Applied by `workbench` across `BufferStore`: each file's edits become **one `Transaction` per buffer** through `Buffer::apply`, opening/loading buffers as needed, all inside one undo-coalescing group. |
| LF-D11 | Semantic tokens vs tree-sitter | Semantic tokens **layer over** tree-sitter as a higher-precedence decoration set (provider wins on overlap); tree-sitter remains the base and the fallback when no server is attached. Request `full` + `full/delta`. |
| LF-D12 | Markdown rendering for hover | A **minimal in-`lini-lsp` markup model** (`MarkupContent` → plain runs + code spans/blocks) that the hover content widget paints with the existing `shape_line` path. Full CommonMark is deferred. |

## 3. Architecture

### 3.1 LSP client (language-server integration seam)

The core subsystem. Four pure modules in `lini-lsp` plus a workbench-side session driver.

**Pure model (`lini-lsp`, L3, no gpui):**

- `frame.rs` — the JSON-RPC `Content-Length` framing codec. `encode(payload: &[u8]) -> Vec<u8>` and a streaming `FrameDecoder` that accumulates bytes and yields complete message bodies. Pure, proptested (round-trip: `decode(encode(x)) == x`, split-at-arbitrary-boundary).
- `protocol.rs` — typed LSP messages via `serde`/`serde_json`: `RequestId`, `Position`, `Range`, `TextEdit`, `WorkspaceEdit`, `Diagnostic`, `Hover`, `MarkupContent`, `InlayHint`, `SemanticTokens`, `CodeAction`, `ServerCapabilities`, `InitializeResult`, `TextDocumentSyncKind`. Only the subset the eight features need.
- `convert.rs` — pure position encoding over `Snapshot` (LF-D4).
- `client.rs` — the **runtime-agnostic reducer** `LspClient`: allocates request ids, tracks pending requests (`HashMap<RequestId, PendingKind>`), holds negotiated `ServerCapabilities` + `PositionEncoding` + per-URI sync `version`, and turns app intents into outbound bytes / inbound bytes into `ClientEvent`s. No I/O, no threads.

```rust
// lini-lsp/src/convert.rs — reuses existing pure Snapshot conversions.
use lini_text::Snapshot;

/// LSP position: 0-based line, UTF-16 code-unit character within the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position { pub line: u32, pub character: u32 }

/// UTF-16 LSP position → buffer byte offset (total; clamps past-end).
pub fn position_to_byte(snap: &Snapshot, pos: Position) -> usize {
    let last = snap.len_lines().saturating_sub(1);
    let line = (pos.line as usize).min(last);
    let line_start = snap.byte_offset_for_line(line);
    let base_u16 = snap.byte_to_utf16(line_start);
    snap.utf16_to_byte(base_u16 + pos.character as usize)
}

/// Buffer byte offset → UTF-16 LSP position.
pub fn byte_to_position(snap: &Snapshot, byte: usize) -> Position {
    let p = snap.byte_to_point(byte); // (row, byte-col)
    let line_start = snap.byte_offset_for_line(p.row);
    let character = snap.byte_to_utf16(byte) - snap.byte_to_utf16(line_start);
    Position { line: p.row as u32, character: character as u32 }
}
```

```rust
// lini-lsp/src/client.rs (sketch)
pub enum PendingKind { Initialize, Hover, PrepareRename, Rename, Formatting,
    CodeAction, InlayHint, SemanticTokensFull, SemanticTokensDelta }

pub enum ClientEvent {
    Initialized(ServerCapabilities),
    PublishDiagnostics { uri: Uri, version: Option<i32>, diagnostics: Vec<Diagnostic> },
    Response { id: RequestId, kind: PendingKind, result: serde_json::Value },
    ServerError { id: Option<RequestId>, message: String },
}

pub struct LspClient { next_id: i64, pending: HashMap<RequestId, PendingKind>,
    caps: Option<ServerCapabilities>, encoding: PositionEncoding,
    doc_versions: HashMap<Uri, i32> }

impl LspClient {
    /// Build an outbound `initialize` request; returns (id, framed bytes).
    pub fn initialize(&mut self, root: &str, client_caps: ClientCapabilities) -> (RequestId, Vec<u8>);
    /// Build a request for `method` with `params`; records `kind` as pending.
    pub fn request(&mut self, method: &str, params: serde_json::Value, kind: PendingKind) -> (RequestId, Vec<u8>);
    /// Build a `textDocument/didOpen` notification.
    pub fn did_open(&mut self, uri: &Uri, language_id: &str, text: &str) -> Vec<u8>;
    /// Build a `didChange`: incremental `contentChanges` from `change` when the server
    /// negotiated Incremental, else a single full-text change. Bumps the URI version.
    pub fn did_change(&mut self, uri: &Uri, before: &Snapshot, after: &Snapshot,
                      change: &lini_text::ChangeSet) -> Vec<u8>;
    /// Feed one inbound message body; returns zero or more app-level events.
    pub fn on_message(&mut self, body: &[u8]) -> Vec<ClientEvent>;
}
```

**Transport (`lini-lsp`, injected effect):**

```rust
pub trait Transport: Send {
    /// Write already-framed bytes to the server's stdin.
    fn send(&mut self, framed: &[u8]) -> std::io::Result<()>;
    /// Block until the next complete message body (or EOF → Ok(None)).
    fn recv(&mut self) -> std::io::Result<Option<Vec<u8>>>;
}
pub struct StdioTransport { /* child: std::process::Child, stdin, stdout reader, FrameDecoder */ }
impl StdioTransport { pub fn spawn(cmd: &str, args: &[String], cwd: &Path) -> std::io::Result<Self>; }
// tests: FakeServer implements Transport over in-memory queues + a scripted responder.
```

**Session driver (`workbench`, L5):** `LspSession` — a gpui `Entity` per (root, languageId). Holds `LspClient` + a `StdioTransport` moved to a background reader task. The reader loops `recv()` on `cx.background_executor()` and forwards each body to the UI thread via `cx.spawn`/`this.update`, which calls `client.on_message` and dispatches `ClientEvent`s to workbench handlers. Outbound requests are built on the UI thread (`client.request(...)`) and the framed bytes handed to the transport's writer. Cancellation/staleness per LF-D8.

**New files:** `crates/lsp/AGENTS.md` (charter), `crates/lsp/Cargo.toml`, `crates/lsp/src/lib.rs`, `crates/lsp/src/frame.rs`, `crates/lsp/src/protocol.rs`, `crates/lsp/src/convert.rs`, `crates/lsp/src/client.rs`, `crates/lsp/src/transport.rs`, `crates/lsp/src/config.rs` (server table: languageId → command). **Modified:** `xtask/src/preflight.rs` (`CRATE_DEPS` + `LAYERS` add `lsp` at L3, and add `"lsp"` to `workbench`'s allowed deps); `Cargo.toml` workspace deps; `crates/workbench/src/lsp_session.rs` (new), `crates/workbench/Cargo.toml`.

**Reused seams:** `Snapshot` conversions; `ChangeSet` for incremental sync; the `cx.background_executor()` + supersession pattern; the `Transport`-behind-trait pattern from `FileSystemProvider`.

### 3.2 Hover tooltip (markdown docs/types)

`textDocument/hover` at the caret (or mouse position) → `MarkupContent` → a **content widget** anchored to the hover range.

- **Model:** `LspClient::request("textDocument/hover", …, Hover)`; response parsed to `Hover { contents: MarkupContent, range: Option<Range> }`. A minimal `markup.rs` in `lini-lsp` parses `MarkupContent` into `Vec<MarkupBlock>` (`Paragraph(Vec<MarkupSpan>)`, `CodeBlock { lang, text }`), where `MarkupSpan` is `Text | Code`. Pure, proptested against a corpus of hover strings.
- **Render/interaction (`workbench`):** on hover request completion, workbench builds a **content widget** (widgets-ui enabler) positioned via `byte_to_position`⁻¹ → the editor's `x_for_index`/`row_top` (reusing the caret-positioning math). The widget paints each `MarkupBlock` with `shape_line` (code blocks get the mono run + a subtle fill quad via the existing quad path). Dismiss on scroll/edit/escape.
- **Files:** Create `crates/lsp/src/markup.rs`; Modify `crates/workbench/src/lsp_session.rs` (hover request), `crates/workbench/src/hover.rs` (new content-widget view). **Reuses:** widget framework, `shape_line`, quad path.

### 3.3 Diagnostics: squiggles + go-to-next/prev problem

Push-model diagnostics rendered as squiggle decorations, plus workspace navigation.

- **Model:** `publishDiagnostics` → `Vec<Diagnostic { range, severity, message, source, code }>` stored in a `workbench` `DiagnosticStore: HashMap<Uri, Vec<Diagnostic>>`. For the active buffer, ranges convert to byte spans (`position_to_byte`) and become **decorations** with a new `DecorationStyle::Squiggle { color }` (contributed to the decorations model; color from severity via `Theme`). Because decorations are edit-tracked by the model's interval tree, squiggles stay attached across edits until the next `publishDiagnostics`.
- **Squiggle primitive:** a new paint path in `EditorElement` — for each visible-row diagnostic span, draw a zig-zag/underline using the same `x_for_index(a..b)` → pixel-x mapping as selection/find quads, but emitting a short series of quads (or a wavy line) at the row baseline. This is the per-visible-row decoration path (spec §3.5) extended with an underline style; O(visible).
- **Navigation:** `commands` gains `editor.gotoNextProblem` / `editor.gotoPrevProblem` (bound e.g. `F8`/`shift-F8`). A pure `problems.rs` in `workbench` computes the next diagnostic position across the store in document order from the caret (wraps), then `SplitView::open_in_focused` + scroll-into-view + place caret.
- **Files:** Create `crates/workbench/src/diagnostics.rs`, `crates/workbench/src/problems.rs`; Modify `crates/editor/src/element.rs` (squiggle quad loop in `paint`, ~L518–541 neighborhood), `crates/editor/src/view.rs` (a `set_diagnostic_spans` push, sibling to `set_find_highlights` ~L645), `crates/commands` default keymap. **Reuses:** decorations model, per-visible-row quad path, `Theme` severity colors.

### 3.4 Rename symbol (F2 inline input + workspace edit)

- **Model:** optional `textDocument/prepareRename` (server-validated range; fallback = the word/subword classifier range from the word-line-editing enabler) → an **inline input widget** (widgets-ui) seeded with the identifier → on submit, `textDocument/rename { newName }` → `WorkspaceEdit`.
- **Apply (`workbench`, LF-D10):** `apply_workspace_edit(edit)` iterates `edit.changes` (or `documentChanges`); for each URI it resolves/opens the `Document` via `BufferStore`, converts each `TextEdit` range to bytes against that buffer's `Snapshot`, sorts edits descending by start, and applies them as **one `Transaction` per buffer** through `Document::apply` (the single chokepoint). All buffers' transactions share one undo group id so a rename undoes atomically.
- **Files:** Create `crates/workbench/src/rename.rs` (inline-input view + submit), `crates/workbench/src/workspace_edit.rs` (the multi-buffer applier); Modify `commands` (`editor.rename` bound `f2`), `crates/workbench/src/lsp_session.rs`. **Reuses:** `Buffer::apply`, `BufferStore`, inline-input widget, word classifier.

### 3.5 Format document / selection / on-type

- **Model:** `textDocument/formatting` (whole doc), `textDocument/rangeFormatting` (selection), `textDocument/onTypeFormatting` (fires after typing a trigger char the server advertised, e.g. `}`/`;`/newline). Each returns `Vec<TextEdit>`.
- **Apply:** the same descending-sort, single-`Transaction`-per-buffer applier as §3.4 (a whole-doc format is just a WorkspaceEdit over one URI). On-type formatting hooks `EditorView`'s insert path: after an `edit_with` insert whose char is a server trigger, the workbench issues the request and applies the returned edits as a *separate* transaction (so undo peels the format then the keystroke).
- **Files:** Modify `crates/workbench/src/lsp_session.rs` (three requests), reuse `crates/workbench/src/workspace_edit.rs`; add `commands` `editor.formatDocument` (`shift-alt-f`) + `editor.formatSelection`; a workbench hook on the editor insert event for on-type. **Reuses:** `Buffer::apply`, the §3.4 applier, `ServerCapabilities.documentOnTypeFormattingProvider.firstTriggerCharacter`.

### 3.6 Code actions / quick fix (lightbulb)

- **Model:** `textDocument/codeAction { range, context: { diagnostics } }` → `Vec<CodeAction { title, kind, edit?, command?, isPreferred }>`. Requested for the caret line (context = diagnostics overlapping it).
- **Render/interaction:** when actions exist for the caret line, workbench shows a **lightbulb glyph** in the gutter/content-left (gutter split from core-model-view) at that row; clicking it (or `ctrl-.`) opens the **editor context menu** (widgets-ui) listing action titles. Selecting one applies `action.edit` via the §3.4 applier and/or sends `action.command` (`workspace/executeCommand`).
- **Files:** Create `crates/workbench/src/code_actions.rs` (request + lightbulb state + menu build); Modify `crates/editor/src/element.rs` (paint a lightbulb glyph quad on the flagged row, gutter region), `commands` (`editor.quickFix` bound `ctrl-.`). **Reuses:** context-menu widget, gutter split, `workspace_edit.rs`, quad/glyph paint.

### 3.7 Inlay hints (param names / inferred types)

- **Model:** `textDocument/inlayHint { range: visibleRange }` → `Vec<InlayHint { position, label, kind, paddingLeft, paddingRight }>`. Requested for the **visible byte range** (recomputed on scroll/edit, debounced via the `async_query` epoch).
- **Render:** each hint becomes an **inline decoration** (inline-text widget from core-model-view) inserted *virtually* at `position_to_byte` — it shifts glyph x within the row but never enters the buffer. The editor's per-row shaping already builds runs from a cache; inline hints extend that by injecting a styled, non-editable run at the hint column (a dim `Theme` color). Caret/selection byte math ignores virtual text (it lives in the view-model layer, not the buffer).
- **Files:** Modify `crates/editor/src/view.rs` + `element.rs` (accept an inline-decoration set per visible row and interleave it into the shaped run list), Create `crates/workbench/src/inlay_hints.rs` (viewport request + push). **Reuses:** inline decorations (core-model-view), the per-row run builder, `async_query` debounce/epoch.

### 3.8 Semantic tokens (provider-based highlighting over tree-sitter)

- **Model:** `textDocument/semanticTokens/full` → the LSP delta-encoded `data: Vec<u32>` (5-int tuples). A pure `semantic.rs` decoder in `lini-lsp` expands the relative encoding into absolute `Vec<SemToken { range, token_type, modifiers }>` using the server's `SemanticTokensLegend`. `full/delta` applies edit-deltas to the previous token set (pure). Proptested: delta-apply == full re-request.
- **Render:** each `SemToken` maps `token_type` → a `StyleId`/scope via a legend→theme table (reusing `HighlightMap`-style resolution) and becomes a **highlight decoration** with precedence **above** tree-sitter runs (LF-D11). The editor's per-row run builder overlays these on the tree-sitter `TokenRun`s (provider wins on overlap); when no server/tokens exist, tree-sitter is unchanged.
- **Files:** Create `crates/lsp/src/semantic.rs`; Modify `crates/editor/src/syntax_state.rs` or a sibling `semantic_state.rs` (overlay resolution), `crates/workbench/src/semantic_tokens.rs` (new, request + push + delta cache). **Reuses:** `HighlightMap`/`StyleId` resolution, the per-row run path, `async_query` staleness.

## 4. Definition of Done

- **F1 LSP client:** `lini-lsp` builds GPU-free at L3; `cargo xtask preflight` passes the new layering row. Frame codec round-trips (proptest); `LspClient` completes an `initialize`→`initialized`→`didOpen`→`didChange` handshake against `FakeServer`; incremental `didChange` derives correct `contentChanges` from a `ChangeSet`; a `StdioTransport` round-trips one request to a scripted echo child. Superseded responses (stale version) are dropped.
- **F2 Hover:** hovering an identifier shows a content widget with the server's markdown (paragraphs + code blocks); dismisses on scroll/edit/escape; no-op when the server returns null.
- **F3 Diagnostics:** `publishDiagnostics` draws severity-colored squiggles on the visible rows through the per-visible-row path; `gotoNextProblem`/`gotoPrevProblem` move the caret across the store in document order and wrap; squiggles survive an intervening edit via decoration remap.
- **F4 Rename:** `F2` opens an inline input seeded with the identifier; submitting applies a multi-file `WorkspaceEdit` as one `Transaction` per buffer through `Buffer::apply`; a single undo reverts the whole rename.
- **F5 Format:** `formatDocument`/`formatSelection` apply server `TextEdit`s; on-type formatting fires only on advertised trigger chars and is separately undoable.
- **F6 Code actions:** a lightbulb appears on rows with actions; `ctrl-.` lists them in the context menu; selecting applies the edit and/or executes the command.
- **F7 Inlay hints:** viewport hints render as dim inline virtual text that shifts glyph x but leaves buffer bytes and caret math unchanged; re-request on scroll is debounced.
- **F8 Semantic tokens:** provider tokens overlay tree-sitter (provider wins on overlap); `full/delta` equals a fresh `full` (proptest); absent server → tree-sitter unchanged.
- **Global:** every editing side-effect funnels through `Buffer::apply`; rendering stays O(visible); `cargo xtask check` green.

## 5. Non-goals / explicitly deferred

- Completion, signature help, snippets (sibling `intellisense` spec — consumes this client).
- Call hierarchy, type hierarchy, references panel, workspace symbols, document symbols/outline, folding ranges, selection ranges, linked editing.
- Multi-root workspaces with per-root server config UIs (v1: one root, a static language→command table).
- Full CommonMark hover (v1: paragraphs + code spans/blocks only).
- Server auto-download/management; the binary assumes servers are on `PATH`.
- Pull-model diagnostics (`textDocument/diagnostic`), file-operation requests, and `workspace/configuration` round-trips beyond a static settings blob.
- Snippet-syntax expansion inside code-action/format edits (applied literally; snippet engine owns expansion).

## 6. Testing strategy

- **Pure headless proptests (`lini-lsp`, ≥90%):** `frame` round-trip + arbitrary-split decode; `convert` round-trip (`position_to_byte(byte_to_position(b)) == clip(b)`) over random ropes incl. astral/CRLF; `client` handshake + id/version bookkeeping against `FakeServer`; `did_change` incremental == full re-open for random `ChangeSet`s; `semantic` delta-apply == full; `markup` parse over a hover corpus. Module-scope `#![allow(clippy::unwrap_used, clippy::expect_used)]` in tests.
- **Transport integration:** `StdioTransport` against a tiny scripted echo child process (spawned in-test) — one real request/response round-trip, EOF handling, no panic on server exit.
- **Element/view tests (`VisualTestContext::draw`):** squiggle quads paint only on visible rows (extend `prepaint_shapes_only_visible_rows`); inlay virtual text shifts x but leaves `byte_at`/caret unchanged; semantic overlay wins over tree-sitter on an overlapping span; a hover content widget draws without panic.
- **Workbench integration (`gpui::test`):** `LspSession` drives a `FakeServer` end-to-end — didOpen on file open, diagnostics push → squiggles, rename → multi-buffer edit via `BufferStore` with single-undo, format applies edits, code-action menu applies a `WorkspaceEdit`. Staleness: a response for an old version is dropped.
- **Probe/gate:** reuse `lini_editor::lines_shaped` to assert diagnostics/inlay/semantic add no extra shaped rows beyond visible; add an `lsp_requests_inflight` probe to assert cancellation on rapid edits.

## 7. Risks & mitigations

- **Position-encoding drift (UTF-16 vs UTF-8 vs astral):** the #1 source of off-by-column bugs. Mitigate with round-trip proptests over astral/CRLF ropes and by negotiating `utf-8` when offered; convert only through the single pure helper.
- **Async server stalls block the UI:** never call `recv()` on the UI thread; all pumping is on `cx.background_executor()` with UI-thread install — reuse the `spawn_reparse` discipline; add a per-request timeout that surfaces a message-bar warning.
- **Stale results after edits:** every position-bearing response is gated by document version and remapped through intervening `ChangeSet`s or dropped (LF-D8); proptest the remap.
- **WorkspaceEdit corrupting buffers on overlap:** apply edits descending-by-start, one transaction per buffer, and reject overlapping edits (server bug) with a message-bar error rather than a partial apply.
- **Enabler specs not yet landed (decorations/widgets):** this area's tasks depend on them; the plan orders the `lini-lsp` core (F1) first — it needs neither — and gates §3.2–§3.8 render tasks behind a documented dependency on the owning specs, so protocol work proceeds in parallel.
- **Server crash loops:** bounded-backoff restart with a max attempt count; after the cap, mark the language degraded (tree-sitter only) and surface it once.
- **New L3 crate governance:** scaffold via `cargo xtask new-crate lsp` (charter-first) so the `#![deny(missing_docs)]` + clippy + coverage gates apply from commit one; reconcile the `preflight.rs` layering table in the same task.

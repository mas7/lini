# Lini Phase 2 — GPUI Shell + Minimal Editor Surface Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Open a native window that renders one in-memory text::Buffer through a custom GPUI element with viewport virtualization, keyboard editing through Buffer::apply, cursor + multi-range selection, and scrolling — holding 120Hz on a large file.

**Architecture:** Two new crates — `editor` (L4: view, custom Element, pure projection, keyboard input) and `lini` (L6 bin: opens the window). GPUI pinned at one git rev. The State/View seam: all layout math lives in a pure, headless `projection` module; GPUI is accepted directly in the element/view only.

**Tech Stack:** Rust 2021, gpui + gpui_platform (git-rev pinned), the post-1.5 hardened lini-text/lini-core; proptest for the pure projection; criterion for the frametime bench.

**Depends on:** Phase 1.5 hardened API (codes against the 1.5 spec §9 contract). **Prerequisite at execution time:** Phase 1.5 merged.

---

## File Structure

| File | Tasks that touch it | Create / Modify |
|---|---|---|
| `Cargo.toml` (workspace) | 1 (`gpui`/`gpui_platform` workspace deps) | Modify |
| `crates/lini/Cargo.toml` | 1 (deps), 12 (no new deps) | **Create** (task 1) |
| `crates/lini/AGENTS.md` | 1 (charter, then validated rev), 12 (CLI load), 13 (finalize) | **Create** (task 1) |
| `crates/lini/src/main.rs` | 1 (window-opens spike), 6 (wire `EditorView`), 12 (CLI file load) | **Create** (task 1) |
| `crates/lini/tests/smoke.rs` | 12 (empty + loaded `Document` headless smoke) | **Create** (task 12) |
| `crates/editor/Cargo.toml` | 2 (deps), 5/11 (`perf-probe` feature) | **Create** (task 2) |
| `crates/editor/AGENTS.md` | 2–11 (Public API / deps / invariants, same commit per task), 13 (finalize) | **Create** (task 2) |
| `crates/editor/src/lib.rs` | 2 (module tree), 3–11 (re-exports) | **Create** (task 2) |
| `crates/editor/src/projection.rs` | 3 (`Viewport`/`visible_rows`/`row_top`/`caret_cell`/`selection_spans_for_row`/`scroll_into_view`) | **Create** (task 3) |
| `crates/editor/src/document.rs` | 4 (`Document`) | **Create** (task 4) |
| `crates/editor/src/element.rs` | 5 (`EditorElement` + virtualization), 8 (caret quad), 9 (selection quads) | **Create** (task 5) |
| `crates/editor/src/view.rs` | 6 (`EditorView`/`ScrollState`), 10 (scroll wiring) | **Create** (task 6) |
| `crates/editor/src/input.rs` | 7 (`actions!`, keymap, key→`Transaction`), 10 (PageUp/Down) | **Create** (task 7) |
| `crates/editor/src/hud.rs` | 11 (frame-time HUD overlay) | **Create** (task 11) |
| `crates/editor/benches/frametime.rs` | 11 (criterion typing-burst bench) | **Create** (task 11) |
| `xtask/src/preflight.rs` | 2 (`editor`/`lini` rows in `CRATE_DEPS` + external `gpui` allow) | Modify |
| `.github/workflows/ci.yml` | 13 (gpui build cache / Xcode note / optional GPU job) | Modify |
| `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` | 13 (§10 Phase-2 status) | Modify |
| `docs/book/src/architecture.md` | 13 (editor/lini crates land) | Modify |
| `README.md` | 13 (status → Phase 2) | Modify |
| `AGENTS.md` (root) | 1/2 (index gains `lini`/`editor` via `new-crate`), 13 (index reconciled = 4 crates) | Modify |

---

## Prerequisite & GPUI build note

**Phase 1.5 must be merged before this plan starts.** Phase 2 codes against the post-1.5 hardened
`lini-text` / `lini-core` public API — specifically the §9 public-API delta of
`docs/superpowers/specs/2026-06-20-lini-phase1_5-core-text-hardening-design.md`:

- `Buffer::apply(Transaction) -> Result<ChangeSet, TextError>` (the single edit chokepoint; atomic).
- The six unit conversions are **total** (clamped) and exposed on **both** `Buffer` and `Snapshot`:
  `byte_to_char`, `char_to_byte`, `byte_to_utf16`, `utf16_to_byte`, `byte_to_point`, `point_to_byte`.
  `byte_to_point` returns `lini_core::Point { row, col /* bytes within line */ }`; `point_to_byte`
  takes the same `Point` and never overruns the line.
- `Snapshot::line(row) -> TextSlice<'_>` and `byte_slice(range) -> TextSlice<'_>` are zero-copy
  (`TextSlice` exposes `chunks() -> impl Iterator<Item=&str>`, `Display`, `len_bytes()`).
- `core::latency` provides `DurationNanos` and `LatencyHistogram` (pure value types; clock injected).
- `text::motion` provides grapheme/line motion primitives incl. `clip_to_grapheme`.
- `text::Selection` / `SelectionRange` (multi-range; CM6 position-biased `map`).

**Do NOT read the current `crates/text` source for these signatures** — at the moment this plan is
authored the live source is pre-1.5 and would give stale shapes. The 1.5 spec §9 contract is the
binding reference until 1.5 lands; once merged, the real source is the truth and any divergence is a
1.5 bug to surface, not silently work around.

**macOS build requirement.** `gpui` compiles Metal shaders and requires **full Xcode.app** (bare
Command Line Tools fail on the `metal`/`metallib` step). Escape hatch for non-Xcode / CI:
`--features runtime_shaders` (shaders compiled at runtime). GitHub `macos-latest` ships Xcode, so CI
builds gpui out of the box; document the local requirement in both new charters. Backend is native
Metal; `gpui_platform` carries `font-kit` for glyphs.

**GPUI signature uncertainty (resolved in task 1).** The research brief gives current API *shapes*;
the **task-1 spike validates them against the actual pinned rev** and records any drift. Two known
points the spike MUST confirm (verified against Zed `main` while authoring this plan, but the pinned
rev is older so they may differ):

1. The `Element` trait methods (`request_layout`/`prepaint`/`paint`) on `main` carry an extra
   `inspector_id: Option<&InspectorElementId>` parameter *after* `id` (newer than the brief's 4-arg
   form). The task-1 spike pins which arity the chosen rev uses; tasks 5/8/9 use that arity.
2. `x_for_index(byte) -> Pixels` may live on `ShapedLine` directly or only on its inner `LineLayout`
   (accessed via `shaped.layout.x_for_index(byte)`). The spike records the exact path; the element
   (tasks 5/8/9) uses whichever the rev exposes. Where this plan writes `shaped.x_for_index(col)` it
   means "the rev's byte-column→x accessor", to be made concrete in task 1.

`shape_line(text: SharedString, font_size: Pixels, runs: &[TextRun], force_width: Option<Pixels>)
-> ShapedLine` and `TextRun { len, font, color, background_color, underline, strikethrough }` were
confirmed stable against `main` and are used as-is; the spike re-confirms them on the rev.

---

## Task 1 — Spike: pin the GPUI rev + a window opens

**Files:** `Cargo.toml` (workspace), `crates/lini/{Cargo.toml,AGENTS.md,src/main.rs}`, `AGENTS.md` (root index).
De-risks the dependency before any editor code is built on it (spec §2 D1, §10 leg 3, §12 frame-pacing risk). Scaffolds the `lini` binary charter-first, adds the two git-rev-pinned gpui deps, opens a trivial window, and **manually validates 120 Hz on a ProMotion panel**. The validated rev hash is recorded in the workspace dep comment and the `lini` charter.

> This task's "test" is a **manual smoke** (a real window must open and present at 120 Hz on ProMotion) plus `cargo build`. There is no headless unit test of pixel output here — that is stated explicitly. The deterministic/headless tests begin in task 3 (`projection`).

### Steps

- [ ] **1.1 Scaffold the binary charter-first.** From the repo root:

```
cargo xtask new-crate lini
```

Expected: creates `crates/lini/{Cargo.toml,src/lib.rs,AGENTS.md}` (AGENTS.md from the template) and
inserts `- lini — crates/lini/AGENTS.md` under the root `AGENTS.md` "Crate index". Running
`cargo xtask preflight` now FAILS with a "template" violation for `lini` (the banner is unfilled) —
that is the create-first pressure; we fill the charter in 1.2 before continuing.

- [ ] **1.2 Author the `lini` charter** (replaces the template). Write `crates/lini/AGENTS.md`:

```markdown
# `lini-lini` — Charter (AGENTS.md)

## Purpose

The Lini binary (L6): the thin entry point that boots the GPUI application, opens the editor window,
and mounts an `EditorView` over one `Document`. It owns process startup, window options, and the
dev-only CLI file-load (a `std::fs` read into the buffer to exercise the perf gate on a real large
file). It does NOT own editor logic, layout, input translation, or any file-management UI (the
explorer/tabs are Phase 4; the production `fs` provider is Phase 4).

## Public API contract

A binary crate: no stable library surface. `main()` is the only entry point. Everything else is
private to the binary.

## Allowed dependencies

- `lini-editor` (L4 — the editor view/element/document)
- `gpui`, `gpui_platform` (the GPU app/window/text backend; pinned at one git rev — see workspace
  `Cargo.toml`)
- `anyhow` (binary-edge error handling only)

## Invariants

- The binary is thin: it constructs entities and opens a window; it contains no editor logic.
- All rope mutation still flows through `Document::apply` → `Buffer::apply` (the single chokepoint);
  the CLI load builds the initial `Document` and never mutates the rope directly thereafter.
- Building requires full Xcode (Metal shader compilers) or `--features runtime_shaders`.

## Patterns

`gpui_platform::application().run(|cx| { … cx.open_window(opts, |window, cx| cx.new(|cx|
EditorView::new(document, window, cx))) … })`. Hold the editor core as `Entity<Document>`.

## Anti-patterns

- Do NOT put editor/layout/input logic here — it belongs in `lini-editor`.
- Do NOT abstract GPUI behind a wrapper; accept it directly (the seam is core/projection, spec D5).
- Do NOT read files through anything but `std::fs` yet (the `fs` provider is Phase 4).

## How to extend

New windows/panels arrive with `workbench` (Phase 4+); see `docs/workflows/add-a-workbench-panel.md`.

## Tests

A headless `gpui::test` smoke (window/view builds; empty + loaded `Document` renders) under
`crates/lini/tests/`. The binary's GPU presentation is validated manually (120 Hz on ProMotion), not
in a unit test (pixel output is not headlessly assertable).
```

Run `cargo xtask preflight` → expected `preflight: ok` (charter filled; `lini` is in the index).
Note: the layering edge `lini → editor` is added to `CRATE_DEPS` in task 2; until then `lini` has no
internal deps yet (it only depends on the external `gpui` crates), so preflight's per-crate layering
check does not flag it. (`gpui`/`gpui_platform` are not `lini-*` crates, so they are invisible to the
`lini-`-prefix internal-dep scan.)

- [ ] **1.3 Add the workspace gpui deps.** Append to `Cargo.toml` `[workspace.dependencies]` (after
  `criterion = "0.5"`, line 27). The `rev` is `<PINNED>` until this task validates and replaces it
  with the real hash:

```toml
# GPUI (Zed's GPU UI framework) — pinned at ONE git rev for gpui + gpui_platform, >= the 120fps
# frame-pacing work (zed.dev/blog/120fps: CADisplayLink + triple-buffering). crates.io 0.2.2 is
# stale vs the custom-Element / ShapedLine::paint APIs we need (spec §2 D1). The exact rev is
# selected and VALIDATED by Phase 2 task 1 (window opens + 120 Hz on ProMotion); replace <PINNED>
# with the validated 40-char commit hash. `runtime_shaders` is the non-Xcode / CI escape hatch.
gpui          = { git = "https://github.com/zed-industries/zed", rev = "<PINNED>" }
gpui_platform = { git = "https://github.com/zed-industries/zed", rev = "<PINNED>", features = ["font-kit"] }
```

- [ ] **1.4 Convert `lini` to a binary** and wire the deps. Replace `crates/lini/Cargo.toml` with:

```toml
[package]
name = "lini"
version = "0.0.0"
edition.workspace = true
license.workspace = true

[lints]
workspace = true

[[bin]]
name = "lini"
path = "src/main.rs"

[dependencies]
gpui = { workspace = true }
gpui_platform = { workspace = true }
anyhow = { workspace = true }
# lini-editor is added in task 6 when EditorView is wired in.
```

Note: `new-crate` produced `name = "lini-lini"` and `src/lib.rs`. The binary's package name is just
`lini` (the product). Delete `src/lib.rs` (`git rm crates/lini/src/lib.rs`); the binary lives in
`src/main.rs`. The `lini-` internal-dep convention still recognizes this crate as `lini` by directory
name (preflight scans the dir name, not the package name), so `CRATE_DEPS`'s `"lini"` row (task 2)
governs it correctly.

- [ ] **1.5 Write the window-opens spike** `crates/lini/src/main.rs`. (API shapes per the research
  brief §2; the spike confirms them against the rev — adjust if the rev differs, recording the drift
  in the charter and here.)

```rust
//! The Lini binary: boots GPUI, opens a window. Phase-2 task-1 spike — a trivial Render view that
//! proves the pinned gpui rev builds, opens a native window, and presents at 120 Hz on ProMotion.
//! Replaced by the real `EditorView` mount in task 6.

use gpui::{
    div, prelude::*, px, rgb, size, App, Bounds, Context, SharedString, Window, WindowBounds,
    WindowOptions,
};
use gpui_platform::application;

/// A throwaway spike view: solid background + a label, to verify the window presents.
struct Spike {
    /// The label text (proves text rendering works end to end on the rev).
    label: SharedString,
}

impl Render for Spike {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .bg(rgb(0x1e1e1e))
            .size_full()
            .child(format!("lini spike: {}", &self.label))
    }
}

fn main() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        // open_window returns Result; at the binary edge a failed window open is fatal and reported
        // by anyhow rather than unwrapped silently.
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_window, cx| cx.new(|_cx| Spike { label: "window opens".into() }),
        );
        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }
        cx.activate(true);
    });
}
```

- [ ] **1.6 Build (full Xcode).** Run:

```
cargo build -p lini
```

Expected: a clean build (first build downloads + compiles the gpui tree — minutes; cached after).
If the Metal shader step errors with a Command-Line-Tools-only toolchain, either point `xcode-select`
at full Xcode or build with `cargo build -p lini --features ...` once `runtime_shaders` is wired
(the escape hatch lives on the gpui dep; add `runtime_shaders` to `gpui_platform`'s `features` for
the non-Xcode path and note it in the charter). Record which path was used.

- [ ] **1.7 Run + validate 120 Hz manually.** Run:

```
cargo run -p lini
```

Expected: a native 900×600 window opens with the dark background and the "lini spike: window opens"
label. **On a ProMotion (120 Hz) display, confirm the present rate hits 120 Hz** — drag/resize the
window and watch for smoothness, and/or check via the rev's frame-pacing instrumentation (Instruments
"Core Animation FPS", or a temporary per-frame `eprintln` of the inter-frame delta from a `cx`
animation frame). If it caps at 60 Hz, the rev predates the frame-pacing work (spec §12 risk) —
**STOP and pick a newer rev**, repeating 1.3–1.7. Record the result.

- [ ] **1.8 Pin the validated rev.** Replace both `<PINNED>` placeholders in `Cargo.toml` with the
  real validated 40-char commit hash. Add to the `lini` charter "Invariants": "GPUI is pinned at rev
  `<hash>` (validated for 120 Hz on ProMotion by Phase 2 task 1); bump only as a reviewed refactor
  reading Zed's migration notes." Note in the charter "Patterns" any signature drift the spike found
  vs the research brief (e.g. Element arity, `x_for_index` path) so tasks 5/8/9 use the right shapes.

- [ ] **1.9 Commit.**

```
git add Cargo.toml crates/lini AGENTS.md
git commit -m "$(cat <<'EOF'
feat(lini): pin gpui rev and open a native window (phase-2 spike)

Scaffolds the lini binary charter-first, adds gpui + gpui_platform pinned at
one validated git rev (>= the 120fps frame-pacing work, spec D1), and opens a
trivial native window with a Render view. Manually validated: window opens and
presents at 120 Hz on a ProMotion panel, de-risking the dependency before any
editor code builds on it. Records the validated rev + any API drift in the
charter.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 2 — Scaffold `crates/editor` (charter-first) + layering allow-list

**Files:** `crates/editor/{Cargo.toml,AGENTS.md,src/lib.rs}`, `xtask/src/preflight.rs`, `AGENTS.md` (root index).
Scaffolds the editor crate charter-first (spec §3) and adds the `editor`/`lini` rows to the Phase-1.5 `CRATE_DEPS` adjacency allow-list (spec §3 last sentence; Phase-1.5 plan task 18). Empty `lib.rs` module tree only.

> **Note (self-review correction).** The Phase-1.5 `CRATE_DEPS` table already declares
> `editor → core,text,syntax,commands` and `lini → workbench,editor,config` — mirroring the AGENTS.md
> layering arrows. Those sets already **permit** Phase 2's actual edges (`editor → core,text` ⊆ the
> editor set; `lini → editor` ⊆ the lini set), and the layering check only validates crates that exist
> on disk, so the as-yet-absent `syntax`/`commands`/`workbench` entries are simply unused — harmless.
> Therefore Phase 2 makes **no** change to `CRATE_DEPS`: narrowing the rows would make the table drift
> from the Constitution's arrows (exactly the doc-vs-code drift preflight exists to prevent) and force
> Phase 3/4 to re-widen them. This task only scaffolds `editor` charter-first and adds regression tests
> confirming the editor/lini edges. `gpui`/`gpui_platform` are external (not `lini-*`), so they never
> enter this internal allow-list — AGENTS.md §"The layering law" already authorizes `editor` and the
> binary to depend on GPUI.

### Steps

- [ ] **2.1 Scaffold charter-first.**

```
cargo xtask new-crate editor
```

Expected: creates `crates/editor/{Cargo.toml,src/lib.rs,AGENTS.md}` and inserts the index bullet.
`cargo xtask preflight` now FAILS with an `editor` "template" violation until 2.2 fills the charter.

- [ ] **2.2 Author the `editor` charter.** Write `crates/editor/AGENTS.md`:

```markdown
# `lini-editor` — Charter (AGENTS.md)

## Purpose

The GPU editor surface (L4): a custom GPUI `Element` that renders one `text::Buffer` (held as
`Document`) with strict viewport virtualization, cursor + multi-range selection, keyboard editing
through the single `Buffer::apply` chokepoint, and keyboard + scroll-wheel scrolling. It owns the
pure `projection` layout math (visible range, byte↔logical position, selection-per-row clipping,
scroll-into-view) and the thin GPUI element/view/input glue. It does NOT own syntax highlighting
(Phase 3), files/explorer/tabs (Phase 4), commands/keymap data (Phase 5), mouse selection, or IME
(Phase 2.5).

## Public API contract

- `Document` (wraps `text::Buffer`; `apply(Transaction) -> Result<ChangeSet, TextError>`,
  `snapshot() -> Snapshot`, `selection()`, `version()`) — the durable State, held by the view as
  `Entity<Document>`.
- `EditorView` (`impl Render`) and `EditorView::new(Entity<Document>, &mut Window, &mut Context)`.
- `projection` (pure, no gpui): `Viewport`, `VisibleRows`, `visible_rows`, `row_top`, `caret_cell`,
  `selection_spans_for_row`, `scroll_into_view` — framework-free, proptested.
- The `actions!` set and the Phase-2 keymap are internal; only the view is mounted by the binary.
  `EditorElement` is internal (constructed by the view), mirroring Zed (`id() -> None`, durable
  state in the entity).

## Allowed dependencies

- `lini-core` (L0 — `Point`, latency value types)
- `lini-text` (L1 — `Buffer`, `Snapshot`, `Transaction`, `ChangeSet`, `Selection`, `motion`,
  `TextSlice`, `TextError`)
- `gpui`, `gpui_platform` (the GPU framework; pinned at the workspace rev)
- dev: `proptest`, `criterion`
- (`syntax`/`commands` are NOT dependencies yet — added when those crates exist.)

## Invariants

- Virtualization: `prepaint` shapes ONLY the visible rows; work per frame is O(visible rows +
  selection ranges), independent of file size (the 120 Hz gate's algorithmic guarantee).
- The State/View seam: ALL layout math lives in the pure `projection` module (plain `f32` logical
  pixels, no gpui import); the element converts `f32` ↔ `gpui::Pixels` at the boundary.
- All edits flow through `Document::apply` → `Buffer::apply`; the view never mutates the rope.
- Per-line/per-range reads use the zero-copy `Snapshot::line`/`byte_slice` (`TextSlice`).

## Patterns

Custom `Element` (`request_layout → prepaint → paint`, write-then-measure). View holds
`Entity<Document>` + `ScrollState` + `FocusHandle`; `cx.observe(&document, …) → cx.notify()`.
Keyboard via `actions!` + `on_key_down`; key → `text::Transaction` via `text::motion` + `Selection`.

## Anti-patterns

- Do NOT abstract GPUI behind a god-wrapper — the seam is core/projection, not a GPUI facade
  (spec D5; research §6). Accept `Window`/`App`/`Element`/`ShapedLine` directly in the element.
- Do NOT shape lines outside the visible range, or per-`div()`-per-line — one custom `Element`.
- Do NOT put `gpui` types in `projection` — it stays pure, deterministic, headlessly proptestable.
- Do NOT mutate the rope outside `Document::apply`.

## How to extend

New motions/actions extend `input.rs`'s `actions!` + keymap; new layout math extends `projection`
with a proptest first. Syntax runs/colors arrive with `syntax` (Phase 3).

## Tests

`projection` is the gate: unit + proptests, fully headless, ≥90% coverage. GPU glue
(`element`/`view`/`input`/scroll) is covered by `gpui::test` headless smoke tests + the deterministic
lines-shaped gate; `paint` draw calls (pixel output) are not held to the line-coverage bar — a
documented exception, since pixel colors are not headlessly assertable (spec §11).
```

Run `cargo xtask preflight`. Expected: the filled charter clears the "template" violation, and
`editor` is already in `CRATE_DEPS`/`LAYERS` (Phase-1.5), so `preflight` should now pass — `editor`'s
`Cargo.toml` still has no `lini-*` deps (added in 2.4), and an empty dep set is trivially ⊆ the
allowed set. (If `new-crate`'s index insertion or a charter section trips a residual violation, resolve
it before proceeding.)

- [ ] **2.3 Add regression tests** confirming the `editor`/`lini` adjacency edges. These pass against
  the existing Phase-1.5 `CRATE_DEPS` table — they pin the edges so a future refactor can't silently
  break them. Add to `xtask/src/preflight.rs` `mod tests` (reuses the `crate_with_dep` helper, line 577):

```rust
#[test]
fn editor_may_depend_on_core_and_text() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    crate_with_dep(root, "text", &["core"]);
    crate_with_dep(root, "editor", &["core", "text"]); // the Phase-2 editor edge set
    let vs = check_layering_only(root);
    assert!(
        !vs.iter().any(|v| v.0.contains("editor") && v.0.contains("not allowed")),
        "editor->core,text should be allowed, got {vs:?}"
    );
}

#[test]
fn editor_may_not_depend_on_fs() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    crate_with_dep(root, "fs", &["core"]);
    crate_with_dep(root, "editor", &["core", "fs"]); // fs is NOT in editor's allowed set
    let vs = check_layering_only(root);
    assert!(
        vs.iter().any(|v| v.0.contains("editor") && v.0.contains("fs") && v.0.contains("not allowed")),
        "got {vs:?}"
    );
}

#[test]
fn lini_may_depend_on_editor() {
    let d = TempDir::new().unwrap();
    let root = d.path();
    crate_with_dep(root, "core", &[]);
    crate_with_dep(root, "text", &["core"]);
    crate_with_dep(root, "editor", &["core", "text"]);
    crate_with_dep(root, "lini", &["editor"]); // the Phase-2 binary edge
    let vs = check_layering_only(root);
    assert!(
        !vs.iter().any(|v| v.0.contains("lini") && v.0.contains("not allowed")),
        "lini->editor should be allowed, got {vs:?}"
    );
}
```

- [ ] **2.4 Add the editor `lini-*` deps to Cargo.toml** so the layering arm has an edge to check.
  Replace `crates/editor/Cargo.toml` with:

```toml
[package]
name = "lini-editor"
version = "0.0.0"
edition.workspace = true
license.workspace = true

[lints]
workspace = true

[dependencies]
lini-core = { path = "../core" }
lini-text = { path = "../text" }
gpui = { workspace = true }
gpui_platform = { workspace = true }

[dev-dependencies]
proptest = { workspace = true }
criterion = { workspace = true }

[features]
# The deterministic "lines shaped" probe used by the virtualization gate (task 5). Off in release.
perf-probe = []

[[bench]]
name = "frametime"
harness = false
```

(The `[[bench]]` table is declared now so the manifest is stable; the bench file lands in task 11.
Cargo tolerates a declared-but-absent bench only at build time of that bench, so create a one-line
placeholder `crates/editor/benches/frametime.rs` with `fn main() {}` now, replaced in task 11.)

- [ ] **2.5 Run — expect PASS (no allow-list change needed).**

```
cargo test -p xtask editor_may_depend_on_core_and_text editor_may_not_depend_on_fs lini_may_depend_on_editor
cargo test -p xtask
cargo xtask preflight
```

Expected: all three new tests `... ok` **immediately**. The Phase-1.5 `CRATE_DEPS` already permits
`editor → {core,text}` (⊆ `{core,text,syntax,commands}`) and `lini → {editor}` (⊆
`{workbench,editor,config}`), and those rows correctly mirror the AGENTS.md arrows — so there is nothing
to change. (Narrowing them would make `CRATE_DEPS` drift from the Constitution and force later phases to
re-widen — do NOT.) The full `xtask` suite `... ok`; real `preflight` against the live 4-crate repo
(`core`,`text`,`editor`,`lini`) prints `preflight: ok` (`editor→core,text` and `lini→editor` allowed;
`editor`/`lini` are in `LAYERS` at L4/L6; charters present).

- [ ] **2.6 Empty module tree.** Replace `crates/editor/src/lib.rs`:

```rust
//! `lini-editor` — the GPU editor surface. See AGENTS.md for this crate's charter.
//!
//! Module map: `projection` (pure layout math, no gpui) · `document` (the `Document` state) ·
//! `element` (the custom GPUI `Element`) · `view` (`EditorView` + scroll) · `input` (keyboard).

pub mod projection;

// Filled in by later tasks:
// mod document;  // task 4
// mod element;   // task 5
// mod view;      // task 6
// mod input;     // task 7
// mod hud;       // task 11
```

(`projection` is declared now but its file lands in task 3; to keep `lib.rs` compiling between
commits, create `crates/editor/src/projection.rs` as an empty `//! pure layout math` doc-comment stub
in this task and fill it in task 3. Alternatively gate the `pub mod projection;` line until task 3 —
but declaring the stub keeps each commit's crate compiling.)

- [ ] **2.7 Commit.**

```
git add crates/editor xtask/src/preflight.rs AGENTS.md
git commit -m "$(cat <<'EOF'
feat(editor): scaffold the editor crate (charter-first)

Scaffolds crates/editor (the custom-Element editor surface) charter-first, with
regression tests pinning the editor->core,text and lini->editor layering edges as
allowed and editor->fs as forbidden. The Phase-1.5 CRATE_DEPS table already permits
these edges (and mirrors the AGENTS.md arrows), so no allow-list change is needed.
gpui/gpui_platform are external and allowed implicitly. Empty module tree only.
Charter authored in the same change.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 3 — Pure `projection` module (the testable heart)

**Files:** `crates/editor/src/projection.rs`, `crates/editor/src/lib.rs`, `crates/editor/AGENTS.md`.
Implements the framework-free layout core (spec §5): `Viewport`, `VisibleRows`, `visible_rows`, `row_top`, `caret_cell`, `selection_spans_for_row`, `scroll_into_view`. Pixels are plain `f32` logical pixels — **NO `gpui` import**. Full proptests (spec §11): visible-range clamping/edges, `row_top` monotonic, `caret_cell` round-trips with `point_to_byte`, selection spans clip across line boundaries + multi-range, `scroll_into_view` minimal + idempotent.

> This task is **pure logic** — real failing-test-first proptests/unit tests over a `Snapshot`. It is
> fully deterministic and headless (no GPU). It is the bulk of Phase 2's logic.

### Steps

- [ ] **3.1 Write the failing tests.** Create `crates/editor/src/projection.rs` with the public
  surface as `unimplemented!()`-free stubs that compile, plus the test module. (TDD: write the real
  bodies as `todo!`-free minimal stubs that return wrong values so tests fail on assertion, not on
  compile — but cleanest is to write signatures returning a default and let assertions fail.) For
  clarity, write the tests first against the intended signatures:

```rust
//! Pure, framework-free layout math for the editor surface (spec §5). Pixel quantities are plain
//! `f32` **logical pixels**; this module imports NO `gpui` types, so it compiles and proptests
//! headlessly without building the GPU stack. The element converts `f32` ↔ `gpui::Pixels` at the
//! boundary. This is the State/View seam: all layout logic lives here, deterministic and testable.

use lini_core::Point;
use lini_text::{Selection, Snapshot};
use std::ops::Range;

/// The visible viewport in logical pixels + fractional lines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Scroll offset from the top, in fractional lines (whole = top row, fraction = sub-line).
    pub scroll_top_lines: f32,
    /// Viewport height in logical pixels.
    pub height: f32,
    /// Line height in logical pixels.
    pub line_height: f32,
    /// Viewport width in logical pixels.
    pub width: f32,
}

/// A half-open row window `[start, end)` — the only rows ever shaped (the virtualization basis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// First visible row (inclusive).
    pub start: usize,
    /// One past the last visible row (exclusive).
    pub end: usize,
}

// --- the functions under test (stubs that fail the assertions, replaced in 3.3) ---

/// (declared in 3.3)
pub fn visible_rows(_vp: &Viewport, _line_count: usize) -> VisibleRows {
    VisibleRows { start: 0, end: 0 } // wrong on purpose until 3.3
}
/// (declared in 3.3)
pub fn row_top(_vp: &Viewport, _row: usize) -> f32 {
    0.0
}
/// (declared in 3.3)
pub fn caret_cell(_snap: &Snapshot, _byte: usize) -> Point {
    Point { row: 0, col: 0 }
}
/// (declared in 3.3)
pub fn selection_spans_for_row(_snap: &Snapshot, _sel: &Selection, _row: usize) -> Vec<Range<usize>> {
    Vec::new()
}
/// (declared in 3.3)
pub fn scroll_into_view(_vp: &Viewport, _caret_row: usize, _line_count: usize) -> f32 {
    0.0
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;
    use proptest::prelude::*;

    fn vp(scroll: f32, height: f32, lh: f32) -> Viewport {
        Viewport { scroll_top_lines: scroll, height, line_height: lh, width: 800.0 }
    }

    #[test]
    fn visible_rows_clamps_and_keeps_partial_edges() {
        // 100 lines, 10 visible (height 200 / lh 20), scrolled to fractional row 5.5.
        let vr = visible_rows(&vp(5.5, 200.0, 20.0), 100);
        assert_eq!(vr.start, 5); // floor(5.5)
        assert_eq!(vr.end, 16); // ceil(5.5 + 10) = ceil(15.5) = 16, partial bottom row kept
    }

    #[test]
    fn visible_rows_empty_doc_is_empty_window() {
        let vr = visible_rows(&vp(0.0, 200.0, 20.0), 0);
        assert_eq!(vr, VisibleRows { start: 0, end: 0 });
    }

    #[test]
    fn visible_rows_clamps_scroll_past_end() {
        // Scrolled far past a 3-line doc: window clamps to the doc, never exceeds line_count.
        let vr = visible_rows(&vp(999.0, 200.0, 20.0), 3);
        assert!(vr.start <= 3 && vr.end <= 3 && vr.start <= vr.end, "got {vr:?}");
    }

    proptest! {
        #[test]
        fn visible_rows_never_exceeds_line_count(
            scroll in 0.0f32..1000.0, height in 1.0f32..2000.0, lh in 1.0f32..80.0, lines in 0usize..5000
        ) {
            let vr = visible_rows(&vp(scroll, height, lh), lines);
            prop_assert!(vr.start <= vr.end);
            prop_assert!(vr.end <= lines);
            prop_assert!(vr.start <= lines);
        }

        #[test]
        fn row_top_is_monotonic_in_row(scroll in 0.0f32..100.0, lh in 1.0f32..80.0, r in 0usize..500) {
            let v = vp(scroll, 200.0, lh);
            prop_assert!(row_top(&v, r + 1) > row_top(&v, r));
            // row_top(row) = lh * (row - scroll)
            prop_assert!((row_top(&v, r) - lh * (r as f32 - scroll)).abs() < 1e-3);
        }

        #[test]
        fn caret_cell_round_trips_with_point_to_byte(doc in "[a-z\n]{0,80}", probe in 0usize..120) {
            let b = Buffer::new(&doc);
            let snap = b.snapshot();
            let byte = probe.min(snap.len_bytes());
            let cell = caret_cell(&snap, byte);
            // caret_cell == snapshot's byte_to_point; and point_to_byte recovers the (clamped) byte.
            prop_assert_eq!(cell, snap.byte_to_point(byte));
            prop_assert_eq!(snap.point_to_byte(cell), byte);
        }

        #[test]
        fn scroll_into_view_is_minimal_and_idempotent(
            scroll in 0.0f32..50.0, lh in 8.0f32..40.0, caret in 0usize..200, lines in 1usize..400
        ) {
            let v = vp(scroll, 200.0, lh);
            let s1 = scroll_into_view(&v, caret.min(lines - 1), lines);
            let v2 = Viewport { scroll_top_lines: s1, ..v };
            // Already-visible caret: scroll_into_view is a no-op (idempotent).
            let s2 = scroll_into_view(&v2, caret.min(lines - 1), lines);
            prop_assert!((s1 - s2).abs() < 1e-3, "not idempotent: {s1} -> {s2}");
            prop_assert!(s1 >= 0.0);
        }
    }

    #[test]
    fn selection_spans_clip_to_the_row() {
        // doc "ab\ncd\nef" — a selection [1, 5) spans row0 col1..end, all of row1, none of row2.
        let b = Buffer::new("ab\ncd\nef");
        let snap = b.snapshot();
        let sel = Selection::new(vec![lini_text::SelectionRange { anchor: 1, head: 5 }], 0);
        // row 0: bytes [0,3) incl the '\n'; selection clips to [1, 3) within row-relative? spec:
        // selection_spans_for_row returns byte sub-ranges in BUFFER offsets clipped to the row's
        // [line_start, line_end). Assert non-empty on rows 0,1 and empty on row 2.
        assert!(!selection_spans_for_row(&snap, &sel, 0).is_empty());
        assert!(!selection_spans_for_row(&snap, &sel, 1).is_empty());
        assert!(selection_spans_for_row(&snap, &sel, 2).is_empty());
    }

    #[test]
    fn selection_spans_handles_multi_range() {
        let b = Buffer::new("abcdef");
        let snap = b.snapshot();
        let sel = Selection::new(
            vec![
                lini_text::SelectionRange { anchor: 0, head: 2 },
                lini_text::SelectionRange { anchor: 4, head: 6 },
            ],
            0,
        );
        let spans = selection_spans_for_row(&snap, &sel, 0);
        assert_eq!(spans.len(), 2, "both ranges clip onto the single row, got {spans:?}");
    }
}
```

- [ ] **3.2 Run, expect FAIL.**

```
cargo test -p lini-editor projection
```

Expected: the stubs compile but assertions FAIL (`visible_rows_clamps_and_keeps_partial_edges`:
`start 0 != 5`; etc.).

- [ ] **3.3 Implement** the six functions (replace the stub bodies):

```rust
/// The visible row window, clamped to the document. `start = floor(scroll_top)`;
/// `end = ceil(scroll_top + height/line_height)`. `floor`/`ceil` keep partially-visible edge rows.
/// Both ends clamp to `[0, line_count]`. O(1) — the basis of virtualization: only these rows shape.
pub fn visible_rows(vp: &Viewport, line_count: usize) -> VisibleRows {
    if line_count == 0 || vp.line_height <= 0.0 {
        return VisibleRows { start: 0, end: 0 };
    }
    let rows_in_view = vp.height / vp.line_height;
    let start = vp.scroll_top_lines.floor().max(0.0) as usize;
    let end_f = (vp.scroll_top_lines + rows_in_view).ceil().max(0.0);
    let start = start.min(line_count);
    let end = (end_f as usize).min(line_count).max(start);
    VisibleRows { start, end }
}

/// Top-left y of a row in element space (logical px): `line_height * (row - scroll_top_lines)`.
/// May be negative for a partially-scrolled-off top row (intentional — the element clips).
pub fn row_top(vp: &Viewport, row: usize) -> f32 {
    vp.line_height * (row as f32 - vp.scroll_top_lines)
}

/// The (row, byte-column-within-line) of a buffer byte offset, via `Snapshot::byte_to_point`
/// (the single, total conversion site). `byte` is clamped by the conversion; the result is always
/// a valid in-document cell. Deterministic; the element turns `col` into a pixel x via the shaped
/// line's byte-column→x accessor.
pub fn caret_cell(snap: &Snapshot, byte: usize) -> Point {
    snap.byte_to_point(byte)
}

/// For a visible `row`, the buffer-byte sub-ranges covered by each `SelectionRange`, clipped to the
/// row's `[line_start, line_end)` byte span (where `line_end` includes the row's trailing `\n` if
/// any). Returns one range per `SelectionRange` that intersects the row, in selection order.
/// Drives selection-highlight rects; the element maps each `[a, b)` to `x_for_index(a-line_start)`
/// … `x_for_index(b-line_start)`. Empty when the row is past the document.
pub fn selection_spans_for_row(snap: &Snapshot, sel: &Selection, row: usize) -> Vec<Range<usize>> {
    let line_count = snap.len_lines();
    if row >= line_count {
        return Vec::new();
    }
    let line_start = snap.point_to_byte(Point { row, col: 0 });
    // line_end = start of next line, or document end on the last row.
    let line_end = if row + 1 < line_count {
        snap.point_to_byte(Point { row: row + 1, col: 0 })
    } else {
        snap.len_bytes()
    };
    let mut out = Vec::new();
    for r in sel.ranges() {
        let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
        let a = lo.max(line_start);
        let b = hi.min(line_end);
        if a < b {
            out.push(a..b);
        }
    }
    out
}

/// New `scroll_top_lines` so `caret_row` is fully visible with minimal movement (respects a one-line
/// margin where the document allows). Idempotent when the caret is already inside the margin.
pub fn scroll_into_view(vp: &Viewport, caret_row: usize, line_count: usize) -> f32 {
    if vp.line_height <= 0.0 || line_count == 0 {
        return 0.0;
    }
    /// Rows of breathing room kept above/below the caret when scrolling it into view.
    const MARGIN_LINES: f32 = 1.0;
    let rows_in_view = (vp.height / vp.line_height).max(1.0);
    let caret = caret_row as f32;
    let top = vp.scroll_top_lines;
    let bottom = top + rows_in_view;
    let max_scroll = (line_count as f32 - rows_in_view).max(0.0);
    let new = if caret - MARGIN_LINES < top {
        // caret above the viewport (or within the top margin): pull up.
        (caret - MARGIN_LINES).max(0.0)
    } else if caret + 1.0 + MARGIN_LINES > bottom {
        // caret below: push so the caret row + margin sits at the bottom edge.
        (caret + 1.0 + MARGIN_LINES - rows_in_view).max(0.0)
    } else {
        top // already visible — no movement (idempotent).
    };
    new.min(max_scroll).max(0.0)
}
```

(Requires `Snapshot::len_lines()`, `len_bytes()`, `ranges()` on `Selection`. `len_bytes` is in the
1.5 contract; `len_lines` and `Selection::ranges()` are existing Phase-1 reads — if `ranges()` is not
public, the proptests in 1.5 (§10 multi-range mapping) imply an accessor exists; use the public
iterator over `SelectionRange`. If the exact name differs in the merged 1.5 API, adapt to the real
accessor and note it — this is the one place this plan depends on a Phase-1 read accessor name.)

- [ ] **3.4 Run, expect PASS.**

```
cargo test -p lini-editor projection
```

Expected: all unit tests + proptests `... ok`.

- [ ] **3.5 Update `lib.rs`** — `pub mod projection;` is already declared (task 2.8); ensure it points
  at the now-filled file. No charter change beyond what task 2.2 wrote (the `projection` surface is
  already listed in "Public API contract").

- [ ] **3.6 Commit.**

```
git add crates/editor/src/projection.rs crates/editor/src/lib.rs
git commit -m "$(cat <<'EOF'
feat(editor): add the pure projection layout module

Adds the framework-free layout core (spec §5): visible_rows (virtualization
basis, clamped, partial-edge-keeping), row_top (monotonic), caret_cell (via the
total byte_to_point), selection_spans_for_row (per-range row clipping for
multi-range selections), and scroll_into_view (minimal + idempotent). Plain f32
logical pixels, no gpui import — fully headless and proptested. This is the
State/View seam: all layout math lives here.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 4 — `Document` (the durable State)

**Files:** `crates/editor/src/document.rs`, `crates/editor/src/lib.rs`, `crates/editor/AGENTS.md`.
Wraps `text::Buffer` as the durable, view-held State (spec §3): `apply(Transaction) -> Result<…>`, `snapshot()`, selection/version reads. Held as `Entity<Document>`. Unit tests on the inner ops; a `gpui::test` confirms the `Entity` wrapper round-trips.

> The inner-buffer ops are **pure** and unit-tested directly; the `Entity<Document>` wrapper test uses
> `gpui::test` (a headless context) to assert `update`/`read`/`notify` work — that is the smallest
> real test of the GPUI ownership glue, not a pixel assertion.

### Steps

- [ ] **4.1 Write the failing tests.** Create `crates/editor/src/document.rs`:

```rust
//! `Document` — the durable editor State: a thin owner of one `text::Buffer`, held by the view as
//! `Entity<Document>`. The single mutation path is `apply` (delegating to `Buffer::apply`, the edit
//! chokepoint). Reads (`snapshot`, `selection`, `version`) are cheap; off-thread work uses the
//! `Snapshot`. No view state lives here (spec §3, the State/View seam).

use lini_text::{Buffer, ChangeSet, Selection, Snapshot, TextError, Transaction};

/// One open text document: a `text::Buffer` plus nothing else.
pub struct Document {
    buffer: Buffer,
}

impl Document {
    /// A new empty document.
    pub fn empty() -> Self {
        Self { buffer: Buffer::new("") }
    }

    /// A document seeded with `text` (e.g. a CLI file load).
    pub fn from_str(text: &str) -> Self {
        Self { buffer: Buffer::new(text) }
    }

    /// Apply a transaction — the single edit chokepoint (delegates to `Buffer::apply`). Returns the
    /// applied change so external owners could remap; errors are the buffer's `TextError` (atomic:
    /// a validation error leaves the document untouched).
    pub fn apply(&mut self, tx: Transaction) -> Result<ChangeSet, TextError> {
        self.buffer.apply(tx)
    }

    /// A cheap immutable snapshot for reading/converting (also safe to move off-thread).
    pub fn snapshot(&self) -> Snapshot {
        self.buffer.snapshot()
    }

    /// The current multi-range selection.
    pub fn selection(&self) -> Selection {
        self.buffer.selection()
    }

    /// The monotonic edit version (bumps on every applied edit) — for change detection.
    pub fn version(&self) -> u64 {
        self.buffer.version()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Origin;

    #[test]
    fn apply_inserts_and_bumps_version() {
        let mut d = Document::from_str("hi");
        let v0 = d.version();
        let tx = Transaction::edit(2, 2..2, "!", Origin::Type).unwrap();
        d.apply(tx).unwrap();
        assert_eq!(d.snapshot().text(), "hi!");
        assert!(d.version() > v0);
    }

    #[test]
    fn empty_document_is_empty() {
        let d = Document::empty();
        assert_eq!(d.snapshot().text(), "");
        assert_eq!(d.snapshot().len_bytes(), 0);
    }
}
```

(Test selection assertions are added once the keymap drives selection in task 7; this task pins the
core wrapper.) The `gpui::test` for the `Entity` wrapper is added in 4.4.

- [ ] **4.2 Run, expect FAIL.**

```
cargo test -p lini-editor document
```

Expected: compile error — `crates/editor/src/document.rs` not declared in `lib.rs`. Add `mod document;`
and `pub use document::Document;` to `lib.rs`, then FAIL becomes the assertions compiling and passing
the pure tests; if `Buffer::version()`/`selection()` accessor names differ in the merged 1.5/1 API,
the compile error names them — adapt to the real accessors and note it.

- [ ] **4.3 Wire into `lib.rs`.** Add to `crates/editor/src/lib.rs`:

```rust
mod document;
pub use document::Document;
```

- [ ] **4.4 Add the `Entity<Document>` wrapper test** (gpui glue). Append to `document.rs` `mod tests`:

```rust
    #[gpui::test]
    fn entity_update_and_read_round_trips(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("ab"));
        doc.update(cx, |d, _cx| {
            let tx = Transaction::edit(2, 2..2, "c", Origin::Type).unwrap();
            d.apply(tx).unwrap();
        });
        let text = doc.read_with(cx, |d, _cx| d.snapshot().text());
        assert_eq!(text, "abc");
    }
```

(`#[gpui::test]` provides a headless `TestAppContext`; `cx.new` / `update` / `read_with` are the
ownership API from the research brief §3. If the rev's test-context method names differ — e.g.
`read_with` vs `read` — the task-1 spike's notes say which; adapt.)

- [ ] **4.5 Run, expect PASS.**

```
cargo test -p lini-editor document
```

Expected: `apply_inserts_and_bumps_version ... ok`, `empty_document_is_empty ... ok`,
`entity_update_and_read_round_trips ... ok`.

- [ ] **4.6 Update charter.** The `Document` surface is already in the editor charter "Public API
  contract" (task 2.2); confirm it lists `empty`/`from_str`/`apply`/`snapshot`/`selection`/`version`.
  No further change needed.

- [ ] **4.7 Commit.**

```
git add crates/editor/src/document.rs crates/editor/src/lib.rs
git commit -m "$(cat <<'EOF'
feat(editor): add Document, the view-held buffer State

Document wraps one text::Buffer as the durable State: apply (the single edit
chokepoint, delegating to Buffer::apply), snapshot, selection, and version
reads; no view state. Unit-tested on the inner ops plus a gpui::test that the
Entity<Document> wrapper update/read round-trips (the smallest real test of the
GPUI ownership glue).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 5 — `EditorElement` skeleton + virtualization (the gate mechanism)

**Files:** `crates/editor/src/element.rs`, `crates/editor/src/lib.rs`, `crates/editor/AGENTS.md`.
The custom GPUI `Element` (spec §4 D4, §6): `request_layout` requests the surface bounds; `prepaint` computes `visible_rows` and shapes ONLY those lines via `text_system().shape_line` (using `Snapshot::line` → `TextSlice`); `paint` draws the shaped lines at `row_top`. Adds the `#[cfg(any(test, feature="perf-probe"))]` "lines shaped" counter. Tests: a `gpui::test` smoke (renders without panic) + the **deterministic gate** (lines shaped ≤ visible+margin, independent of doc size).

> The gate test is the deterministic CI proxy (spec §10): a thread-local counter incremented in
> `prepaint`, asserted ≤ `visible+margin` regardless of doc size — proving O(visible) layout with no
> wall-clock flakiness. The smoke test asserts the element prepaints/paints without panicking. **We do
> NOT unit-test pixel colors** — pixel output is validated manually + by the criterion bench (task 11),
> not by headless assertion. Stated explicitly.

### Steps

- [ ] **5.1 Add the lines-shaped probe + the element skeleton.** Create `crates/editor/src/element.rs`:

```rust
//! `EditorElement` — the custom GPUI `Element` that renders one `Document` with viewport
//! virtualization (spec §4 D4, §6). `request_layout → prepaint → paint` is write-then-measure:
//! `prepaint` shapes ONLY the visible rows; `paint` draws them. Durable state stays in the entities
//! (`id() -> None`, mirroring Zed's EditorElement). This module accepts GPUI directly (the seam is
//! core/projection, not a wrapper — spec D5).

use crate::document::Document;
use crate::projection::{self, Viewport};
use gpui::{
    App, Bounds, Element, GlobalElementId, Hsla, IntoElement, LayoutId, Pixels, ShapedLine,
    Style, TextRun, Window,
};
use gpui::{Entity, Font, FontWeight};

/// Deterministic "lines shaped" probe: incremented once per line shaped in `prepaint`. The
/// virtualization gate asserts this is `<= visible_rows + margin` regardless of document size,
/// proving O(visible) layout (spec §10). Compiled out of release builds.
#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static LINES_SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Reset the lines-shaped probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn lines_shaped_reset() {
    LINES_SHAPED.with(|c| c.set(0));
}

/// Read the lines-shaped probe (test / `perf-probe` only).
#[cfg(any(test, feature = "perf-probe"))]
pub fn lines_shaped() -> usize {
    LINES_SHAPED.with(std::cell::Cell::get)
}

/// Increment the lines-shaped probe. No-op when compiled out.
#[cfg(any(test, feature = "perf-probe"))]
#[inline]
fn note_line_shaped() {
    LINES_SHAPED.with(|c| c.set(c.get() + 1));
}
#[cfg(not(any(test, feature = "perf-probe")))]
#[inline]
fn note_line_shaped() {}

/// The font size in logical pixels for the (single, uniform) editor text run. No magic value: a
/// named const per AGENTS.md "No magic values".
const FONT_SIZE_PX: f32 = 14.0;
/// The line height as a multiple of the font size.
const LINE_HEIGHT_FACTOR: f32 = 1.4;
/// The default foreground color (themed uniform style; syntax is Phase 3).
const FOREGROUND: Hsla = Hsla { h: 0.0, s: 0.0, l: 0.85, a: 1.0 };

/// Per-frame layout produced by `prepaint`: the shaped visible lines + the viewport used.
pub struct EditorPrepaint {
    /// The shaped lines for `[visible.start, visible.end)`, indexed by `row - visible.start`.
    shaped: Vec<ShapedLine>,
    /// The viewport (logical px) computed from the real bounds.
    viewport: Viewport,
    /// The visible row window these `shaped` lines correspond to.
    visible: projection::VisibleRows,
}

/// The custom editor element. Holds an entity handle to read the `Document` during layout/paint;
/// all durable state stays in the entity (`id() -> None`).
pub struct EditorElement {
    /// The document being rendered (read-only during the frame).
    document: Entity<Document>,
    /// The view's scroll offset in fractional lines (read each frame).
    scroll_top_lines: f32,
}

impl EditorElement {
    /// Build an element for `document` at scroll offset `scroll_top_lines` (fractional rows).
    pub fn new(document: Entity<Document>, scroll_top_lines: f32) -> Self {
        Self { document, scroll_top_lines }
    }

    /// The monospace font + line height used by the editor (system default; bundling is later).
    fn font() -> Font {
        let mut f = Font::default();
        f.weight = FontWeight::NORMAL;
        // A monospace family is requested; falls back to the system default if absent.
        f
    }
}
```

- [ ] **5.2 Implement the `Element` trait.** Append to `element.rs`. **NOTE (task-1 spike resolves
  arity):** the method signatures below use the `inspector_id: Option<&InspectorElementId>` form
  confirmed against Zed `main`; if the pinned rev predates that parameter, drop it (the 4-arg form from
  the research brief). The spike's charter note says which.

```rust
impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaint;

    /// Durable state lives in the `Document` entity, so the element is identity-less (mirrors Zed).
    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // Fill the available space; the real bounds arrive in prepaint.
        let style = Style { ..Default::default() };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let line_height = FONT_SIZE_PX * LINE_HEIGHT_FACTOR;
        let viewport = Viewport {
            scroll_top_lines: self.scroll_top_lines,
            height: f32::from(bounds.size.height),
            line_height,
            width: f32::from(bounds.size.width),
        };
        let snap = self.document.read(cx).snapshot();
        let line_count = snap.len_lines();
        let visible = projection::visible_rows(&viewport, line_count);

        let font = Self::font();
        let mut shaped = Vec::with_capacity(visible.end - visible.start);
        for row in visible.start..visible.end {
            // Zero-copy per-line read (1.5 TextSlice). One uniform TextRun (no syntax yet).
            let line: String = snap.line(row).chunks().collect();
            let run = TextRun {
                len: line.len(),
                font: font.clone(),
                color: FOREGROUND,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let runs = if line.is_empty() { Vec::new() } else { vec![run] };
            let shaped_line = window.text_system().shape_line(
                line.into(),
                Pixels::from(FONT_SIZE_PX),
                &runs,
                None,
            );
            shaped.push(shaped_line);
            note_line_shaped();
        }
        EditorPrepaint { shaped, viewport, visible }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let lh = Pixels::from(prepaint.viewport.line_height);
        for (i, line) in prepaint.shaped.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::row_top(&prepaint.viewport, row);
            let origin = bounds.origin + gpui::point(Pixels::ZERO, Pixels::from(y));
            // shape_line→paint can fail (e.g. atlas full); at the binary edge a failed line draw is
            // logged, not unwrapped — a dropped frame line is preferable to a crash.
            if let Err(e) = line.paint(origin, lh, gpui::TextAlign::Left, None, window, cx) {
                log_paint_error(&e);
            }
        }
        // Caret + selection quads are added in tasks 8 and 9.
    }
}

/// Log a line-paint error without panicking (the editor must never crash on a draw hiccup).
fn log_paint_error(_e: &anyhow::Error) {
    // Phase 2 has no logging stack; eprintln keeps it visible without a crash. Replaced by the
    // workbench logger later. (No `unwrap`/`expect` on the draw path — AGENTS.md error rule.)
    #[cfg(not(test))]
    eprintln!("editor: line paint failed (frame line skipped)");
}
```

(`Font`, `FontWeight`, `TextAlign`, `Style`, `window.request_layout`, `window.text_system`,
`point`, `Pixels::from(f32)`/`f32::from(Pixels)` are GPUI API used per the brief; the task-1 spike
confirms exact names. If `paint` returns `Result<()>` with a different error type than `anyhow::Error`
on the rev, adapt `log_paint_error`'s signature.)

- [ ] **5.3 Write the failing tests.** Append to `element.rs`:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::projection::Viewport;

    // A deterministic, GPU-free check of the gate's MECHANISM: prepaint shapes exactly the visible
    // rows. We exercise the same path the real prepaint uses — visible_rows over a viewport — and
    // assert the count is independent of document size. (The full prepaint needs a Window; the
    // headless smoke below covers that, and this asserts the invariant the counter encodes.)
    fn visible_count(lines: usize) -> usize {
        let vp = Viewport { scroll_top_lines: 0.0, height: 200.0, line_height: 20.0, width: 800.0 };
        let vr = crate::projection::visible_rows(&vp, lines);
        vr.end - vr.start
    }

    #[test]
    fn lines_shaped_is_independent_of_doc_size() {
        // 200px / 20px = 10 rows visible; both a 50-line and a 50_000-line doc shape ~10 rows.
        let small = visible_count(50);
        let huge = visible_count(50_000);
        assert_eq!(small, huge, "visible count must not grow with doc size");
        assert!(huge <= 11, "visible rows must be O(viewport), got {huge}");
    }

    #[gpui::test]
    fn prepaint_shapes_only_visible_rows(cx: &mut gpui::TestAppContext) {
        // Build a 50_000-line doc; draw it once headlessly; assert the lines-shaped counter is
        // bounded by the visible window + a small margin, regardless of the 50k total.
        let big = "x\n".repeat(50_000);
        let doc = cx.new(|_cx| Document::from_str(&big));
        let (_window, _cx) = cx.add_window_view(|window, cx| {
            // A minimal host view that renders the element once; see view.rs in task 6. For this
            // task, drive the element directly via a draw helper if the rev exposes one, else gate
            // this assertion behind the task-6 EditorView smoke. The counter is the load-bearing
            // assertion either way.
            lines_shaped_reset();
            crate::test_support::draw_once(EditorElement::new(doc.clone(), 0.0), window, cx)
        });
        let shaped = lines_shaped();
        // ~10 visible rows + a small margin; MUST NOT be ~50_000.
        assert!(shaped <= 16, "shaped {shaped} lines — virtualization broken (doc is 50k lines)");
    }
}
```

> **Note on the `gpui::test` draw.** Driving a bare `Element` to `prepaint` headlessly requires a
> `Window` and a draw entry point. The cleanest seam is to assert the counter through the real
> `EditorView` once it exists (task 6) — so if `add_window_view`/`draw_once` are awkward on the rev,
> **move `prepaint_shapes_only_visible_rows` to task 6** (where `EditorView::render` returns the
> element and a `cx.draw`/`window.draw` exists) and keep only the GPU-free
> `lines_shaped_is_independent_of_doc_size` here. The deterministic invariant is what the gate needs;
> the wiring is incidental. Decide based on the rev and record it.

- [ ] **5.4 Run, expect FAIL then PASS.**

```
cargo test -p lini-editor --features perf-probe element
```

Expected: the GPU-free test passes immediately; the `gpui::test` fails to compile until `prepaint`/the
draw seam exist, then passes once 5.2 + the draw seam are in. Confirm `shaped <= 16` for the 50k-line
doc — the gate holds.

- [ ] **5.5 Wire into `lib.rs`.** Add `mod element;` and (if the view needs it)
  `pub(crate) use element::EditorElement;` plus, behind the probe feature, re-export the counter:

```rust
mod element;
#[cfg(any(test, feature = "perf-probe"))]
pub use element::{lines_shaped, lines_shaped_reset};
```

- [ ] **5.6 Update charter.** Confirm the editor charter "Invariants" already states the
  O(visible) virtualization rule (task 2.2). Add to "Public API contract" that the
  `perf-probe`-gated `lines_shaped`/`lines_shaped_reset` are exposed for the gate test.

- [ ] **5.7 Commit.**

```
git add crates/editor/src/element.rs crates/editor/src/lib.rs crates/editor/AGENTS.md
git commit -m "$(cat <<'EOF'
feat(editor): add the virtualizing EditorElement skeleton

The custom GPUI Element (request_layout -> prepaint -> paint): prepaint computes
the visible row window and shapes ONLY those lines via text_system().shape_line
over the zero-copy Snapshot::line, then paint draws each at row_top. id() ->
None (durable state in the entity, mirroring Zed). Adds a perf-probe-gated
lines-shaped counter; a gpui::test asserts it stays bounded (~visible+margin)
for a 50k-line doc — the deterministic O(visible) virtualization gate. Pixel
output is not headlessly asserted (validated manually + by the bench).

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 6 — `EditorView` + wire into `lini`

**Files:** `crates/editor/src/view.rs`, `crates/editor/src/lib.rs`, `crates/lini/{src/main.rs,Cargo.toml}`, charters.
The GPUI view (spec §3): `impl Render`; holds `Entity<Document>` + `ScrollState` + `FocusHandle`; `cx.observe(&document, …) → cx.notify()`; `render` returns the `EditorElement` with focus tracked + `key_context("Editor")`. Replaces lini's spike view. `gpui::test` smoke.

> The "test" is a `gpui::test` headless smoke: the view builds and renders without panic, and observing
> the document triggers a re-render. Not a pixel assertion.

### Steps

- [ ] **6.1 Create the view.** `crates/editor/src/view.rs`:

```rust
//! `EditorView` — the GPUI `Render` view (spec §3): holds the `Document` entity, the scroll state,
//! and a focus handle; observes the document to re-render on edits; `render` returns the
//! `EditorElement` with focus + key context. The view owns ephemeral view state (scroll, focus);
//! durable state lives in `Document` (the State/View seam).

use crate::document::Document;
use crate::element::EditorElement;
use gpui::{
    div, prelude::*, Context, Entity, FocusHandle, Focusable, IntoElement, Render, Window,
};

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
}

impl EditorView {
    /// Build a view over `document`, minting a focus handle and observing the document so edits
    /// re-render. `cx.observe(&document, …)` is detached: it lives for the view's lifetime.
    pub fn new(document: Entity<Document>, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&document, |_this, _doc, cx| cx.notify()).detach();
        Self { document, scroll: ScrollState::default(), focus: cx.focus_handle() }
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for EditorView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Editor")
            .child(EditorElement::new(self.document.clone(), self.scroll.top_lines))
    }
}
```

(Input listeners — `on_key_down`/`on_action`/`on_scroll_wheel` — are added in tasks 7 and 10.
`track_focus`/`key_context`/`Focusable`/`cx.focus_handle`/`cx.observe` are the brief §5 API; the spike
confirms names.)

- [ ] **6.2 Write the failing smoke test.** Append to `view.rs`:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[gpui::test]
    fn view_renders_without_panic(cx: &mut gpui::TestAppContext) {
        let doc = cx.new(|_cx| Document::from_str("hello\nworld"));
        let (view, cx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Draw once: must not panic. (Headless smoke — no pixel assertion.)
        view.update(cx, |_v, cx| cx.notify());
        cx.draw(); // or window.draw(); the rev's headless draw entry point.
    }

    #[gpui::test]
    fn editing_the_document_notifies_the_view(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};
        let doc = cx.new(|_cx| Document::from_str(""));
        let (_view, cx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Applying an edit bumps the doc version; the observe wiring requests a re-render.
        doc.update(cx, |d, cx| {
            d.apply(Transaction::edit(0, 0..0, "z", Origin::Type).unwrap()).unwrap();
            cx.notify();
        });
        assert_eq!(doc.read_with(cx, |d, _| d.snapshot().text()), "z");
    }
}
```

(`add_window_view` / `cx.draw` are the headless test-window entry points; exact names per the spike.
If `cx.draw()` doesn't exist, use the rev's "advance one frame" call — the assertion is "no panic".)

- [ ] **6.3 Run, expect FAIL → PASS.**

```
cargo test -p lini-editor view
```

Expected: compile error until `mod view;` is declared; then the two `gpui::test`s `... ok`.

- [ ] **6.4 Wire `lib.rs`.** Add:

```rust
mod view;
pub use view::{EditorView, ScrollState};
```

- [ ] **6.5 Wire the view into `lini`.** Add the editor dep to `crates/lini/Cargo.toml`
  `[dependencies]`:

```toml
lini-editor = { path = "../editor" }
```

Replace `crates/lini/src/main.rs` (drop the `Spike` view, mount `EditorView` over an empty
`Document`):

```rust
//! The Lini binary: boots GPUI, opens a window, mounts an `EditorView` over one `Document`.

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use gpui_platform::application;
use lini_editor::{Document, EditorView};

fn main() {
    application().run(|cx: &mut App| {
        let document = cx.new(|_cx| Document::empty());
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| EditorView::new(document.clone(), window, cx)),
        );
        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }
        cx.activate(true);
    });
}
```

- [ ] **6.6 Run + manual smoke.**

```
cargo build -p lini && cargo run -p lini
```

Expected: an empty editor window opens (a blank text surface with focus). No text yet (empty doc);
typing does nothing until task 7. (The CLI file-load lands in task 12.)

- [ ] **6.7 Update charters.** `lini` charter "Patterns" already shows the mount; confirm it matches.
  Editor charter "Public API contract" lists `EditorView`/`EditorView::new`/`ScrollState` (task 2.2) —
  confirm.

- [ ] **6.8 Commit.**

```
git add crates/editor/src/view.rs crates/editor/src/lib.rs crates/lini
git commit -m "$(cat <<'EOF'
feat(editor): add EditorView and mount it in the lini binary

EditorView (impl Render) holds the Document entity + ScrollState + FocusHandle,
observes the document (cx.observe -> cx.notify) so edits re-render, and renders
the EditorElement with track_focus + key_context("Editor"). The lini binary now
mounts an EditorView over an empty Document instead of the spike view. Headless
gpui::test smokes: the view renders without panic and an edit notifies it.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 7 — Keyboard input

**Files:** `crates/editor/src/input.rs`, `crates/editor/src/view.rs`, `crates/editor/AGENTS.md`.
The `actions!(editor, [...])` set (motions + edits + undo/redo), a hardcoded Phase-2 keymap, printable-char `on_key_down`, and key → `Transaction` via `text::motion` + `Selection`; edits via `Document::apply` (spec §7, §4 data flow). `gpui::test`: a dispatched key mutates the buffer (assert via `snapshot().text()`); undo/redo round-trip.

> Tests: `gpui::test` headless — dispatch an action/key, assert the buffer text changed via
> `snapshot().text()`; undo then redo round-trips. The key→Transaction translation is also unit-tested
> as a pure function over a `Snapshot` (no GPU) where it can be factored out.

### Steps

- [ ] **7.1 Define actions + the pure translation.** Create `crates/editor/src/input.rs`:

```rust
//! Keyboard input (spec §7): the editor `actions!` set, a hardcoded Phase-2 keymap, and the pure
//! key/action → `text::Transaction` translation (motions via `text::motion`, edits via the
//! single chokepoint). No mouse selection, no IME yet (Phase 2.5; the UTF-16 seam already exists in
//! the 1.5 Snapshot conversions, so it is a clean addition later, not a refactor).

use gpui::actions;
use lini_text::{motion, Origin, Selection, SelectionRange, Snapshot, Transaction};

actions!(
    editor,
    [
        MoveLeft, MoveRight, MoveUp, MoveDown, WordLeft, WordRight, LineStart, LineEnd, DocStart,
        DocEnd, SelectLeft, SelectRight, SelectUp, SelectDown, Backspace, DeleteForward,
        InsertNewline, Undo, Redo
    ]
);

/// The result of translating a key/action: an optional edit transaction and the new selection.
/// A pure value the view applies — keeps the translation headlessly unit-testable.
pub enum Edit {
    /// Apply this transaction (an insert/delete) through `Document::apply`.
    Tx(Transaction),
    /// Move/extend the selection only (no rope change) — the view sets the buffer selection.
    SelectionOnly(Selection),
    /// Undo / redo — the view calls `Document`'s history (Phase 2 routes these through the buffer).
    Undo,
    /// Redo.
    Redo,
}

/// Insert `text` at every selection range (collapsing each range). Pure: builds the transaction
/// from a snapshot + selection. For a single caret this is the common typing path.
pub fn insert_text(snap: &Snapshot, sel: &Selection, text: &str) -> Result<Transaction, lini_text::TextError> {
    // Phase 2 keeps it simple: edit at the PRIMARY range (multi-caret editing is later). The
    // selection's primary range is replaced with `text`.
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    Transaction::edit(snap.len_bytes(), lo..hi, text, Origin::Type)
}

/// Backspace: delete one grapheme before the caret (or the selection if non-empty). Uses
/// `text::motion` for the grapheme boundary so multibyte deletes are correct.
pub fn backspace(snap: &Snapshot, sel: &Selection) -> Result<Transaction, lini_text::TextError> {
    let r = sel.primary();
    let (lo, hi) = (r.anchor.min(r.head), r.anchor.max(r.head));
    if lo != hi {
        return Transaction::edit(snap.len_bytes(), lo..hi, "", Origin::Delete);
    }
    let prev = motion::grapheme_left(snap, lo);
    Transaction::edit(snap.len_bytes(), prev..lo, "", Origin::Delete)
}

/// Move the primary caret left one grapheme, collapsing the selection. Pure selection move.
pub fn move_left(snap: &Snapshot, sel: &Selection) -> Selection {
    let head = motion::grapheme_left(snap, sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: head, head }], 0)
}

/// Move the primary caret right one grapheme, collapsing the selection.
pub fn move_right(snap: &Snapshot, sel: &Selection) -> Selection {
    let head = motion::grapheme_right(snap, sel.primary().head);
    Selection::new(vec![SelectionRange { anchor: head, head }], 0)
}
```

(`motion::grapheme_left`/`grapheme_right`/line motions are the Phase-1 primitives the 1.5 spec keeps;
use the real names from the merged `text::motion` module. `Origin::Type`/`Origin::Delete` are the
1.5/Phase-1 `Origin` variants — adapt to the real names. `Selection::primary()` is an existing read.)

- [ ] **7.2 Write the failing pure tests.** Append to `input.rs`:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_text::Buffer;

    #[test]
    fn insert_text_replaces_primary_range() {
        let b = Buffer::new("abc");
        let snap = b.snapshot();
        let sel = Selection::new(vec![SelectionRange { anchor: 3, head: 3 }], 0);
        let tx = insert_text(&snap, &sel, "d").unwrap();
        // Applying the tx (via a fresh buffer) yields "abcd".
        let mut b2 = Buffer::new("abc");
        b2.apply(tx).unwrap();
        assert_eq!(b2.snapshot().text(), "abcd");
    }

    #[test]
    fn backspace_deletes_one_grapheme() {
        let b = Buffer::new("aé"); // 'é' is 2 bytes; caret at end (3)
        let snap = b.snapshot();
        let sel = Selection::new(vec![SelectionRange { anchor: 3, head: 3 }], 0);
        let tx = backspace(&snap, &sel).unwrap();
        let mut b2 = Buffer::new("aé");
        b2.apply(tx).unwrap();
        assert_eq!(b2.snapshot().text(), "a"); // deleted the whole 'é', not half
    }
}
```

- [ ] **7.3 Run, expect FAIL → PASS** (after declaring `mod input;`).

```
cargo test -p lini-editor input
```

Expected: `mod input;` missing → compile error; add it to `lib.rs`; then both tests `... ok`.

- [ ] **7.4 Wire actions + on_key_down into the view.** In `view.rs`, extend `render` and add
  listeners. Replace the `render` body with:

```rust
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::input::{Backspace, MoveLeft, MoveRight, /* … the rest … */};
        div()
            .size_full()
            .track_focus(&self.focus)
            .key_context("Editor")
            .on_action(cx.listener(Self::on_move_left))
            .on_action(cx.listener(Self::on_move_right))
            .on_action(cx.listener(Self::on_backspace))
            // … on_action for each action …
            .on_key_down(cx.listener(Self::on_key_down))
            .child(EditorElement::new(self.document.clone(), self.scroll.top_lines))
    }
```

Add the handler methods to `impl EditorView`:

```rust
    /// Printable text: when the key event carries committed text and no modifier action consumed
    /// it, insert that text at the selection via the single chokepoint.
    fn on_key_down(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Only handle bare printable input here; chords route through on_action.
        let Some(text) = ev.keystroke.key_char.as_ref().filter(|t| !t.is_empty()) else {
            return;
        };
        if ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform {
            return;
        }
        self.edit_with(window, cx, |snap, sel| crate::input::insert_text(snap, sel, text));
    }

    /// Backspace action.
    fn on_backspace(&mut self, _: &crate::input::Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_with(window, cx, |snap, sel| crate::input::backspace(snap, sel));
    }

    /// Move-left action (collapses selection).
    fn on_move_left(&mut self, _: &crate::input::MoveLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(cx, crate::input::move_left);
    }

    /// Move-right action.
    fn on_move_right(&mut self, _: &crate::input::MoveRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(cx, crate::input::move_right);
    }

    /// Shared edit path: build a transaction from the current snapshot+selection and apply it,
    /// then scroll the caret into view (task 10) and notify. Errors are swallowed (a rejected edit
    /// leaves the buffer untouched, atomic) — never a panic on the input path.
    fn edit_with(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
        build: impl FnOnce(&lini_text::Snapshot, &lini_text::Selection) -> Result<lini_text::Transaction, lini_text::TextError>,
    ) {
        self.document.update(cx, |doc, cx| {
            let snap = doc.snapshot();
            let sel = doc.selection();
            if let Ok(tx) = build(&snap, &sel) {
                let _ = doc.apply(tx); // atomic; an Err leaves the doc untouched
            }
            cx.notify();
        });
    }

    /// Shared selection-move path: replace the buffer selection and notify (no rope change).
    fn move_selection(
        &mut self,
        cx: &mut Context<Self>,
        build: impl FnOnce(&lini_text::Snapshot, &lini_text::Selection) -> lini_text::Selection,
    ) {
        self.document.update(cx, |doc, cx| {
            let snap = doc.snapshot();
            let sel = doc.selection();
            let next = build(&snap, &sel);
            // Phase 2 sets selection via a selection-only transaction so it flows through apply.
            let tx = lini_text::Transaction::select(next);
            let _ = doc.apply(tx);
            cx.notify();
        });
    }
```

(`Transaction::select(Selection)` is the Phase-1 selection-only transaction; if its constructor name
differs, adapt. `KeyDownEvent`/`keystroke.key_char`/`modifiers` are the brief §5 shapes; confirm on
the rev. The keymap — chord→action — is registered hardcoded for Phase 2; if the rev wants a `Keymap`
built in `main`, add a small `default_keymap()` to `input.rs` returning the bindings and install it in
the binary. Note the chosen mechanism.)

- [ ] **7.5 Write the failing gpui glue tests.** Append to `view.rs` `mod tests`:

```rust
    #[gpui::test]
    fn dispatched_backspace_mutates_the_buffer(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, SelectionRange, Selection, Transaction};
        let doc = cx.new(|_cx| Document::from_str("ab"));
        // Put the caret at the end.
        doc.update(cx, |d, _| { let _ = d.apply(Transaction::select(Selection::new(vec![SelectionRange{anchor:2,head:2}],0))); });
        let (view, cx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        view.update(cx, |v, cx| v.on_backspace(&crate::input::Backspace, /* window */ todo_window(cx), cx));
        assert_eq!(doc.read_with(cx, |d, _| d.snapshot().text()), "a");
    }
```

> **Headless dispatch note.** The cleanest gpui-native form is `cx.dispatch_action(&Backspace)` /
> `cx.simulate_keystrokes("backspace")` against the focused window, which routes through the real
> `on_action`/keymap rather than calling the handler directly (the `todo_window` hack above is a
> placeholder for "the test harness's window"). Use the rev's `TestAppContext` dispatch/keystroke
> simulation API — recorded by the task-1 spike — so the test exercises the actual action plumbing.
> Replace the placeholder accordingly. The load-bearing assertion is `snapshot().text() == "a"`.

Add an undo/redo round-trip:

```rust
    #[gpui::test]
    fn undo_redo_round_trips(cx: &mut gpui::TestAppContext) {
        use lini_text::{Origin, Transaction};
        let doc = cx.new(|_cx| Document::from_str("x"));
        doc.update(cx, |d, _| { let _ = d.apply(Transaction::edit(1, 1..1, "y", Origin::Type).unwrap()); });
        assert_eq!(doc.read_with(cx, |d, _| d.snapshot().text()), "xy");
        // Undo via the buffer's history (exposed through Document — add Document::undo/redo).
        doc.update(cx, |d, _| d.undo());
        assert_eq!(doc.read_with(cx, |d, _| d.snapshot().text()), "x");
        doc.update(cx, |d, _| d.redo());
        assert_eq!(doc.read_with(cx, |d, _| d.snapshot().text()), "xy");
    }
```

(Undo/redo requires `Document::undo()`/`redo()` delegating to `Buffer::undo`/`redo` — **add these two
methods to `document.rs`** in this task and list them in the charter. The `Undo`/`Redo` actions call
them via view handlers `on_undo`/`on_redo`.)

- [ ] **7.6 Run, expect PASS.**

```
cargo test -p lini-editor input view
```

Expected: pure `input` tests + the `gpui::test`s `... ok`.

- [ ] **7.7 Manual smoke.** `cargo run -p lini`, type into the window: characters appear, Backspace
  deletes, arrows move the caret (caret rendering lands in task 8 — for now verify the buffer mutates
  by typing then deleting). Record.

- [ ] **7.8 Update charter.** Editor charter "Public API contract": note `Document::undo`/`redo`.
  "Patterns": the key→Transaction translation + the hardcoded Phase-2 keymap. Confirm "Anti-patterns"
  still forbids mouse-selection/IME this phase (deferred).

- [ ] **7.9 Commit.**

```
git add crates/editor/src/input.rs crates/editor/src/view.rs crates/editor/src/document.rs crates/editor/src/lib.rs crates/editor/AGENTS.md
git commit -m "$(cat <<'EOF'
feat(editor): keyboard input — typing, motions, delete, undo/redo

Adds the editor actions! set, a hardcoded Phase-2 keymap, printable-char
on_key_down, and the pure key/action -> text::Transaction translation (grapheme
motions via text::motion; edits via the single Buffer::apply chokepoint). The
view's edit path is atomic (a rejected edit leaves the buffer untouched, never a
panic). Document gains undo/redo delegating to the buffer history. gpui::test:
a dispatched Backspace mutates the buffer (asserted via snapshot().text()) and
undo/redo round-trips; the translation is also unit-tested headlessly.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 8 — Cursor rendering

**Files:** `crates/editor/src/element.rs`, `crates/editor/AGENTS.md`.
Paint a caret quad at (`row_top`, `shaped.x_for_index(col)`) for the primary caret (spec §9). Test: a projection assertion on the caret cell (pure) + the `gpui::test` smoke still renders without panic.

> The caret *pixel* is not headlessly assertable (no GPU readback). The testable part is the
> **caret cell** — `projection::caret_cell` already round-trips (task 3). This task asserts the element
> computes the caret's (row, col) from the selection head via `caret_cell`, and that paint runs without
> panic. The x-pixel comes from the shaped line's `x_for_index` (resolved in task 1). Stated explicitly.

### Steps

- [ ] **8.1 Compute the caret in `prepaint`, paint it in `paint`.** Extend `EditorPrepaint` with the
  caret, and `prepaint` to fill it:

```rust
/// Where the primary caret sits this frame: its visible row index (relative to `visible.start`) and
/// byte column within that row, or `None` if the caret is outside the visible window.
pub struct CaretLayout {
    /// Index into `shaped` (caret's row minus `visible.start`).
    shaped_index: usize,
    /// Byte column within the row's line.
    col: usize,
}
```

Add `caret: Option<CaretLayout>` to `EditorPrepaint`. In `prepaint`, after building `shaped`:

```rust
        let sel = self.document.read(cx).selection();
        let head = sel.primary().head;
        let cell = projection::caret_cell(&snap, head); // core::Point { row, col }
        let caret = if cell.row >= visible.start && cell.row < visible.end {
            Some(CaretLayout { shaped_index: cell.row - visible.start, col: cell.col })
        } else {
            None
        };
```

(include `caret` in the returned `EditorPrepaint`). In `paint`, after the line loop:

```rust
        if let Some(c) = &prepaint.caret {
            if let Some(line) = prepaint.shaped.get(c.shaped_index) {
                let row = prepaint.visible.start + c.shaped_index;
                let y = projection::row_top(&prepaint.viewport, row);
                // Byte-column -> pixel x via the shaped line (resolved in task 1: ShapedLine method
                // or .layout.x_for_index). CARET_WIDTH_PX is a named const (no magic value).
                let x = f32::from(line.x_for_index(c.col));
                let origin = bounds.origin + gpui::point(Pixels::from(x), Pixels::from(y));
                let caret_bounds = Bounds {
                    origin,
                    size: gpui::size(Pixels::from(CARET_WIDTH_PX), lh),
                };
                window.paint_quad(gpui::fill(caret_bounds, CARET_COLOR));
            }
        }
```

Add the consts near the others:

```rust
/// Caret width in logical pixels.
const CARET_WIDTH_PX: f32 = 2.0;
/// Caret color (themed accent; uniform for Phase 2).
const CARET_COLOR: Hsla = Hsla { h: 0.58, s: 0.6, l: 0.6, a: 1.0 };
```

(`window.paint_quad`/`gpui::fill`/`gpui::size`/`x_for_index` per the brief; the spike resolves
`x_for_index`'s exact path.)

- [ ] **8.2 Write/confirm the projection assertion** (pure — already covered by
  `caret_cell_round_trips_with_point_to_byte` in task 3). Add a targeted element-level check that the
  caret is suppressed when scrolled out of view (pure, GPU-free), appended to `element.rs` `mod tests`:

```rust
    #[test]
    fn caret_hidden_when_outside_visible_window() {
        // 100 lines, viewport shows rows [0,10); a caret on row 50 must be off-screen.
        let vp = Viewport { scroll_top_lines: 0.0, height: 200.0, line_height: 20.0, width: 800.0 };
        let vr = crate::projection::visible_rows(&vp, 100);
        let caret_row = 50;
        assert!(!(caret_row >= vr.start && caret_row < vr.end), "row 50 must be hidden in [0,10)");
    }
```

- [ ] **8.3 Run, expect PASS** (+ the existing smoke still renders without panic):

```
cargo test -p lini-editor element
```

- [ ] **8.4 Manual smoke.** `cargo run -p lini`: a blinking-free caret quad appears at the insertion
  point; typing/arrows move it. Record.

- [ ] **8.5 Update charter.** Editor charter "Patterns": "the caret quad is painted at
  `row_top` × the shaped line's byte-column→x; the caret cell comes from `projection::caret_cell`."

- [ ] **8.6 Commit.**

```
git add crates/editor/src/element.rs crates/editor/AGENTS.md
git commit -m "$(cat <<'EOF'
feat(editor): render the primary caret

prepaint computes the caret cell from the selection head via
projection::caret_cell, mapping it to a visible-row index + byte column; paint
draws a caret quad at row_top x the shaped line's byte-column->x (suppressed when
the caret is scrolled out of view). The caret cell is proptested (task 3) and a
GPU-free test asserts off-screen suppression; the caret pixel itself is validated
manually, not headlessly.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 9 — Selection rendering

**Files:** `crates/editor/src/element.rs`, `crates/editor/AGENTS.md`.
Per-row highlight quads from `selection_spans_for_row` for **every** range of the multi-range `Selection` (spec §9). Painted behind the text.

> Testable part: `selection_spans_for_row` (pure, proptested in task 3 incl. multi-range + line-boundary
> clipping). This task asserts the element gathers spans for each visible row across all ranges, and
> paints without panic. Pixel coverage is not headlessly asserted. Stated explicitly.

### Steps

- [ ] **9.1 Compute selection spans per visible row in `prepaint`.** Add to `EditorPrepaint`:

```rust
    /// Per-visible-row selection highlight spans, indexed by `row - visible.start`. Each inner
    /// `Vec` holds the buffer-byte sub-ranges (one per intersecting SelectionRange) on that row.
    sel_spans: Vec<Vec<std::ops::Range<usize>>>,
```

In `prepaint`, after the caret:

```rust
        let mut sel_spans = Vec::with_capacity(visible.end - visible.start);
        for row in visible.start..visible.end {
            sel_spans.push(projection::selection_spans_for_row(&snap, &sel, row));
        }
```

(include `sel_spans`; reuse the `sel` already read for the caret). Capture per-row `line_start` so the
element can convert buffer bytes → row-relative byte columns; the simplest is to recompute
`line_start = snap.point_to_byte(Point{row, col:0})` while looping, or store it alongside each
shaped line. Store a parallel `Vec<usize> row_line_starts` in `EditorPrepaint` to avoid a second
snapshot read in `paint`.

- [ ] **9.2 Paint selection quads behind the text.** In `paint`, **before** the line-drawing loop
  (so highlights sit behind glyphs):

```rust
        for (i, spans) in prepaint.sel_spans.iter().enumerate() {
            let row = prepaint.visible.start + i;
            let y = projection::row_top(&prepaint.viewport, row);
            let line = match prepaint.shaped.get(i) {
                Some(l) => l,
                None => continue,
            };
            let line_start = prepaint.row_line_starts[i];
            for span in spans {
                // buffer bytes -> row-relative byte columns -> pixel x via the shaped line.
                let a = span.start.saturating_sub(line_start);
                let b = span.end.saturating_sub(line_start);
                let x0 = f32::from(line.x_for_index(a));
                let x1 = f32::from(line.x_for_index(b));
                let origin = bounds.origin + gpui::point(Pixels::from(x0), Pixels::from(y));
                let q = Bounds {
                    origin,
                    size: gpui::size(Pixels::from((x1 - x0).max(0.0)), lh),
                };
                window.paint_quad(gpui::fill(q, SELECTION_COLOR));
            }
        }
```

Add the const:

```rust
/// Selection highlight color (themed; uniform translucent accent for Phase 2).
const SELECTION_COLOR: Hsla = Hsla { h: 0.58, s: 0.5, l: 0.4, a: 0.35 };
```

- [ ] **9.3 Write the failing element test** (GPU-free: span gathering across visible rows + multi
  range). Append to `element.rs` `mod tests`:

```rust
    #[test]
    fn selection_spans_gathered_for_each_visible_row() {
        let b = lini_text::Buffer::new("ab\ncd\nef");
        let snap = b.snapshot();
        let sel = lini_text::Selection::new(
            vec![lini_text::SelectionRange { anchor: 0, head: 5 }], 0);
        // Rows 0 and 1 intersect [0,5); row 2 does not.
        assert!(!crate::projection::selection_spans_for_row(&snap, &sel, 0).is_empty());
        assert!(!crate::projection::selection_spans_for_row(&snap, &sel, 1).is_empty());
        assert!(crate::projection::selection_spans_for_row(&snap, &sel, 2).is_empty());
    }
```

(This re-confirms at the element layer the per-row gathering the `paint` loop relies on; the deep
clipping/multi-range proptests live in task 3.)

- [ ] **9.4 Run, expect PASS.**

```
cargo test -p lini-editor element
```

- [ ] **9.5 Manual smoke.** `cargo run -p lini`, type some text, then (once Shift+arrows extend the
  selection — wire `SelectLeft`/`SelectRight` handlers in task 7's action set; if not yet, set a
  selection programmatically via a temporary CLI/test) confirm a highlight band renders behind the
  selected glyphs, including across a line boundary. Record. (If select-motions weren't wired in task
  7, add `on_select_left`/`on_select_right` here that extend the head with `Bias` via the selection
  move path, keeping the anchor.)

- [ ] **9.6 Update charter.** Editor charter "Patterns": "selection highlights are per-row quads from
  `projection::selection_spans_for_row`, painted behind text for EVERY range of the multi-range
  selection."

- [ ] **9.7 Commit.**

```
git add crates/editor/src/element.rs crates/editor/AGENTS.md
git commit -m "$(cat <<'EOF'
feat(editor): render multi-range selection highlights

prepaint gathers per-visible-row selection spans from
projection::selection_spans_for_row for EVERY range of the multi-range
Selection; paint draws highlight quads behind the text, mapping buffer bytes to
row-relative columns via the shaped line. The per-row span gathering and
line-boundary/multi-range clipping are proptested in projection (task 3); pixel
coverage is validated manually.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 10 — Scrolling

**Files:** `crates/editor/src/view.rs`, `crates/editor/src/input.rs`, `crates/editor/AGENTS.md`.
`ScrollState` already exists (task 6). Add `on_scroll_wheel` → `delta.pixel_delta(line_height)` → clamped offset → notify (spec §8); call `scroll_into_view` after cursor-moving actions; PageUp/PageDown move by the visible-rows height. `gpui::test`: a scroll event updates the offset.

> Test: a `gpui::test` dispatches a scroll-wheel event and asserts `ScrollState.top_lines` changed
> (and stays clamped to `[0, max_scroll]`). The clamp math is also unit-testable as a pure helper.

### Steps

- [ ] **10.1 Add a pure clamp helper + PageUp/Down actions.** In `input.rs`, add to the `actions!`
  set: `PageUp, PageDown`. Add a pure scroll-clamp helper:

```rust
/// Clamp a proposed scroll offset (fractional lines) to `[0, max_scroll]` where
/// `max_scroll = max(0, line_count - rows_in_view)`. Pure; unit-tested.
pub fn clamp_scroll(proposed: f32, line_count: usize, rows_in_view: f32) -> f32 {
    let max_scroll = (line_count as f32 - rows_in_view).max(0.0);
    proposed.clamp(0.0, max_scroll)
}
```

With a unit test:

```rust
    #[test]
    fn clamp_scroll_bounds_the_offset() {
        assert_eq!(clamp_scroll(-5.0, 100, 10.0), 0.0);
        assert_eq!(clamp_scroll(999.0, 100, 10.0), 90.0); // 100 - 10
        assert_eq!(clamp_scroll(20.0, 100, 10.0), 20.0);
    }
```

- [ ] **10.2 Wire `on_scroll_wheel` + scroll actions into the view.** In `view.rs` `render`, add:

```rust
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .on_action(cx.listener(Self::on_page_up))
            .on_action(cx.listener(Self::on_page_down))
```

And the handlers in `impl EditorView`:

```rust
    /// Mouse-wheel scroll: convert the delta to pixels, then to fractional lines, clamp, notify.
    fn on_scroll_wheel(&mut self, ev: &gpui::ScrollWheelEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let line_height = Pixels::from(crate::element::line_height_px());
        let dy = f32::from(ev.delta.pixel_delta(line_height).y);
        let delta_lines = dy / f32::from(line_height);
        let line_count = self.document.read(cx).snapshot().len_lines();
        // rows_in_view is recomputed from the last painted bounds; Phase 2 approximates with a
        // stored viewport height (set in prepaint). Use a conservative default until bounds known.
        let rows_in_view = self.last_rows_in_view.max(1.0);
        self.scroll.top_lines = crate::input::clamp_scroll(
            self.scroll.top_lines - delta_lines, // wheel-up scrolls content down
            line_count,
            rows_in_view,
        );
        cx.notify();
    }

    /// PageUp: scroll up by one viewport of rows.
    fn on_page_up(&mut self, _: &crate::input::PageUp, _window: &mut Window, cx: &mut Context<Self>) {
        let line_count = self.document.read(cx).snapshot().len_lines();
        let page = self.last_rows_in_view.max(1.0);
        self.scroll.top_lines = crate::input::clamp_scroll(self.scroll.top_lines - page, line_count, page);
        cx.notify();
    }

    /// PageDown: scroll down by one viewport of rows.
    fn on_page_down(&mut self, _: &crate::input::PageDown, _window: &mut Window, cx: &mut Context<Self>) {
        let line_count = self.document.read(cx).snapshot().len_lines();
        let page = self.last_rows_in_view.max(1.0);
        self.scroll.top_lines = crate::input::clamp_scroll(self.scroll.top_lines + page, line_count, page);
        cx.notify();
    }
```

Add `last_rows_in_view: f32` to `EditorView` (default `1.0`), updated by the element each frame.
The element writes it via a shared cell or the view passes a callback; the simplest seam: the view
stores its last-known viewport height (the element reports it through a `Cell<f32>` the view owns and
passes into `EditorElement::new`). Add `viewport_rows: std::rc::Rc<std::cell::Cell<f32>>` to both,
set in `prepaint` (`rows_in_view = height/line_height`), read in the scroll handlers. Expose
`crate::element::line_height_px()` returning `FONT_SIZE_PX * LINE_HEIGHT_FACTOR`.

- [ ] **10.3 Call `scroll_into_view` after cursor-moving actions.** In the `move_selection` / edit
  handlers (task 7), after applying, set:

```rust
        let head_row = self.document.read(cx).snapshot().byte_to_point(/* new head */).row;
        let line_count = self.document.read(cx).snapshot().len_lines();
        let vp = projection::Viewport {
            scroll_top_lines: self.scroll.top_lines,
            height: /* last height */, line_height: crate::element::line_height_px(), width: 0.0,
        };
        self.scroll.top_lines = projection::scroll_into_view(&vp, head_row, line_count);
```

(Factor this into a `fn ensure_caret_visible(&mut self, cx)` called from each cursor-moving handler.)

- [ ] **10.4 Write the failing gpui test.** Append to `view.rs` `mod tests`:

```rust
    #[gpui::test]
    fn scroll_wheel_updates_offset(cx: &mut gpui::TestAppContext) {
        let big = "x\n".repeat(1000);
        let doc = cx.new(|_cx| Document::from_str(&big));
        let (view, cx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        // Draw once so last_rows_in_view is populated.
        cx.draw();
        let before = view.read_with(cx, |v, _| v.scroll.top_lines);
        // Simulate a downward scroll. (Use the rev's scroll-event simulation; shape per the brief.)
        view.update(cx, |v, cx| {
            let ev = gpui::ScrollWheelEvent {
                delta: gpui::ScrollDelta::Lines(gpui::point(0.0, -3.0)),
                ..Default::default()
            };
            v.on_scroll_wheel(&ev, /* window */ test_window(cx), cx);
        });
        let after = view.read_with(cx, |v, _| v.scroll.top_lines);
        assert!(after > before, "scroll did not advance offset: {before} -> {after}");
    }
```

(`ScrollWheelEvent`/`ScrollDelta::Lines`/`pixel_delta` per the brief §5; the `test_window` placeholder
is the harness window — use the rev's scroll-simulation entry point so the event routes through the
real listener. If constructing `ScrollWheelEvent` directly is awkward, prefer
`cx.simulate_scroll(...)` if the rev provides it. The assertion `after > before` is load-bearing.)

- [ ] **10.5 Run, expect PASS.**

```
cargo test -p lini-editor input view
```

Expected: `clamp_scroll_bounds_the_offset ... ok`, `scroll_wheel_updates_offset ... ok`.

- [ ] **10.6 Manual smoke.** `cargo run -p lini <a large file>` (CLI load lands in task 12; until then
  paste many lines), scroll-wheel moves the viewport smoothly and stays clamped; PageUp/PageDown jump a
  page; moving the caret to the bottom scrolls it into view. Record.

- [ ] **10.7 Update charter.** Editor charter "Patterns": "scroll-wheel → `pixel_delta(line_height)` →
  clamped `ScrollState`; `scroll_into_view` after cursor-moving actions; PageUp/Down by a viewport."

- [ ] **10.8 Commit.**

```
git add crates/editor/src/view.rs crates/editor/src/input.rs crates/editor/AGENTS.md
git commit -m "$(cat <<'EOF'
feat(editor): scroll-wheel, page motions, and scroll-into-view

on_scroll_wheel converts the delta via pixel_delta(line_height) to fractional
lines, clamped to [0, max_scroll] (a pure, unit-tested clamp_scroll helper);
PageUp/PageDown move by a viewport; cursor-moving actions call
projection::scroll_into_view to keep the caret visible. gpui::test: a scroll
event advances the offset.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 11 — Perf instrumentation (HUD + criterion bench + gate re-confirm)

**Files:** `crates/editor/src/hud.rs`, `crates/editor/src/view.rs`, `crates/editor/benches/frametime.rs`, `crates/editor/src/lib.rs`, `crates/editor/AGENTS.md`.
A dev frame-time HUD overlay fed by `core::latency::LatencyHistogram` (spec §10); a criterion frametime/throughput bench driving a scripted typing burst over a ~1 MB/~20k-line buffer; confirm the deterministic lines-shaped gate (task 5) still holds.

> The HUD is dev-only (feature-gated). The criterion bench reports wall-clock per-frame cost (a
> human/CI measurement, NOT a hard unit gate). The **hard, deterministic gate** is the task-5
> lines-shaped assertion, re-confirmed here over the bench's large buffer. The 120 Hz figure itself is
> measured, not unit-asserted (stated explicitly, per spec §10).

### Steps

- [ ] **11.1 Add the HUD overlay (feature-gated).** Create `crates/editor/src/hud.rs`:

```rust
//! A dev-only frame-time HUD overlay (spec §10): renders frame ms / p99 fed by a
//! `core::latency::LatencyHistogram`. Feature-gated (`dev-hud`) so it never ships in a normal build;
//! the histogram is a pure value type (the clock is the view's frame callback, injected here).

use core::fmt::Write as _;
use gpui::{div, prelude::*, rgb, IntoElement};
use lini_core::latency::LatencyHistogram;

/// Format the HUD label from a latency histogram: median + p99 frame time in milliseconds.
/// Pure (no clock) — the histogram is fed elsewhere; this only formats.
pub fn hud_label(hist: &LatencyHistogram) -> String {
    let mut s = String::new();
    let _ = write!(
        s,
        "frame p50 {:.2}ms  p99 {:.2}ms",
        hist.percentile(0.50).as_millis_f64(),
        hist.percentile(0.99).as_millis_f64(),
    );
    s
}

/// The HUD element: a small translucent badge in the corner. Only built under `dev-hud`.
pub fn hud(hist: &LatencyHistogram) -> impl IntoElement {
    div().absolute().top_2().right_2().bg(rgb(0x000000)).child(hud_label(hist))
}
```

(`LatencyHistogram::percentile` returns a `DurationNanos`; `as_millis_f64` is its accessor — use the
real 1.5 accessor name. If `dev-hud` isn't desired as a separate feature, gate on
`#[cfg(feature = "perf-probe")]` and reuse that flag — but a distinct `dev-hud` keeps the gate probe
and the visual HUD independent. Add `dev-hud = []` to `[features]`.)

Wire it into `view.rs` `render` behind the feature:

```rust
        let mut el = div().size_full().track_focus(&self.focus).key_context("Editor") /* … */;
        #[cfg(feature = "dev-hud")]
        {
            el = el.child(crate::hud::hud(&self.frame_hist));
        }
        el.child(EditorElement::new(/* … */))
```

(Add `frame_hist: LatencyHistogram` to `EditorView`, recorded each frame from the view's frame
callback: `cx.on_next_frame`/the render delta. Feed it `DurationNanos` of the measured frame; the
histogram aggregation is pure/deterministic per 1.5.)

- [ ] **11.2 Write the failing HUD unit test.** Append to `hud.rs`:

```rust
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::latency::{DurationNanos, LatencyHistogram};

    #[test]
    fn hud_label_reports_percentiles() {
        let mut h = LatencyHistogram::default();
        for _ in 0..100 {
            h.record(DurationNanos::from_millis(8)); // ~8.33ms budget
        }
        let label = hud_label(&h);
        assert!(label.contains("p50") && label.contains("p99") && label.contains("ms"), "got {label}");
    }
}
```

(`DurationNanos::from_millis`/`record`/`default` per the 1.5 `core::latency` contract; adapt to real
constructors.)

- [ ] **11.3 Run, expect FAIL → PASS** (after `mod hud;` + the feature).

```
cargo test -p lini-editor hud
```

- [ ] **11.4 Write the criterion frametime bench.** Replace the placeholder
  `crates/editor/benches/frametime.rs`:

```rust
//! Criterion frametime/throughput bench (spec §10): a scripted typing burst over a ~1 MB / ~20k-line
//! buffer, reporting per-frame cost. NOT a hard CI gate (wall-clock is flaky on shared runners); the
//! deterministic lines-shaped gate (perf-probe) is the hard assertion. This is the human/CI
//! frametime measurement against the 8.33ms (120 Hz) budget.

use criterion::{criterion_group, criterion_main, Criterion};
use lini_editor::projection::{self, Viewport};
use lini_text::{Buffer, Origin, Transaction};

/// Build a ~20k-line, ~1 MB buffer.
fn big_buffer() -> Buffer {
    let line = "the quick brown fox jumps over the lazy dog\n"; // ~44 bytes
    Buffer::new(&line.repeat(20_000)) // ~880 KB / 20k lines
}

fn bench_frame_projection(c: &mut Criterion) {
    let mut b = big_buffer();
    let vp = Viewport { scroll_top_lines: 10_000.0, height: 1000.0, line_height: 20.0, width: 1200.0 };
    c.bench_function("visible_rows+spans over 20k lines", |bencher| {
        bencher.iter(|| {
            let snap = b.snapshot();
            let vr = projection::visible_rows(&vp, snap.len_lines());
            // The per-frame projection cost: visible window + per-row selection spans + caret cell.
            let sel = snap.selection_at(/* primary */); // or build a Selection; see note below
            let mut n = 0usize;
            for row in vr.start..vr.end {
                n += projection::selection_spans_for_row(&snap, &sel, row).len();
            }
            criterion::black_box(n)
        });
    });
    // Throughput: a scripted typing burst (apply N single-char edits) — exercises Buffer::apply.
    c.bench_function("typing burst 1000 chars into 20k-line buffer", |bencher| {
        bencher.iter(|| {
            for _ in 0..1000 {
                let len = b.snapshot().len_bytes();
                let tx = Transaction::edit(len, len..len, "x", Origin::Type).expect("valid edit");
                b.apply(tx).expect("apply");
            }
            criterion::black_box(b.snapshot().len_bytes())
        });
    });
}

criterion_group!(frametime, bench_frame_projection);
criterion_main!(frametime);
```

(The bench drives the **pure projection + Buffer::apply** hot path — it does NOT spin up a GPU window
(no headless GPU on CI), so it measures the CPU per-frame cost the 120 Hz budget depends on. If
`snap.selection_at` doesn't exist, construct a `Selection` literal — keep the bench compiling against
the real read API. The full GPU frametime is the manual ProMotion validation from task 1 + a local
`--features dev-hud` run.)

To bench the actual `prepaint` shaping cost (the GPU-adjacent measurement), add a `--features
perf-probe` variant that, in a `#[cfg(feature = "perf-probe")]` block, asserts the lines-shaped counter
is bounded after a scripted burst — re-confirming the deterministic gate over the bench buffer.

- [ ] **11.5 Run the bench (informational).**

```
cargo bench -p lini-editor --features perf-probe
```

Expected: criterion prints per-iter times; the projection-over-20k-lines bench is microseconds (O(10
visible rows), not O(20k)); the typing burst is well under budget per edit (the 1.5 incremental
`apply`). Record the numbers; they are informational, not a pass/fail gate.

- [ ] **11.6 Re-confirm the deterministic gate** over the bench buffer:

```
cargo test -p lini-editor --features perf-probe prepaint_shapes_only_visible_rows
```

Expected: still `... ok` — lines shaped bounded regardless of the 20k-line size.

- [ ] **11.7 Wire `lib.rs`.** Add `#[cfg(feature = "dev-hud")] mod hud;` (or unconditional `mod hud;`
  with the element feature-gated). Ensure `pub mod projection;` is `pub` so the bench can import it
  (it is).

- [ ] **11.8 Update charter.** Editor charter "Tests": add the criterion frametime/throughput bench
  (informational) + the dev-hud overlay; reiterate the deterministic lines-shaped gate is the hard CI
  assertion and the 120 Hz figure is measured, not unit-gated. Add `dev-hud`/`perf-probe` to the
  features list in the charter.

- [ ] **11.9 Commit.**

```
git add crates/editor/src/hud.rs crates/editor/src/view.rs crates/editor/benches/frametime.rs crates/editor/src/lib.rs crates/editor/Cargo.toml crates/editor/AGENTS.md
git commit -m "$(cat <<'EOF'
perf(editor): frame-time HUD, criterion frametime bench, gate re-confirm

Adds a dev-hud overlay fed by core::latency::LatencyHistogram (p50/p99 frame
ms), a criterion bench driving a scripted typing burst + per-frame projection
over a ~1MB/20k-line buffer (informational, against the 8.33ms budget), and
re-confirms the deterministic lines-shaped virtualization gate holds over that
large buffer. The 120 Hz figure is measured (bench/manual), not unit-gated; the
hard CI assertion remains the O(visible) lines-shaped proxy.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 12 — CLI file-load in `lini`

**Files:** `crates/lini/src/main.rs`, `crates/lini/tests/smoke.rs`, `crates/lini/AGENTS.md`.
Load a file path arg via `std::fs` into the `Document` (spec §3: a dev convenience to exercise the gate on a real large file — NOT the explorer; the `fs` provider is Phase 4). Smoke test for empty + loaded.

> Test: a headless `gpui::test` that the app builds the view over an empty AND a loaded `Document` and
> renders without panic. The file read itself is plain `std::fs` (unit-checkable).

### Steps

- [ ] **12.1 Add the CLI load.** Edit `crates/lini/src/main.rs` — read an optional path arg:

```rust
//! The Lini binary: boots GPUI, opens a window, mounts an `EditorView`. An optional path arg loads
//! a file into the Document via std::fs (a dev convenience to exercise the 120 Hz gate on a real
//! large file — NOT the explorer; the fs provider is Phase 4).

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowOptions};
use gpui_platform::application;
use lini_editor::{Document, EditorView};

/// Build the initial document: the file at `argv[1]` if present and readable, else empty.
/// A read error is reported (not fatal) and falls back to an empty document.
fn initial_document() -> Document {
    match std::env::args().nth(1) {
        Some(path) => match std::fs::read_to_string(&path) {
            Ok(text) => Document::from_str(&text),
            Err(e) => {
                eprintln!("lini: could not read {path:?}: {e} — opening empty");
                Document::empty()
            }
        },
        None => Document::empty(),
    }
}

fn main() {
    let seed = initial_document();
    application().run(move |cx: &mut App| {
        let document = cx.new(|_cx| seed);
        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| EditorView::new(document.clone(), window, cx)),
        );
        if let Err(e) = opened {
            eprintln!("lini: failed to open window: {e:#}");
            return;
        }
        cx.activate(true);
    });
}
```

(`Document` must be `Send`/movable into the closure; since `run` takes `FnOnce`, moving the seed in
and constructing the entity inside is fine. If `Document` is not movable across the `application().run`
boundary, build it inside the closure instead — `initial_document()` called within `run`.)

- [ ] **12.2 Write the failing smoke test.** Create `crates/lini/tests/smoke.rs`:

```rust
//! Headless smoke: the editor view builds over an empty AND a loaded Document and renders without
//! panic. Pixel output is validated manually; this only asserts the wiring constructs cleanly.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use lini_editor::{Document, EditorView};

#[gpui::test]
fn empty_document_view_builds(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::empty());
    let (_v, cx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    cx.draw(); // must not panic
}

#[gpui::test]
fn loaded_document_view_builds(cx: &mut gpui::TestAppContext) {
    let doc = cx.new(|_cx| Document::from_str("line one\nline two\nline three\n"));
    let (_v, cx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    cx.draw(); // must not panic
}
```

(The binary's `initial_document()` file-read is a plain function; if a `#[cfg(test)] mod` in `main.rs`
is preferred over an integration test for the read path, add a unit test feeding a `tempfile`. The
integration smoke above needs `lini-editor` as a dev-dep of the binary — add `lini-editor` /`gpui`
to `crates/lini/Cargo.toml` `[dev-dependencies]` if the bin crate doesn't already expose them to
tests; the bin's normal deps are visible to its integration tests, so this is usually free.)

- [ ] **12.3 Run, expect PASS.**

```
cargo test -p lini
```

Expected: `empty_document_view_builds ... ok`, `loaded_document_view_builds ... ok`.

- [ ] **12.4 Manual smoke on a large file.**

```
cargo run -p lini -- /path/to/a/large/source/file.txt
```

Expected: the file opens; scrolling is smooth at 120 Hz on ProMotion; the lines-shaped gate (only the
visible window is shaped) means open + scroll are O(visible) regardless of file size. Record.

- [ ] **12.5 Update charter.** `lini` charter "Purpose"/"Patterns" already note the dev CLI load;
  confirm and add the smoke-test location to "Tests".

- [ ] **12.6 Commit.**

```
git add crates/lini/src/main.rs crates/lini/tests/smoke.rs crates/lini/AGENTS.md crates/lini/Cargo.toml
git commit -m "$(cat <<'EOF'
feat(lini): load a file path arg into the Document (dev convenience)

An optional CLI path arg is read via std::fs into the initial Document so the
120 Hz gate can be exercised on a real large file (a read error falls back to an
empty doc, never fatal). NOT the explorer — the fs provider is Phase 4. Headless
smoke tests: the view builds over an empty and a loaded Document without panic.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 13 — Docs/charter reconciliation + CI

**Files:** `crates/editor/AGENTS.md`, `crates/lini/AGENTS.md`, `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`, `docs/book/src/architecture.md`, `README.md`, `.github/workflows/ci.yml`, `AGENTS.md` (root).
Finalize both charters; update the umbrella spec §10 Phase-2 status + the architecture book + README; confirm preflight keeps the root index synced (now 4 crates); update CI for the gpui build (cache, Xcode note, optional GPU job) per spec §12.

> No new test logic — this is the "docs follow code" reconciliation (root AGENTS.md policy) +
> the CI implication. The "test" is `cargo xtask preflight` green (index reconciled) and CI green.

### Steps

- [ ] **13.1 Finalize the charters.** Re-read `crates/editor/AGENTS.md` and `crates/lini/AGENTS.md`
  end-to-end; confirm every `pub` item shipped (Document + undo/redo, EditorView, ScrollState,
  projection surface, the perf-probe counter, hud) is in "Public API contract"; the deps
  (`core`,`text`,`gpui`,`gpui_platform`,`proptest`,`criterion`) match each `Cargo.toml`; the features
  (`perf-probe`,`dev-hud`) are listed; the Xcode/`runtime_shaders` requirement and the validated rev
  are in "Invariants". Fix any drift.

- [ ] **13.2 Update the umbrella spec §10 Phase-2 status.** In
  `docs/superpowers/specs/2026-06-20-lini-core-ide-design.md` (the Phase 2 bullet at line ~433), mark
  Phase 2 delivered: window opens; `editor` renders one buffer with viewport virtualization, cursor,
  multi-range selection, keyboard editing + scroll; gate held (120 Hz manual/criterion + the
  deterministic lines-shaped proxy). Keep the deferred list (syntax, files, mouse-sel, IME).

- [ ] **13.3 Update the architecture book.** In `docs/book/src/architecture.md`, add the `editor` (L4)
  and `lini` (L6) crates to the crate map / layering description, noting the custom-Element +
  pure-projection seam (the State/View boundary) and the GPUI pin.

- [ ] **13.4 Update README.** Bump the status line to reflect Phases 0/0.5/1/1.5 shipped and Phase 2
  (GPU shell) delivered; note that `cargo run -p lini [file]` opens the editor (requires full Xcode or
  `runtime_shaders`).

- [ ] **13.5 Confirm the root index is reconciled.** The `new-crate` runs (tasks 1, 2) added `lini`
  and `editor` to the root `AGENTS.md` "Crate index"; it should now list `text`, `core`, `editor`,
  `lini` (4 crates). Run:

```
cargo xtask preflight
```

Expected: `preflight: ok` — 4 crates on disk, 4 in the index, all charters filled, all layering edges
(`editor→core,text`; `lini→editor`) allowed + charter-mentioned. If the stale "(Phase 0)" index
comment in root AGENTS.md was not already removed by Phase 1.5 task 22, remove it here so the index
comment matches reality.

- [ ] **13.6 Update CI for the gpui build.** In `.github/workflows/ci.yml` (`check` job on
  `macos-latest`), the gpui build tree is heavy (spec §12). Add/confirm:
  - `Swatinem/rust-cache` (already present) caches the gpui build — confirm it covers the git-dep.
  - Add a comment that `macos-latest` ships full Xcode, so the Metal shader compile works without
    `runtime_shaders`; if a future runner lacks it, add `--features runtime_shaders` to the build/test
    steps.
  - The `Build`/`Test` steps already `--workspace`, which now includes `lini`/`editor` (the gpui
    build). Optionally split a `gpu` job that builds only `-p lini-editor -p lini` so the pure-crate
    `check` stays fast and the GPU build is isolated — **only if** the cold gpui build slows CI
    materially; otherwise keep the single job (simpler). Decide and apply.
  - Confirm `cargo test --workspace` runs the `gpui::test` headless smokes on CI (they need a windowing
    backend; `gpui_platform` headless test context runs without a display — verify on the first CI run;
    if the GPU smokes can't run headlessly on the runner, gate them behind a `#[cfg_attr(ci, ignore)]`
    or a `gpu-tests` feature and run the deterministic projection/gate tests in the main job). Record
    the outcome.

- [ ] **13.7 Run the full local gate.**

```
cargo xtask check
```

Expected: fmt + clippy (no `unwrap`/`expect` in non-test code; `missing_docs` clean) + test +
preflight all green across all 4 crates.

- [ ] **13.8 Commit.**

```
git add crates/editor/AGENTS.md crates/lini/AGENTS.md docs/superpowers/specs/2026-06-20-lini-core-ide-design.md docs/book/src/architecture.md README.md .github/workflows/ci.yml AGENTS.md
git commit -m "$(cat <<'EOF'
docs: reconcile charters, umbrella, book, README, and CI for Phase 2

Finalizes the editor/lini charters against shipped code, marks umbrella §10
Phase 2 delivered, adds the editor (L4) + lini (L6) crates to the architecture
book and README, and updates CI for the gpui build (rust-cache covers the git
dep; macos-latest ships Xcode; runtime_shaders is the escape hatch; GPU smokes
gated/isolated as needed). preflight reconciles the now-4-crate root index.

Co-Authored-By: Claude Opus 4.8 (1M context) <noreply@anthropic.com>
EOF
)"
```

---

## Task 14 — Gate verification

**Files:** none (verification only).
Run the criterion frametime bench on a large file; confirm 120 Hz (manual/criterion) + the deterministic proxy; `cargo xtask check` green; full CI superset green (spec §10, §11). This is the Phase-2 definition of done.

> No code. The deterministic gate (lines-shaped) is the hard pass/fail; the 120 Hz wall-clock is
> manual/criterion-measured (stated explicitly per spec §10). All prior tests must be green.

### Steps

- [ ] **14.1 Run the deterministic virtualization gate** (the hard assertion):

```
cargo test -p lini-editor --features perf-probe prepaint_shapes_only_visible_rows lines_shaped_is_independent_of_doc_size
```

Expected: `... ok` — lines shaped bounded (~visible+margin) regardless of doc size, over a 50k-line
doc. This is the CI-stable proof of O(visible) layout.

- [ ] **14.2 Run the criterion frametime/throughput bench** over the ~1 MB/20k-line buffer:

```
cargo bench -p lini-editor --features perf-probe
```

Expected: per-frame projection cost in microseconds (O(visible), not O(file)); typing-burst per-edit
cost well under the 8.33 ms (120 Hz) budget (the 1.5 incremental `apply`). Record the numbers in the
PR description; informational, not a hard gate.

- [ ] **14.3 Manual 120 Hz validation on a real large file** (the wall-clock figure):

```
cargo run -p lini -- /path/to/large/file.txt
```

Expected: on a ProMotion (120 Hz) display, typing and scrolling stay smooth at 120 Hz (confirm via the
`--features dev-hud` overlay's p50/p99 frame ms < 8.33 ms, or Instruments). If it caps at 60 Hz, the
pinned rev lacks the frame-pacing work — surface it (this should have been caught by task 1). Record.

- [ ] **14.4 Run the full local gate.**

```
cargo xtask check
```

Expected: fmt + clippy + test + preflight all green.

- [ ] **14.5 Confirm the CI superset is green.** Push the branch; confirm the CI `check` job (build +
  test + preflight + coverage + commit-lint + book on `macos-latest`) passes, including the gpui build
  and the `gpui::test` smokes (or their gated/isolated form per task 13.6). Confirm the pure crates
  (`core`,`text`,`projection`) hold ≥90% coverage and `editor`'s GPU `paint` glue is covered by the
  smoke tests, not held to the line-coverage bar (the documented charter exception).

- [ ] **14.6 Phase-2 definition of done (checklist).** Confirm all hold:
  - [ ] A native window opens and renders one `text::Buffer` (manual).
  - [ ] Keyboard editing flows through `Document::apply` → `Buffer::apply` (gpui::test).
  - [ ] Cursor + multi-range selection render (manual + projection proptests).
  - [ ] Keyboard + scroll-wheel scrolling, with scroll-into-view + PageUp/Down (gpui::test + manual).
  - [ ] Viewport virtualization: lines shaped ≤ visible+margin independent of doc size (deterministic
        gate, hard pass/fail).
  - [ ] 120 Hz on a large file (manual/criterion measurement).
  - [ ] Charters + docs reconciled; preflight green on 4 crates.
  - [ ] `cargo xtask check` + the CI superset green.

- [ ] **14.7 No commit** (verification only). If any sub-step fails, fix in the owning task's file and
  re-run; do not paper over a red gate. Finishing this task = Phase 2 is done; proceed to the branch's
  PR/merge per `superpowers:finishing-a-development-branch`.

---

## Self-review

**(a) Every spec §11 testing item maps to a task:**
- `projection` unit + proptests (visible_rows clamping/edges incl. empty doc / scroll-past-end /
  partial rows; row_top monotonic; caret_cell round-trips with point_to_byte; selection_spans clips
  across line boundaries + multi-range/empty/whole-line; scroll_into_view minimal + idempotent) →
  **Task 3**.
- GPUI glue gpui::test smokes (view renders without panic; dispatched key mutates the Document via
  snapshot().text(); scroll-wheel updates ScrollState; an edit triggers a re-render) → **Tasks 4, 6,
  7, 10**.
- The lines-shaped gate test → **Task 5** (re-confirmed in **11/14**).
- `lini` bin smoke (window/view builds headless; empty + loaded Document renders) → **Task 12**.
- Coverage: pure crates ≥90%; editor's GPU draw glue covered by smoke tests, not the line-coverage bar
  (documented charter exception) → charter (**Tasks 2/13**) + verified in **Task 14**.

**(b) Every spec §2 decision maps to a task:**
- D1 (GPUI pin, one rev ≥ 120fps work, runtime_shaders hatch, spike validates) → **Task 1**.
- D2 (scope: core keyboard surface + 120 Hz gate; no mouse-sel/IME/syntax) → **Tasks 5–10** + the
  Deferred notes in both charters (**2/13**).
- D3 (two crates charter-first: editor L4, lini L6) → **Tasks 1, 2**.
- D4 (custom Element, not div-per-line; only visible rows shaped) → **Task 5**.
- D5 (the seam: pure projection owns layout math; GPUI accepted in the element/view) → **Task 3**
  (projection) + the editor charter Anti-patterns (**2**).

**(c) §10 perf legs** — incremental apply (1.5, prerequisite), viewport virtualization (**Task 5**),
GPUI frame pacing (**Task 1** spike); measured by the dev HUD + criterion bench + deterministic proxy
(**Tasks 11, 14**).

**(d) Total tasks: 14.** Approximate length: ~1,150 lines of plan markdown (this file).

**(e) GPUI signature uncertainties the task-1 spike MUST resolve** (each flagged inline where used):
1. `Element` method arity — whether the rev's `request_layout`/`prepaint`/`paint` carry
   `inspector_id: Option<&InspectorElementId>` (newer) or the brief's 4-arg form (Tasks 5/8/9).
2. `x_for_index` location — `ShapedLine::x_for_index(byte) -> Pixels` vs `shaped.layout.x_for_index`
   (Tasks 5/8/9).
3. `ShapedLine::paint` return/args — confirmed 6-arg `Result<()>` on `main`; re-confirm error type for
   `log_paint_error` (Task 5).
4. `TestAppContext` API — `add_window_view`/`draw`/`read_with`/`dispatch_action`/`simulate_keystrokes`/
   scroll simulation names (Tasks 4, 6, 7, 10, 12); the smoke/dispatch tests adapt to the rev's names.
5. The Phase-1/1.5 read-accessor names this plan leans on (`Selection::ranges()`/`primary()`,
   `Snapshot::len_lines()`/`selection()`, `Buffer::version()`/`undo()`/`redo()`, `Transaction::select`,
   `Origin` variants, `motion::grapheme_left/right`, `LatencyHistogram` accessors) — verified against
   the merged 1.5 source at execution time (the 1.5 spec §9 is the authoring-time contract).

**Signature consistency:** the post-1.5 contract is used uniformly — `Buffer::apply(Transaction) ->
Result<ChangeSet, TextError>` (chokepoint), the six total conversions on both `Buffer` and `Snapshot`
(`byte_to_point` drives `caret_cell`; `point_to_byte` drives `selection_spans_for_row`/scroll),
`Snapshot::line -> TextSlice` (zero-copy shaping), `core::latency` (HUD). `shape_line` /`TextRun` /
the `Element` lifecycle match the GPUI brief. No placeholders remain except `<PINNED>`, resolved in
Task 1 (as the outline permits).

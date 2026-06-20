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

- `lini-editor` (L4 — the editor view/element/document; wired in task 6)
- `lini-syntax` (L2 — the binary picks a language by file extension via `language_for_path` and
  passes it to `EditorView::with_language` so `.rs` files highlight on open)
- `lini-config` (L1 — the binary loads `default_dark_theme()` to construct the themed `EditorView`)
- `gpui`, `gpui_platform` (the GPU app/window/text backend; pinned at one git rev — see workspace
  `Cargo.toml`)
- `anyhow` (binary-edge error handling only)

## Invariants

- The binary is thin: it constructs entities and opens a window; it contains no editor logic.
- All rope mutation still flows through `Document::apply` → `Buffer::apply` (the single chokepoint);
  the CLI load builds the initial `Document` and never mutates the rope directly thereafter.
- Building requires full Xcode (Metal shader compilers) or `--features runtime_shaders`.
- GPUI is pinned at rev `f99df1a155673598965d35b73528557cedcfe6f2` (validated for build + launch by
  Phase 2 task 1; this rev post-dates the 120 fps frame-pacing work — CADisplayLink + triple-buffering
  — so 120 Hz on ProMotion is reachable, confirmed manually by the user); bump only as a reviewed
  refactor reading Zed's migration notes.

## Patterns

`gpui_platform::application().run(|cx| { … cx.open_window(opts, |window, cx| cx.new(|cx|
EditorView::new(document, window, cx))) … })`. Hold the editor core as `Entity<Document>`.

Language-by-extension + theme wiring: call `lini_syntax::language_for_path(path)` before entering
the app closure, then pass the `Option<LanguageId>` and `lini_config::default_dark_theme()` into
`EditorView::with_language` so the opened file highlights immediately (e.g. `.rs` → Rust).

Spike API findings vs the research brief (rev `f99df1a1`), recorded for tasks 5/8/9:

- `gpui_platform::application()` EXISTS and returns `gpui::Application` (it constructs the
  `MacPlatform` and calls `gpui::Application::with_platform`). The brief's `gpui_platform::application()`
  entry point is correct on this rev — confirmed.
- `gpui::Application` has `with_platform(platform)` / `new_inaccessible(platform)` but NOT a bare
  `Application::new()` — always go through `gpui_platform::application()` (or `headless()` for tests).
- `App::open_window<V: Render>(options, |&mut Window, &mut App| -> Entity<V>)` returns
  `anyhow::Result<WindowHandle<V>>` — the brief's `open_window` shape holds; the build closure takes
  `(&mut Window, &mut App)` (not `&mut Context`).
- `gpui` is now modular at this rev (`gpui_platform`, `gpui_macos`, `gpui_wgpu`, `gpui_shared_string`,
  etc.). The umbrella `gpui` crate already depends on `gpui_platform` (with `font-kit`) on macOS, so
  the `gpui` git dep transitively pulls the platform layer; `gpui_platform` is also declared in the
  workspace table per the plan (for the editor surface in tasks 5/8/9).
- `runtime_shaders` is a feature of `gpui_platform` (`runtime_shaders = ["gpui_macos/runtime_shaders"]`),
  NOT of `gpui`. The non-Xcode escape hatch is `gpui_platform`'s `runtime_shaders` feature. `font-kit`
  is in `gpui`'s default feature set already.
- The `Render::render` / `Bounds::centered` / `WindowOptions` / `div().bg().child()` shapes from
  brief §2 hold as written on this rev.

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

# `lini-lini` — Charter (AGENTS.md)

## Purpose

The Lini binary (L6): the thin entry point that boots the GPUI application, opens a window, and
mounts the full [`Workbench`] IDE shell over a [`LocalFs`]-backed workspace.  It owns process
startup, window options, CLI argument resolution (no arg → cwd; dir arg → workspace root; file arg
→ parent dir as root + open file), the single `bind_keys` call, and the one-time
`start_file_watcher` call.  It does NOT own editor logic, layout, input translation, or any
file-management logic (all of that is in `lini-workbench`).

## Public API contract

A binary crate: no stable library surface. `main()` is the only public entry point. Everything else
is private to the binary (`resolve_target` is a documented private helper).

## Allowed dependencies

- `lini-fs` (L1 — `LocalFs`, `FileSystemProvider`; the binary constructs the shared provider and
  passes it to `Workbench::new` and `Workbench::start_file_watcher`)
- `lini-workbench` (L5 — `Workbench`, `default_keymap`; the binary mounts the full IDE shell)
- `gpui`, `gpui_platform` (the GPU app/window/text backend; pinned at one git rev — see workspace
  `Cargo.toml`)
- `anyhow` (binary-edge error handling only)

## Invariants

- The binary is thin: it constructs the provider and the `Workbench`, opens one window, and exits.
  No editor logic, no fs logic, no layout logic lives here.
- `cx.bind_keys(lini_workbench::default_keymap())` is called ONCE before any window opens.
  `default_keymap()` already includes the editor keymap — do NOT call `lini_editor::default_keymap()`
  separately.
- `Workbench::start_file_watcher` is called ONCE, immediately after `Workbench::new`, inside the
  window builder closure.  It is NOT called in tests (the blocking `recv` hangs `run_until_parked`).
- Building requires full Xcode (Metal shader compilers) or `--features runtime_shaders`.
- GPUI is pinned at rev `f99df1a155673598965d35b73528557cedcfe6f2` (validated for build + launch by
  Phase 2 task 1; this rev post-dates the 120 fps frame-pacing work — CADisplayLink + triple-buffering
  — so 120 Hz on ProMotion is reachable, confirmed manually by the user); bump only as a reviewed
  refactor reading Zed's migration notes.

## Patterns

```rust
application().run(move |cx: &mut App| {
    cx.bind_keys(lini_workbench::default_keymap());
    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
    let (root, initial_file) = resolve_target(std::env::args().nth(1));
    let _ = cx.open_window(opts, move |window, cx| {
        cx.new(|cx| {
            let mut wb = Workbench::new(provider.clone(), root.clone(), window, cx);
            wb.start_file_watcher(provider.clone(), root.clone(), cx);
            if let Some(ref file) = initial_file {
                if let Err(e) = wb.open_path(file, window, cx) { eprintln!(...); }
            }
            wb
        })
    });
    cx.activate(true);
});
```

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

- Do NOT put editor/layout/input logic here — it belongs in `lini-editor` / `lini-workbench`.
- Do NOT abstract GPUI behind a wrapper; accept it directly (the seam is core/projection, spec D5).
- Do NOT construct `EditorView` or `Document` directly — mount `Workbench` and let it own the
  editor surface.
- Do NOT call `start_file_watcher` in tests — the blocking `recv` hangs `run_until_parked`.
- Do NOT call `lini_editor::default_keymap()` separately — `lini_workbench::default_keymap()`
  already includes it.

## How to extend

New windows/panels arrive with `workbench` (Phase 4+); see `docs/workflows/add-a-workbench-panel.md`.

## Tests

A headless `gpui::test` smoke under `crates/lini/tests/smoke.rs`: the `Workbench` builds and
renders over a real `LocalFs` / `tempfile::TempDir` workspace without panicking.
`start_file_watcher` is NOT called in the tests (see Anti-patterns).
The binary's GPU presentation is validated manually (120 Hz on ProMotion), not in a unit test
(pixel output is not headlessly assertable).

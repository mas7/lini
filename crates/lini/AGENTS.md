# `lini-lini` — Charter (AGENTS.md)

## Purpose

The Lini binary (L6): the thin entry point that boots the GPUI application, opens a window, and
mounts the full [`Workbench`] IDE shell over a [`LocalFs`]-backed workspace.  It owns process
startup, config loading, window options, CLI argument resolution, the single `bind_keys` call, the
one-time `start_file_watcher` call, and the one-time `start_config_watcher` call.  It does NOT own
editor logic, layout, input translation, or any file-management logic (all of that is in
`lini-workbench`).

## Public API contract

A binary crate: no stable library surface. `main()` is the only public entry point. Everything else
is private to the binary (`resolve_target`, `resolve_user_config_dir`, `load_config` are documented
private helpers).

## Allowed dependencies

- `lini-core` (L0 — `ColdStart`, `DurationNanos`; the binary injects the measured cold-start
  duration into the pure `ColdStart` recorder at the binary edge — R3, informational only)
- `lini-config` (L1 — `Config`, `DEFAULT_CONFIG_TOML`, `watch_existing`, `ConfigWatcher`; the
  binary loads the layered config at boot and starts the hot-reload watcher)
- `lini-extension` (L3 — `builtins::{builtin_registry, theme_set_from_contributions,
  command_registry_from_contributions}`; the binary builds the contribution registry once at
  boot and derives the live `ThemeSet` + `CommandRegistry` from it — Phase 6 B6)
- `lini-fs` (L1 — `LocalFs`, `FileSystemProvider`; the binary constructs the shared provider and
  passes it to `Workbench::new` and `Workbench::start_file_watcher`)
- `lini-workbench` (L5 — `Workbench`, `default_keymap`, `default_keymap_with_user`; the binary mounts the full IDE shell)
- `gpui`, `gpui_platform` (the GPU app/window/text backend; pinned at one git rev — see workspace
  `Cargo.toml`)
- `anyhow` (binary-edge error handling only)

## Invariants

- The binary is thin: it constructs the provider, loads config, mounts the `Workbench`, opens one
  window, and exits the `main` body.  No editor logic, fs logic, or layout logic lives here.
- `Config::load_from_dirs(DEFAULT_CONFIG_TOML, user_dir, workspace_dir)` is called ONCE before any
  window opens.  Warnings are printed to stderr; a hard `ConfigError` falls back to clean defaults
  — boot is never aborted (D7).
- `cx.bind_keys(lini_workbench::default_keymap())` is called ONCE before any window opens.
  `default_keymap()` already includes the editor keymap — do NOT call `lini_editor::default_keymap()`
  separately.
- `Workbench::reconcile_config(config, user_keymap_toml, vec![], cx)` is called immediately after
  `Workbench::new` so the first render uses the configured theme.  It is the single, window-free
  reconcile path — one authoritative apply code path for both boot, live hot-reload, and tests.  The
  keymap TOML is resolved *off the UI thread* (boot: before the run-loop; reload: in the watcher
  pump's background closure) and passed in, so `reconcile_config` itself does no fs I/O.
- `Workbench::start_file_watcher` is called ONCE, immediately after `Workbench::new`, inside the
  window builder closure.  It is NOT called in tests (the blocking `recv` hangs `run_until_parked`).
- `Workbench::start_config_watcher` is called ONCE (if `watch_existing` found dirs to watch),
  immediately after `start_file_watcher`, inside the window builder closure.  It is NOT called in
  tests.  The `ConfigWatcher` is kept alive on a parked OS thread for the process lifetime.
- User-keymap layering is **shipped** (Phase 5): `Config::user_keymap_toml()` resolves the
  `KeymapSelector` from the loaded config, and `default_keymap_with_user(toml)` appends the user
  layer after the bundled default (last-layer-wins). `cx.bind_keys(default_keymap_with_user(…))`
  is called ONCE at boot; live keymap reload re-runs the same call via `reconcile_config`.
- Building requires full Xcode (Metal shader compilers) or `--features runtime_shaders`.
- GPUI is pinned at rev `f99df1a155673598965d35b73528557cedcfe6f2` (validated for build + launch by
  Phase 2 task 1; this rev post-dates the 120 fps frame-pacing work — CADisplayLink + triple-buffering
  — so 120 Hz on ProMotion is reachable, confirmed manually by the user); bump only as a reviewed
  refactor reading Zed's migration notes.

## Patterns

```rust
// 1. Resolve CLI arg and config dirs (before application().run).
let (root, initial_file) = resolve_target(std::env::args().nth(1));
let user_dir = resolve_user_config_dir();
let workspace_dir = Some(root.join(".lini"));
let config = load_config(user_dir.as_ref(), workspace_dir.as_ref());

// 2. Start the config watcher (before the window so it lives the full session).
let watcher_and_stream = watch_existing(&[user_dir.clone(), workspace_dir.clone()]...).ok().flatten();

application().run(move |cx: &mut App| {
    cx.bind_keys(lini_workbench::default_keymap());
    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
    let _ = cx.open_window(opts, move |window, cx| {
        cx.new(|cx| {
            let mut wb = Workbench::new(provider.clone(), root.clone(), window, cx);
            // 3. Apply boot config (theme + keymap baseline) before first render.
            //    `user_keymap_toml` is resolved off the run-loop and passed in (no UI-thread fs).
            wb.reconcile_config(config, user_keymap_toml, Vec::new(), cx);
            // 4. Start watcher pumps (never in tests).
            wb.start_file_watcher(provider.clone(), root.clone(), cx);
            if let Some((_watcher, stream)) = watcher_and_stream {
                std::thread::spawn(move || { std::thread::park(); drop(_watcher); });
                wb.start_config_watcher(DEFAULT_CONFIG_TOML, user_dir, workspace_dir, stream, cx);
            }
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
- Do NOT call `start_file_watcher` or `start_config_watcher` in tests — the blocking `recv` hangs
  `run_until_parked`.  Drive config reconcile in tests via `reconcile_config` directly.
- Do NOT call `lini_editor::default_keymap()` separately — `lini_workbench::default_keymap()`
  already includes it.
- Do NOT abort boot on a `ConfigError` — print it and fall back to `Config::load(DEFAULT_CONFIG_TOML, None, None)`.

## How to extend

New windows/panels arrive with `workbench` (Phase 4+); see `docs/workflows/add-a-workbench-panel.md`.

## Tests

A headless `gpui::test` suite under `crates/lini/tests/smoke.rs`:

1. **`workbench_mounts_over_local_fs`** — the `Workbench` builds and renders over a real `LocalFs` /
   `tempfile::TempDir` workspace without panicking.
2. **`workbench_mounts_empty_workspace`** — an empty directory also boots cleanly.
3. **`boot_with_layered_config_applies_cleanly`** — seeds a `.lini/config.toml` in the temp dir,
   loads via `Config::load_from_dirs`, applies via `reconcile_config`; asserts no panic,
   sidebar open, render parks (D7 never-panic).
4. **`malformed_workspace_config_degrades_gracefully`** — a deliberately malformed workspace TOML:
   `load_from_dirs` returns `Ok((config, ≥1 warnings))` (not `Err`); the workbench still mounts
   (D7 bin-edge never-panic guarantee).
5. **`palette_quickopen_search_surfaces_are_mounted`** — the palette / Quick-Open / search panel
   entities are accessible; the palette opens/closes programmatically (D5/D10 surfaces reachable).

`start_file_watcher` and `start_config_watcher` are NOT called in any test (see Anti-patterns).
GPU presentation is validated manually (120 Hz on ProMotion), not in unit tests.

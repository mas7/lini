# Lini

[![CI](https://github.com/mas7/lini/actions/workflows/ci.yml/badge.svg)](https://github.com/mas7/lini/actions/workflows/ci.yml)

A code editor for macOS, written in Rust and drawn on the GPU with
[GPUI](https://github.com/zed-industries/zed), the UI framework behind the Zed editor.

![Lini with a Rust file open: file list on the left, highlighted code on the right](docs/images/lini.png)

It is an early version. You can open a folder, edit, search and split panes; there is no download
yet, so you build it from source.

## What works

- **Editing:** multiple cursors, undo, find in file. Only the lines on screen are drawn.
- **Syntax highlighting** with tree-sitter for Rust, TypeScript, JavaScript, Python, Go, C, JSON,
  Markdown, PHP, HTML and CSS. Parsing runs off the UI thread.
- **Files:** a file tree that follows changes on disk and respects `.gitignore`, tabs, and splits that
  share one copy of an open file.
- **Search:** the whole project with ripgrep's engine, or jump to a file or symbol by typing part of
  its name.
- **Settings:** themes, shortcuts and options in TOML files, applied when you save them. A project can
  override your own settings.
- **Accessibility:** the window's parts have roles and labels for screen readers.

| Shortcut | Does |
|---|---|
| ⌘P | Open a file or symbol |
| ⌘K | Command palette |
| ⇧⌘F | Search the project |
| ⌘D | Add the next match to the selection |
| ⌥⌘↑ / ⌥⌘↓ | Add a cursor above or below |
| ⌘\\ | Split the pane |
| ⌘B | Show or hide the sidebar |

**Not finished:** WebAssembly extensions. The sandbox works and is tested (permissions are denied
unless granted, with time and memory limits), but the running app doesn't load them yet.

## Run it

Needs macOS, [Rust](https://rustup.rs) and Xcode with its Metal compiler
(`xcodebuild -downloadComponent MetalToolchain`). The first build takes a while.

```bash
git clone https://github.com/mas7/lini.git && cd lini
cargo run --release -p lini -- path/to/a/folder
```

Without the Metal compiler, add `--features gpui_platform/runtime_shaders` before the `--`.

## How it's built

Eleven crates in layers. Each one may only depend on the layers below it, and only the top three may
use the GPU framework, so text, search, syntax and settings are tested without opening a window.

```
lini                         the app
workbench                    window, file tree, tabs, splits, panels
editor                       the text view
extension                    WebAssembly extension host
syntax · search · commands   highlighting, search, shortcuts
text · fs · config           text buffer, files, settings
core                         shared types
```

Every crate has an `AGENTS.md` that says what it owns and what it must not do.
`cargo xtask preflight` fails if one is missing. The design documents are in
[`docs/superpowers`](docs/superpowers); they mention a `design-reference/` folder, an earlier web
prototype that isn't in this repository.

## Work on it

```bash
rustup target add wasm32-wasip2
cargo xtask build-fixtures   # builds the example extension the tests load
cargo xtask check            # format, lint, tests and the crate rules
```

Read [`AGENTS.md`](AGENTS.md) first. The step-by-step guides are in
[`docs/workflows`](docs/workflows).

## License

[MIT](LICENSE)

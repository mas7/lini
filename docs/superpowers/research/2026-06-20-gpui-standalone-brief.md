# GPUI Standalone — Research Brief (for Phase 2)

**Date:** 2026-06-20. Primary-source-cited facts for building a native macOS editor surface on GPUI
(Zed's GPU UI framework) as a standalone dependency. State of the world: mid-2026, API shapes from
Zed `main`. Where the API changed, the LATEST form is given. This brief informs
`docs/superpowers/specs/2026-06-20-lini-phase2-gpui-shell-design.md`; verify exact signatures against
the pinned rev during implementation (the first plan task).

## 1. Consuming GPUI standalone

`gpui` IS published on crates.io (latest stable **0.2.2**, 2025-10-22; companion **`gpui_platform`**
for windowing/text backend). BUT crates.io `0.2.2` is ~8 months behind `main` and missing the
custom-`Element`/`ShapedLine::paint` APIs an editor needs; adding it to a fresh project also hit a
transitive build failure (issue #46966, Jan 2026). Real-world practice (longbridge `gpui-component`)
**pins a single git `rev`** of `zed-industries/zed` for `gpui` + every Zed crate at one commit. Git
*tags* are app releases, not gpui-API tags — pin by `rev=` (commit hash). `gpui-ce` is a
crates.io-friendly community fork that exists because "GPUI was tightly integrated into Zed's monorepo
and not designed for standalone consumption."

API stability: **pre-1.0, explicitly breaking** ("There will often be breaking changes between
versions"). **Decision for Lini: pin one git `rev` ≥ the 120 fps frame-pacing work**, identical for
`gpui` + `gpui_platform`; `--features runtime_shaders` as the non-Xcode escape hatch.

```toml
[workspace.dependencies]
gpui          = { git = "https://github.com/zed-industries/zed", rev = "<PINNED>" }
gpui_platform = { git = "https://github.com/zed-industries/zed", rev = "<PINNED>", features = ["font-kit"] }
```

## 2. Minimal app skeleton (current API)

```rust
use gpui::{App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size};
use gpui_platform::application;

struct HelloWorld { text: SharedString }
impl Render for HelloWorld {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().flex().bg(rgb(0x505050)).size(px(500.0)).child(format!("Hello, {}!", &self.text))
    }
}
fn main() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(500.), px(500.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| cx.new(|_| HelloWorld { text: "World".into() }),
        ).unwrap();
        cx.activate(true);
    });
}
```

**Rename map (old → current).** A single PR (#22632) deleted `View`/`ViewContext`/`WindowContext`;
#24198 renamed `model`→`entity`:

| Old | Current |
|---|---|
| `Application::new().run` | `gpui_platform::application().run` |
| `AppContext` | `&mut App` |
| `WindowContext` | split: `&mut Window` + `&mut App` |
| `ViewContext<T>` | split: `&mut Window` + `&mut Context<T>` |
| `Model<T>` / `View<T>` | `Entity<T>` (unified) |
| `cx.new_model` / `cx.new_view` | `cx.new` |

`render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement`.

## 3. State model (entities)

```rust
let doc: Entity<Document> = cx.new(|_cx| Document::new());     // GPUI owns the data
doc.update(cx, |d, cx| { d.apply(tx); cx.notify(); });         // mutate + notify observers
let s = doc.read(cx).snapshot();                               // read
cx.observe(&doc, |_this, _doc, cx| cx.notify()).detach();      // re-render on notify
```
A "view" is an `Entity<V>` where `V: Render`. Hold the editor-core `Document` as `Entity<Document>` in
the view; `cx.observe(...)` → `cx.notify()` to re-render on edits; read via `self.document.read(cx)`.

## 4. Custom `Element` + text rendering (the editor surface)

Two-phase **write-then-measure** is `request_layout → prepaint → paint` (NOTE: `prepaint`, not
"prepay"). State flows forward via two associated types:

```rust
type RequestLayoutState: 'static;
type PrepaintState: 'static;
fn request_layout(&mut self, …, window: &mut Window, cx: &mut App) -> (LayoutId, Self::RequestLayoutState);
fn prepaint(&mut self, …, bounds: Bounds<Pixels>, request: &mut Self::RequestLayoutState, window, cx) -> Self::PrepaintState;
fn paint(&mut self, …, bounds: Bounds<Pixels>, request: &mut …, prepaint: &mut Self::PrepaintState, window, cx);
```
- `request_layout` — request Taffy layout; init state.
- `prepaint` — real `bounds` known: compute the visible row range, **shape the visible lines**, build
  caret/selection layout + hitboxes. The "measure" phase.
- `paint` — emit glyph/quad draw calls. The "write" phase.

Zed's `EditorElement` returns `id() -> None` and keeps cross-frame state in the `Editor` entity; its
`PrepaintState` holds shaped lines, cursor positions, the position map, and the visible-row range.

**Text shaping/painting:**
```rust
let line: ShapedLine = window.text_system().shape_line(text.into(), font_size, &runs /* &[TextRun] */, None);
line.paint(origin, line_height, align, align_width, window, cx)?;   // main: 6-arg (docs.rs 0.2.2 shows the older 4-arg)
```
One `TextRun` per styled span (`len`, `font`, `color`, `background_color`, `underline`, `strikethrough`).
`ShapedLine::x_for_index(byte_idx)` maps a byte column to a pixel x (use for caret + selection rects);
`line.width()` advances the pen.

**Viewport virtualization** (Zed `EditorElement::prepaint`):
```text
height_in_lines = bounds.size.height / line_height
start_row = floor(scroll_position.y + clipped_top_in_lines)                          // clamp to max_row
end_row   = ceil (scroll_position.y + clipped_top_in_lines + visible_height_in_lines) // clamp to max_row+1
```
`scroll_position.y` is FRACTIONAL lines (whole = top row, fraction = sub-line offset). `floor`/`ceil`
keep partially-visible edge rows. Only `[start_row, end_row)` is shaped; line y in paint is
`line_height * (row - scroll_position.y)`; horizontal scroll subtracts `scroll_pixel_position.x`. **Cost
O(visible rows).** (`uniform_list(id, count, |range, window, cx| …)` exists for simple fixed-height
lists — gutter/aux — but a real editor wants the custom `Element` for sub-line scroll, etc.)

## 5. Input, focus, scrolling

- **Focus + keys:** `let fh = cx.focus_handle();` stored in the view; `.track_focus(&fh)` in `render`;
  `.on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| …))`. Unhandled events bubble up the
  focus tree.
- **Actions + keymap:** `actions!(editor, [MoveUp, Backspace, …]);` (data-carrying via `#[derive(Action)]`);
  `.on_action(cx.listener(Self::backspace))`; dispatch routes up the focus tree. Scope with
  `.key_context("Editor")`; the `Keymap` filters bindings by context (deeper wins); multi-keystroke
  chords supported.
- **Scrolling:** `ScrollWheelEvent { position, delta: ScrollDelta, modifiers, touch_phase }` via
  `.on_scroll_wheel(cx.listener(…))`. `ScrollDelta` is `Pixels(..)` or `Lines(..)`; call
  `delta.pixel_delta(line_height)` to convert. Scroll state in a `ScrollHandle`
  (`offset() -> Point<Pixels>`, `set_offset`, `max_offset`).
- **Text input + IME (DEFERRED for Phase 2, but the shape):** implement `EntityInputHandler` (8 methods;
  **ranges are UTF-16** — convert to buffer byte offsets via the single conversion site); register each
  frame after layout with `window.handle_input(&fh, ElementInputHandler::new(bounds, cx.entity().clone()),
  cx)`. Reference: `crates/gpui/examples/input.rs`.

## 6. The thin-wrapper question

A fully framework-swappable thin wrapper is **NOT realistic** — GPUI types (`Window`/`App`/`Context`,
the `Element` trait, `ShapedLine`/`TextRun`/`text_system`, `FocusHandle`, `EntityInputHandler`,
`Entity<T>`) are pervasive at every layer; Zed's `EditorElement` is ~9000 lines of GPUI-coupled code.
**The realistic seam: keep the editor core + the projection logic (visible-range math, which
runs/colors per line, cursor→cell mapping) pure and framework-free, producing Lini-owned value types;
accept GPUI directly in one element module that translates those into `shape_line`/`paint`.** Treat
GPUI like the Metal substrate — swappable in theory, but the seam is core/projection, not a god-wrapper.

## 7. Risks & maturity

- **Docs:** README says "read the Zed source or ask in Discord"; docs.rs/0.2.2 is stale vs `main`.
  Budget time reading Zed source as the primary reference.
- **macOS build:** requires **full Xcode.app** (metal/metallib shader compilers); bare Command Line
  Tools fail. Escape hatch: `--features runtime_shaders` (runtime shader compile). Backend = native
  Metal; `font-kit` for glyphs.
- **Version churn:** pre-1.0, "often breaking" — the View/ViewContext deletion (#22632) and Model→Entity
  rename (#24198) are the big ones. Pin a rev; treat upgrades as scheduled refactors; read PR migration
  notes.
- **120 Hz / ProMotion — solved by Zed, on-target for the gate.** zed.dev/blog/120fps: `CADisplayLink`
  refresh-synced callbacks + keep rendering ~1 s after the last input + triple-buffered instance
  buffers + `wait_until_scheduled`. **Risk: the pinned rev must include this; naïve `CADisplayLink`
  silently caps at 60 fps. Verify the rev post-dates the 120 fps work and don't strip frame-pacing.**

## Recommended Phase 2 approach (carried into the spec)

1. Pin one git `rev` of `zed-industries/zed` (gpui + gpui_platform, identical), ≥ the 120 fps work;
   `runtime_shaders` CI escape hatch. Re-evaluate crates.io once it stabilizes past 0.2.x.
2. Custom `Element` (`request_layout → prepaint → paint`), shaping only `[start_row, end_row)`; mirror
   Zed (`id() -> None`, durable state in the entity).
3. Seam at core/projection; accept GPUI in one `editor` element module; hold the core as `Entity<T>`
   with `cx.observe` → `cx.notify`. No god-wrapper.

## Source URLs (primary)

- `Element` trait lifecycle: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/src/element.rs
- `ShapedLine::paint` + `TextRun`: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/src/text_system/line.rs
- `EditorElement` (virtualization, draw): https://raw.githubusercontent.com/zed-industries/zed/main/crates/editor/src/element.rs
- hello_world: https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/examples/hello_world.rs
- input/IME example: https://github.com/zed-industries/zed/blob/main/crates/gpui/examples/input.rs
- gpui README (status/build deps): https://raw.githubusercontent.com/zed-industries/zed/main/crates/gpui/README.md
- docs.rs (App, Window, WindowTextSystem, EntityInputHandler, ScrollDelta, ScrollHandle, KeyContext, Action, uniform_list): https://docs.rs/gpui
- ownership/data flow: https://docs.rs/gpui/latest/gpui/_ownership_and_data_flow/index.html · https://zed.dev/blog/gpui-ownership
- crates.io: https://crates.io/crates/gpui · gpui-component rev-pin: https://raw.githubusercontent.com/longbridge/gpui-component/main/Cargo.toml · gpui-ce: https://github.com/gpui-ce/gpui-ce
- renames: PR #22632 (View/ViewContext/WindowContext) · PR #24198 (model→entity)
- build deps / 120 Hz: discussion #7016 · issue #7413 · https://zed.dev/blog/120fps · https://zed.dev/blog/videogame

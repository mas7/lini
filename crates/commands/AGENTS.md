# `lini-commands` — Charter (AGENTS.md)

## Purpose

`lini-commands` is the **everything-is-a-command registry + data-driven keymap engine + `when`-clause
evaluator** for Lini (spec D5/D6). It is a pure, headless L2 crate.

It owns three capabilities that land across Tasks 10–11:

1. **Command registry** (Task 10) — a `CommandRegistry` that stores command *metadata*
   (`CommandId`, `title: String`, `when: Option<WhenClause>`) keyed by `CommandId`. The registry is
   an authoritative in-memory index; it has NO handler closures and holds NO GPUI state. Executing a
   command is the workbench's job; this crate only knows *which commands exist* and *under what
   context they are applicable*.

2. **`when`-clause evaluator** (Task 10) — a `WhenClause` expression tree + `ContextKeys` snapshot
   (a flat `HashMap<String, bool>`) that answers `WhenClause::evaluate(&self, ctx: &ContextKeys) ->
   bool`. Evaluation is total and never panics; an unknown key is `false`.

3. **Data-driven `Keymap`** (Task 11) — reads a keymap TOML (via `lini-config`'s `KeymapSelector`)
   into a typed `Keymap` structure, then resolves a `(key_stroke, &ContextKeys)` pair to the best
   matching `CommandId` by evaluating each candidate binding's `when`-clause. The resolver is TOTAL
   (no panics), deterministic, and pure over injected inputs.

This crate owns **no GPUI state**, **no handler closures**, **no scheduling**, and **no I/O** beyond
TOML parsing of strings handed to it by callers (`lini-config` does the file reads; this crate only
parses the string values). The workbench owns command dispatch, focus tracking, and the context-key
snapshot that is fed into `ContextKeys`.

## Public API contract

*(Task 11 is NOT yet landed. Task 10 is shipped — signatures below are as-implemented.)*

### Core types (Task 10 — SHIPPED)

- `CommandId(Cow<'static, str>)` — a newtype wrapping a copy-on-write string. `&'static str`
  literals (built-in commands) are zero-allocation; dynamically-constructed ids use `String`.
  `PartialEq + Eq + Hash + Ord + Display`. Constructors: `CommandId::from_static(s)`,
  `From<&'static str>`, `From<String>`. Accessor: `as_str() -> &str`.
- `Command { id: CommandId, title: String, when: Option<WhenClause> }` — the full command descriptor.
  `title` is a human-readable string (used by the command palette); `when: None` means always
  applicable. Constructors: `Command::always(id, title)`, `Command::when(id, title, clause)`.
- `CommandRegistry` — an in-memory index of `Command` entries backed by `Vec<Command>` +
  `HashMap<CommandId, usize>` for O(1) lookup with insertion-order iteration. Public surface:
  - `CommandRegistry::new() -> Self`
  - `register(&mut self, cmd: Command)` — inserts or replaces (last write wins); duplicate
    registration **preserves the original insertion position**.
  - `get(&self, id: &CommandId) -> Option<&Command>`
  - `all(&self) -> impl Iterator<Item = &Command>` — **registration (insertion) order**.
  - `list_for_palette<'a>(&'a self, ctx: &ContextKeys) -> Vec<&'a Command>` — commands whose
    `when` evaluates to `true` (or `None`) against `ctx`, in registration order.
- `ContextKeys` — a `HashMap<String, bool>` snapshot of the current focus/mode state. Constructed
  and mutated by the workbench; passed by reference into `WhenClause::eval`. Well-known key
  constants live in `context::keys` (`EDITOR_FOCUSED`, `EXPLORER_FOCUSED`, `HAS_SELECTION`,
  `PALETTE_OPEN`, `SEARCH_PANEL_FOCUSED`). Public surface:
  - `ContextKeys::new() -> Self` (all keys default to `false`)
  - `set(&mut self, key: impl Into<String>, value: bool)`
  - `get(&self, key: &str) -> bool` — missing key → `false`.
  - Typed setters: `set_editor_focused`, `set_explorer_focused`, `set_has_selection`,
    `set_palette_open`, `set_search_panel_focused`.
- `WhenClause` — an expression tree (`True`, `False`, `Key(String)`, `Not(Box<…>)`,
  `And(Box<…>, Box<…>)`, `Or(Box<…>, Box<…>)`). Operator precedence: `!` > `&&` > `||`.
  Public surface:
  - `WhenClause::parse(expr: &str) -> Result<Self, WhenParseError>` — recursive-descent parser;
    empty/whitespace input → `WhenClause::True`; malformed → `Err(WhenParseError)`, never panics.
  - `WhenClause::eval(&self, ctx: &ContextKeys) -> bool` — total, never panics, pure.
- `WhenParseError` — `thiserror` enum: `UnexpectedToken { position, token }`,
  `UnexpectedEof { position }`, `UnclosedParen { position }`.

### Keymap types (Task 11)

- `Binding { key_stroke: String, command: CommandId, when: Option<WhenClause> }` — a single
  key-to-command binding with an optional `when` guard.
- `Keymap` — a parsed, validated collection of `Binding`s.
  - `Keymap::parse(toml_str: &str) -> Result<Self, KeymapError>` — pure TOML parse of a keymap file;
    never panics; unknown keys degrade gracefully (TOML forward-compat).
  - `Keymap::resolve<'a>(&'a self, key_stroke: &str, ctx: &ContextKeys) -> Option<&'a CommandId>` —
    evaluates all matching `Binding`s in priority order (first match whose `when` evaluates to `true`,
    or `None`). Total, deterministic, never panics.
- `KeymapError` — `thiserror` enum: `Toml(toml::de::Error)`, `InvalidWhen { expr: String, source:
  WhenParseError }`, `MissingField(String)`.

## Allowed dependencies

Internal (workspace) crates — strictly lower-layer per the Constitution's layering law:

- `lini-core` (L0) — shared primitives and error helpers.
- `lini-config` (L1) — the `KeymapSelector` that tells the workbench where the keymap TOML lives;
  `commands` parses TOML strings handed to it and does no file I/O itself. The `commands → config`
  edge is explicitly reserved in the Constitution's L2 layering line.

External crates (all pinned as ONE locked unit in `[workspace.dependencies]`):

- `toml` — TOML parsing for keymap files.
- `serde` (with `derive`) — typed deserialization of `[[bindings]]` TOML tables.
- `thiserror` — structured `WhenParseError`/`KeymapError` enums (library error convention).

Dev-only:

- `proptest` — determinism/totality proptests for `WhenClause::evaluate` and `Keymap::resolve`.

**Explicitly excluded:** `gpui` (any version), `lini-text`, `lini-fs`, `lini-syntax`,
`lini-workbench`, `lini-editor`. This crate must remain pure and headless.

## Invariants

1. **Never panic in production code.** Every error is a typed `WhenParseError` or `KeymapError`
   variant returned as `Err(…)`. No `unwrap()`/`expect()` outside `#[cfg(test)]`.

2. **`WhenClause::evaluate` is total.** An unknown context key evaluates to `false`; malformed
   sub-expressions are caught at parse time, not evaluation time. The evaluator is pure over the
   injected `ContextKeys` snapshot.

3. **`Keymap::resolve` is total and deterministic.** Given the same `Keymap`, `key_stroke`, and
   `ContextKeys`, `resolve` always returns the same result. Tie-breaking follows declaration order.

4. **No I/O in this crate.** `Keymap::parse` accepts a `&str`; `lini-config` reads the file.
   No `std::fs` calls, no `Path` reads, no network.

5. **No GPUI, no closures, no state.** `CommandRegistry` stores metadata only. Handler registration
   and dispatch are the workbench's responsibility.

6. **`missing_docs` is denied.** Every `pub` item has a rustdoc comment explaining the *why*.

## Patterns

- **Registry as metadata index:** the `CommandRegistry` is a pure data store keyed by `CommandId`.
  Downstream consumers (workbench, palette) query it for `title` and `when` to build the UI;
  they never store closures here.

- **`when`-clause parse-then-evaluate split:** expressions are parsed once at load time into a typed
  `WhenClause` tree and evaluated repeatedly against fresh `ContextKeys` snapshots. Parsing is
  fallible; evaluation is infallible.

- **Keymap as layered TOML:** `lini-config`'s layered merge produces a single merged TOML string;
  `Keymap::parse` consumes that string. The merge logic stays in `lini-config`; this crate only
  parses the result.

- **Total resolver:** `Keymap::resolve` iterates bindings in declaration order, evaluates `when`,
  returns the first match — no exceptions, no panics, `None` when nothing matches.

- **Proptest for correctness:** assert that `WhenClause::evaluate(True, _) == true`,
  `evaluate(False, _) == false`, `evaluate(Key(k), ctx with k=true) == true`, and that De Morgan's
  laws hold for `And`/`Or`/`Not` combinations.

## Anti-patterns

- **No GPUI anywhere in this crate.** Not even `#[cfg(test)]`. Use `lini-workbench` for all
  rendering, scheduling, and dispatch.
- **No `lini-text`, `lini-fs`, or `lini-syntax` dependency.** This crate knows nothing about
  buffers, files, or grammars.
- **No handler closures in `CommandRegistry`.** Storing `Box<dyn Fn(…)>` here would couple the
  registry to executor threading and GPUI lifetimes. The workbench owns that mapping.
- **No `unwrap()`/`expect()` outside `#[cfg(test)]`.**  Covered by the workspace `deny` lint.
- **No file I/O.** Do not call `std::fs::read` / `read_to_string`. Callers pass `&str`; `lini-config`
  does the reading.
- **No async.** `Keymap::parse` and `CommandRegistry` are synchronous. The workbench owns the
  async/background task boundary.

## How to extend

- **Register a new command:** call `CommandRegistry::register(Command { … })` in the workbench or
  extension bootstrap — no changes to this crate are needed unless the `Command` struct gains a new
  field. See `docs/workflows/add-a-command.md`.
- **Add a new `when`-clause operator** (e.g., `==` string comparison): add a variant to `WhenClause`,
  update `WhenClause::parse`, update the evaluator, and add proptest cases.
- **Add a new keymap field** (e.g., `priority: u8`): add to `Binding`, update `Keymap::resolve`
  tie-breaking, add a proptest.
- **Change the keymap file format:** update `Keymap::parse` and the TOML schema; bump `KeymapError`
  if a new error case is needed. See `docs/workflows/add-a-keybinding.md`.
- See `docs/workflows/add-a-crate.md` for general crate conventions.

## Tests

- **`crates/commands/src/registry.rs` (Task 10):** unit tests — `register` + `get` round-trip,
  `all()` returns expected entries in deterministic order, duplicate registration replaces. ≥90%
  coverage.

- **`crates/commands/src/when.rs` (Task 10):** proptest — De Morgan's laws for `And`/`Or`/`Not`,
  `Key` lookup correctness (present-true, present-false, absent→false), `True`/`False` literals,
  empty context is all-false. Parse error tests: malformed expressions return `Err`, never panic.
  ≥90% coverage.

- **`crates/commands/src/keymap.rs` (Task 11):** proptest — `resolve` returns first matching binding,
  `when=None` always matches, `when` guards respected, `None` when no binding matches. Parse error
  tests: malformed TOML → `KeymapError::Toml`, bad `when` expr → `KeymapError::InvalidWhen`. ≥90%
  coverage.

- All tests are deterministic (no unseeded random), headless (no GPUI, no I/O), and run under
  `cargo xtask check` without requiring a display server.

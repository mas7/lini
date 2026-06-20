# Architecture

Lini is a Cargo workspace whose layers are compiler-enforced (an upward import does not compile):

- **core** — base types, errors, position units, latency instrumentation (pure value types — `DurationNanos`/`LatencyHistogram`; landed in Phase 1.5).
- **text / fs / config** — buffer + transactions; filesystem provider; layered config.
- **syntax / search / commands** — Tree-sitter highlighting; ripgrep + fuzzy search; command registry.
- **extension** — contribution registry + WASM (wasmtime/WIT) sandbox.
- **editor / workbench** — the custom GPU editor surface and the IDE chrome (GPUI).
- **lini** — the binary that wires it together.

Each crate's invariants live in its `crates/<name>/AGENTS.md`. See the spec for the full design.

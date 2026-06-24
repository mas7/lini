# `lini-core` — Charter (AGENTS.md)

## Purpose

The shared, dependency-free position vocabulary used across Lini (positions, bias, offset
newtypes). It owns NO rope, NO GPUI, NO I/O — only pure value types. Unit *conversion* logic
(which needs the rope) lives in `text`, not here.

Plus pure latency value types (`DurationNanos`, `LatencyHistogram`) — deterministic aggregation
only; the clock is injected by callers, so `core` stays pure.

## Public API contract

`Point { row, col }` (`col` = byte offset within the line), `Bias { Left, Right }`, and the offset
newtypes `ByteOffset`, `CharOffset`, `Utf16Offset`. All are `Copy` value types. Nothing else is `pub`.

`DurationNanos(u64)` and `LatencyHistogram` (`new`, `record`, `percentile`, `merge`, `count`) —
log-bucketed, clock-free.

`ColdStart` — the main→first-paint latency recorder (R3, informational). Pure: the caller
injects the measured `DurationNanos`; records one cold-start sample into a `LatencyHistogram`.
No CI gate in Phase 5.1 (Phase 6 owns the hard gate).

`StyleId(u32)` (+ `StyleId::DEFAULT` = 0 = unstyled) — a theme-agnostic style handle; `syntax`
produces them (grammar capture → `StyleId`), `config` resolves them to concrete styles (spec D6).
No new dependency (still L0).

## Allowed dependencies

None. `core` is layer L0 and depends on no other crate (internal or external) in Phase 1.

## Invariants

- Pure value types only; no rope, no GPUI, no I/O.
- No unit *conversion* logic here — conversions need the rope and live in `text`'s single conversion site.
- No clock reads: `core` never calls `Instant::now()`, `SystemTime::now()`, or any random source.
  Latency types accept already-measured `DurationNanos` from callers, keeping this crate headlessly
  testable and deterministic.

## Patterns

Small `Copy` structs/enums with derived traits (`Debug, Clone, Copy, PartialEq, Eq, Hash`, plus `Ord`
where a total order is meaningful, e.g. `Point`). `Hash` is derived on all position newtypes and `Bias`
to enable their use as `HashMap`/`HashSet` keys without manual impls (mirrors `StyleId`'s derive set).

## Anti-patterns

- Do NOT add rope / GPUI / I/O dependencies.
- Do NOT add unit-conversion functions (those belong in `text`).

## How to extend

Position/geometry vocabulary additions go here as pure types. See `docs/workflows/add-a-crate.md`.

## Tests

Unit tests beside the types (e.g. `Point` ordering). Coverage ≥90% (the gate activates with this crate).

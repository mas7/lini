# Phase 0 / 0.5 / 1 Review — governance scaffold + `core`/`text` editor core

**Date:** 2026-06-20 · **Scope:** everything merged to `main` through PR #4 (`2d9de85`):
the governance scaffold (Phase 0/0.5) and `crates/core` + `crates/text` (Phase 1).
**Method:** 7 adversarial review dimensions over the real source; every critical/high/medium
finding independently re-checked by a separate refuter; a real local gate run; the three
load-bearing findings re-verified by hand against the source.

## Build gate — GREEN (verified, not trusted)

A reviewer ran `cargo clean -p lini-core -p lini-text -p xtask` (451 MB / 11 365 files purged) to
defeat a stale cache, then each gate step individually with explicit exit codes:

| Step | Result |
|---|---|
| `cargo fmt --all --check` | pass, no diff |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass, 0 warnings (fresh recompile) |
| `cargo test --workspace` | pass, **61 tests**, 0 failed, 0 ignored |
| `cargo xtask preflight` | `preflight: ok` |

Not re-run (CI-only): `build`, `commit-lint`, `coverage` (the ≥90 % gate), `xtask book`. So
fmt+clippy+test+preflight are certified green; the full CI superset is not.

## Strengths (keep — these are the cornerstone wins)

- **The Constitution is exemplary.** Every rule it states is mechanically enforced; the crate index,
  charters, and playbook index match disk byte-for-byte. Charter section validation is level-agnostic
  and fence-aware; index↔disk reconciliation is bidirectional with duplicate detection.
- **The `ChangeSet` compose two-cursor merge is correct and proptest-proven** — the hardest algorithm
  in the repo. `invert` round-trips (incl. multibyte); `map_pos` is monotonic under both biases.
- **`Snapshot` is a genuine O(1) Arc-shared immutable clone**; undo coalescing is **deterministic and
  origin-only** (no wall-clock); `byte↔point` conversion is O(log n) via the rope line index.
- **Tests use independent oracles and hard Unicode** (motion vs `unicode-segmentation`); the hook's
  path-confusion suite is thorough; the `Anchor` deferral is honestly and consistently documented;
  `core::position` matches its charter exactly.
- **The refuter killed a false positive** (`test-quality T1` claimed an uncommitted `mod probe`; no
  such module exists and the tree is clean) — the adversarial gate works.

## Confirmed CRITICAL

### C1 — Every edit rebuilds the whole rope: O(n)/keystroke, O(n²)/session
`crates/text/src/change.rs:67-82` (`apply`) and `:124-147` (`invert`) do
`let src: String = rope.chunks().collect()` then `Rope::from_str(&out)`. ropey's incremental
`insert`/`remove` are **never** called anywhere in the crate (`grep` confirmed). This runs through the
single chokepoint `Buffer::apply` (`buffer.rs:171,178`) on every keystroke; `invert` slurps the whole
old rope again for every history-recording edit. A 1 MB file copies ~1 MB **three times** per char.
**Defeats cornerstone #1 and makes Phase 2's "120 Hz on a large file" gate unreachable.** The bench
(`benches/edits.rs`) hides it by only growing from empty (~1 KB).
→ Rewrite `apply` to mutate incrementally (clone the O(1)-shared rope, then `insert`/`remove` by
section at running offsets); slice `invert` only for the actual removed runs. Add a bench that inserts
one char into a pre-loaded ~1 MB buffer.

### C2 — `compose`/`invert` preconditions are `debug_assert!`-only → silent release corruption
`change.rs:151` and `:125` guard the keystone preconditions with `debug_assert_eq!`, stripped in
release. Empirically (driven in `--release`): a length-mismatched `compose` **silently drops an
insertion** and returns `Ok`-shaped garbage — no panic. `compose` is `pub` and reached by history
coalescing. The one chokepoint that must never corrupt the document has its core invariant enforced
only in debug.
→ Make the preconditions fail in all builds — return `Result<_, TextError>` (matches the `thiserror`
discipline and `Buffer::apply`'s existing `LengthMismatch`). Add a proptest feeding mismatched
change-sets that asserts an error, not a silent `Ok`.

## Confirmed HIGH

| # | Finding | Location |
|---|---|---|
| H1 | **Caret doesn't follow typed text** — `SelectionRange::map` maps both anchor and head with `Bias::Left`; with `map_pos`'s `Left => new`, an insert at the caret leaves it *before* the text. | `selection.rs:34-40` |
| H2 | **Out-of-range conversions** panic inside ropey (`byte_to_point`/`char_to_byte`/`byte_to_utf16`) or silently return garbage (`point_to_byte` ignores line length) — no bounds handling at the single conversion site. | `buffer.rs:75-107` |
| H3 | **No char-boundary validation** in the edit path — `apply` does `&src[old..old+n]`; a Keep/Remove boundary mid-multibyte (e.g. from a UTF-16/search offset) panics the editor. `Buffer::apply` validates only total length. | `change.rs:67-82`, `buffer.rs:161-168` |
| H4 | **`Snapshot` ships read-only** — the six conversions are implemented only on `Buffer`, so the off-thread *convert* use case Snapshot exists for (and Phase 2's IME/click→byte mapping needs) is impossible. Charter + spec both promise "read + convert". | `buffer.rs` Snapshot impl |
| H5 | **Layering checker is coarse** — reduces each crate to one integer and only asserts `to_layer < from_layer`, so the Constitution's per-crate arrows (`editor→fs`, `search→text`, `syntax→config`) pass preflight despite being forbidden. | `preflight.rs:259-335` |
| H6 | **`[target.*]` and renamed (`package=`) deps evade the layering scan** — only the three top-level dep tables are read, keyed by `lini-` prefix; both are trivial, ungoverned evasions. | `preflight.rs:300-308` |
| H7 | **create-first hook bypassable by case-variant path** (`Crates/…`) on the case-insensitive macOS FS it develops and CI-runs on; the prefix check is case-sensitive `startswith`. | `create-first.sh:25-29` |

## Confirmed / adjusted MEDIUM

- `undo()`/`redo()` mutate `self.rope` directly, **bypassing the `apply` chokepoint** (inverse change
  is correct, but the invariant is literally violated). `buffer.rs`.
- Charter claims the **CRLF invariant is "pinned by tests"** but no such test exists; deleting only the
  `\n` of a `\r\n` yields a lone `\r` unguarded.
- **Read accessors** (`text`/`line`/`byte_slice`) `collect()` to `String`, defeating zero-copy windowed
  reads.
- **No latency/frametime instrumentation** anywhere — and a 3-way doc drift: the umbrella spec + book +
  §10 roadmap say `core` ships it in Phase 1; the Phase-1 spec defers it to Phase 2; the charter
  disowns it. The 8.33 ms gate is unmeasured while the hot path is written.
- Motion primitive **`clip_to_grapheme` silently missing** (Phase-1 design §4.3 lists it) — no impl, no
  deferral note.
- **`redo` and multi-range `Selection` mapping/merge are never proptested**; the `Bias::Left` branch of
  `map_pos` (the branch selection mapping actually uses) is never asserted.
- **Proptests run at the default 256 cases**, not the keystone's claimed 1024.
- `Section` is a fully public enum with public payloads (re-exported), so a downstream crate can
  hand-build malformed change-sets; `replace()` never validates its range.
- create-first matcher **ignores the Bash tool** (shell redirection writes crate files ungoverned); the
  doc↔Cargo drift check is toothless for short crate names; README still says "Status: Phase 0".

## Remediation → Phase 1.5 (chosen: harden before the GPUI shell)

The sequencing decision: **C1 is a Phase 2 blocker, not polish** — 120 Hz typing is impossible on an
O(file-size) `apply`; H1 and H4 surface the moment the GPU shell renders a cursor and wires IME. A
focused Phase 1.5 (mirroring Phase 0.5) hardens `crates/text` and closes the governance holes before
any GPU code. The Phase 1.5 spec and plan are tracked separately under `docs/superpowers/`.

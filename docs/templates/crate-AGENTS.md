# `lini-<name>` — Charter (AGENTS.md)

> Copy this file to `crates/<name>/AGENTS.md` and fill every section. `cargo xtask preflight`
> fails if any `## ` heading below is missing. Keep it in sync with the code (docs-follow-code).

## Purpose

What this crate owns, in one paragraph — and explicitly what it does NOT own.

## Public API contract

The stable public surface (what is `pub` and why). Everything else stays private. Changing this
section is required whenever the public API changes.

## Allowed dependencies

The exact lower-layer crates and external crates this crate may use (mirrors `Cargo.toml`). Adding
a dependency is a reviewed decision and updates this list in the same change.

## Invariants

The truths that must always hold (e.g. unit conversions live only here; never split a CRLF pair).

## Patterns

The idioms to follow in this crate, with pointers to examples.

## Anti-patterns

Explicit "do NOT" rules (e.g. "this crate never calls GPUI").

## How to extend

Links to the relevant `docs/workflows/*.md` playbook(s) for common changes.

## Tests

What must be tested, where the tests live, and the coverage expectation.

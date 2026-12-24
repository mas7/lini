# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

**The binding rules live in [`AGENTS.md`](AGENTS.md) (the Constitution). Read it first.** This file
only orients you; `AGENTS.md` governs.

## What this is

A native, GPU-rendered Rust IDE (GPUI). A Cargo workspace with compiler-enforced layering; a pure,
headless editor core (`text`/`syntax`) and a GPUI shell (`editor`/`workbench`). Design spec:
`docs/superpowers/specs/2026-06-20-lini-core-ide-design.md`.

## Prime Directive

Before editing anything under `crates/<X>/`, read `crates/<X>/AGENTS.md` and the relevant
`docs/workflows/*.md`. If the charter is missing or contradicts the task, or no playbook covers it —
STOP and surface it. Consistency outranks progress.

## Commands

- `cargo xtask check` — the fast local pre-push check (fmt + clippy + test + preflight); CI additionally runs build, commit-lint, coverage, and book.
- `cargo xtask preflight` — governance checks only.
- `cargo xtask new-crate <name>` — scaffold a crate charter-first.
- `cargo xtask book` — build the architecture book.

## Earlier web prototype

The specs mention `design-reference/`, an earlier React/Vite prototype used as a visual reference. It
is not in this repository.

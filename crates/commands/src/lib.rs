//! `lini-commands` — the everything-is-a-command registry, data-driven keymap engine, and
//! `when`-clause evaluator for Lini (spec D5/D6).
//!
//! This crate is **pure and headless** (L2 → core, config). It owns:
//!
//! - A [`CommandRegistry`] that stores command *metadata* (`CommandId`, `title`, optional
//!   [`WhenClause`]) but **no handler closures**. The workbench owns dispatch.
//! - A [`WhenClause`] expression tree and [`ContextKeys`] snapshot that evaluates applicability
//!   in `O(expr)` time, totally and without panicking.
//! - A data-driven [`Keymap`] that parses keymap TOML (fed from `lini-config`) and resolves a
//!   keystroke + context pair to the first matching [`CommandId`].
//!
//! **No GPUI, no I/O, no async.** Types and logic arrive in Tasks 10 (registry + `when`) and
//! 11 (keymap); this stub satisfies the workspace build gate while the charter is reviewed.

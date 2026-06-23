//! `lini-commands` — the everything-is-a-command registry, data-driven keymap engine, and
//! `when`-clause evaluator for Lini (spec D5/D6).
//!
//! This crate is **pure and headless** (L2 → core, config). It owns:
//!
//! - A [`CommandRegistry`] that stores command *metadata* (`CommandId`, `title`, optional
//!   [`WhenClause`]) but **no handler closures**. The workbench owns dispatch.
//! - A [`WhenClause`] expression tree and [`ContextKeys`] snapshot that evaluates
//!   command/keybinding applicability in `O(expr)` time, totally and without panicking.
//! - A data-driven [`Keymap`] that parses layered keymap TOML (fed from `lini-config`) and resolves
//!   a [`Keystroke`] + [`ContextKeys`] pair to the winning [`CommandId`] (last-layer-wins,
//!   `when`-filtered). A bundled default keymap ([`DEFAULT_KEYMAP_TOML`]) enumerates every migrated
//!   binding.
//!
//! **No GPUI, no I/O, no async.** The workbench owns all of those concerns.

// Enforce rustdoc coverage on every public item in this crate (charter invariant 6).
#![deny(missing_docs)]

pub mod command;
pub use command::{Command, CommandId};

pub mod context;
pub use context::ContextKeys;

pub mod registry;
pub use registry::CommandRegistry;

pub mod when;
pub use when::{WhenClause, WhenParseError};

pub mod binding;
pub use binding::{Binding, KeymapError, Keystroke};

pub mod keymap;
pub use keymap::{Keymap, DEFAULT_KEYMAP_TOML};

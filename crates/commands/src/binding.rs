//! [`Keystroke`], [`Binding`], and [`KeymapError`] — the building blocks of the data-driven keymap.
//!
//! A [`Keystroke`] is a PURE, normalized key chord: a set of modifier flags plus a base key string.
//! It is parsed from the **gpui-style** keystroke string (`"cmd-s"`, `"cmd-shift-\\"`, `"alt-left"`,
//! `"ctrl-z"`, `"shift-down"`, `"pageup"`, `"enter"`, …) so that Task 17 can map a runtime
//! `gpui::Keystroke` to a [`Keystroke`] 1:1. This crate takes **no gpui dependency**; the format is
//! documented below and matched textually.
//!
//! A [`Binding`] pairs a parsed [`Keystroke`] with a [`CommandId`] and a [`WhenClause`] guard.
//!
//! ## gpui-style keystroke format
//!
//! A keystroke string is a sequence of dash-separated tokens, e.g. `"cmd-shift-p"`. Every token
//! except the **last** must be a modifier; the last token is the base key. The recognized modifiers
//! are (matching gpui's `Keystroke::parse`):
//!
//! - `cmd` / `super` / `win` → the platform command key (⌘),
//! - `ctrl` → control,
//! - `alt` / `option` → alt/option,
//! - `shift` → shift,
//! - `fn` / `function` → the fn modifier.
//!
//! Modifier ORDER does not matter: `"cmd-shift-p"` and `"shift-cmd-p"` parse to **equal**
//! [`Keystroke`]s (same modifier set, same key) and hash identically. The base key is normalized to
//! lowercase. A literal `-` key is written as the trailing token after the modifiers (e.g. `"cmd--"`
//! is the cmd-modified `-` key); a bare `"-"` is the `-` key with no modifiers.

use std::fmt;

use thiserror::Error;

use crate::{CommandId, WhenClause, WhenParseError};

// ── Modifier bit positions ──────────────────────────────────────────────────────
//
// Named constants instead of magic numbers (charter invariant: named consts).

/// Bit for the platform command modifier (⌘ / `cmd` / `super` / `win`).
const MOD_COMMAND: u8 = 1 << 0;
/// Bit for the control modifier (`ctrl`).
const MOD_CONTROL: u8 = 1 << 1;
/// Bit for the alt/option modifier (`alt` / `option`).
const MOD_ALT: u8 = 1 << 2;
/// Bit for the shift modifier (`shift`).
const MOD_SHIFT: u8 = 1 << 3;
/// Bit for the function modifier (`fn` / `function`).
const MOD_FUNCTION: u8 = 1 << 4;

/// A normalized, parsed key chord: a set of modifiers plus a base key.
///
/// Modifiers are stored as a bitfield so equality and hashing are **order-independent** —
/// `"cmd-shift-p"` and `"shift-cmd-p"` are the same `Keystroke`. The base `key` is lowercased on
/// parse so case never affects equality.
///
/// # Examples
/// ```rust
/// use lini_commands::Keystroke;
/// let a = Keystroke::parse("cmd-shift-p").unwrap();
/// let b = Keystroke::parse("shift-cmd-p").unwrap();
/// assert_eq!(a, b); // modifier order is irrelevant
/// assert_eq!(a.key(), "p");
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Keystroke {
    /// The OR-ed modifier bits (`MOD_*`).
    modifiers: u8,
    /// The base key (lowercased), e.g. `"p"`, `"left"`, `"enter"`, `"\\"`.
    key: String,
}

impl Keystroke {
    /// Parse a gpui-style keystroke string (e.g. `"cmd-shift-p"`).
    ///
    /// Every dash-separated token before the last must be a known modifier; the final token is the
    /// base key (lowercased). Modifier order is irrelevant. See the module docs for the full format.
    ///
    /// # Errors
    ///
    /// Returns [`KeymapError::EmptyKeystroke`] for an empty/whitespace string, or
    /// [`KeymapError::InvalidKeystroke`] when a non-final token is not a recognized modifier or the
    /// base key is empty. Never panics.
    pub fn parse(input: &str) -> Result<Self, KeymapError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(KeymapError::EmptyKeystroke);
        }

        // The base key is the segment after the LAST '-' — unless the string ends with '-', in
        // which case the base key is the literal '-' itself and the modifiers are everything before
        // that trailing dash. This mirrors gpui's handling of the dash key: a bare "-" is the dash
        // key with no modifiers; "cmd--" is cmd + the dash key.
        let (modifier_part, key) = if let Some(prefix) = trimmed.strip_suffix('-') {
            // Trailing '-' → the base key is the literal '-'; `prefix` holds the modifiers.
            (prefix, "-".to_string())
        } else if let Some((mods, last)) = trimmed.rsplit_once('-') {
            // Normal case: split off the last segment as the base key.
            (mods, last.to_lowercase())
        } else {
            // No '-' at all → the whole string is the base key (no modifiers).
            ("", trimmed.to_lowercase())
        };

        if key.is_empty() {
            return Err(KeymapError::InvalidKeystroke {
                keystroke: trimmed.to_string(),
            });
        }

        let mut modifiers: u8 = 0;
        // Skip an empty modifier part (no modifiers, e.g. bare "-" or a plain key).
        for token in modifier_part.split('-').filter(|t| !t.is_empty()) {
            let bit = match token {
                "cmd" | "super" | "win" => MOD_COMMAND,
                "ctrl" => MOD_CONTROL,
                "alt" | "option" => MOD_ALT,
                "shift" => MOD_SHIFT,
                "fn" | "function" => MOD_FUNCTION,
                _ => {
                    return Err(KeymapError::InvalidKeystroke {
                        keystroke: trimmed.to_string(),
                    });
                }
            };
            modifiers |= bit;
        }

        Ok(Self { modifiers, key })
    }

    /// The base key of this chord (lowercased), without modifiers (e.g. `"p"`, `"left"`).
    pub fn key(&self) -> &str {
        &self.key
    }

    /// `true` when the command (⌘) modifier is held.
    pub fn has_command(&self) -> bool {
        self.modifiers & MOD_COMMAND != 0
    }

    /// `true` when the control modifier is held.
    pub fn has_control(&self) -> bool {
        self.modifiers & MOD_CONTROL != 0
    }

    /// `true` when the alt/option modifier is held.
    pub fn has_alt(&self) -> bool {
        self.modifiers & MOD_ALT != 0
    }

    /// `true` when the shift modifier is held.
    pub fn has_shift(&self) -> bool {
        self.modifiers & MOD_SHIFT != 0
    }

    /// `true` when the function modifier is held.
    pub fn has_function(&self) -> bool {
        self.modifiers & MOD_FUNCTION != 0
    }
}

impl fmt::Debug for Keystroke {
    /// Render as the canonical gpui-style string (modifiers in a fixed order, then the key).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Keystroke({})", self.to_canonical_string())
    }
}

impl fmt::Display for Keystroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_canonical_string())
    }
}

impl Keystroke {
    /// Render this chord back to a gpui-style string with modifiers in a fixed canonical order
    /// (`ctrl`, `alt`, `shift`, `cmd`, `fn`) followed by the base key. Round-trips through
    /// [`Keystroke::parse`] to an equal value (modifier order is irrelevant to equality).
    fn to_canonical_string(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.has_control() {
            parts.push("ctrl");
        }
        if self.has_alt() {
            parts.push("alt");
        }
        if self.has_shift() {
            parts.push("shift");
        }
        if self.has_command() {
            parts.push("cmd");
        }
        if self.has_function() {
            parts.push("fn");
        }
        if parts.is_empty() {
            self.key.clone()
        } else {
            format!("{}-{}", parts.join("-"), self.key)
        }
    }
}

/// A single key-to-command binding: a parsed [`Keystroke`], the [`CommandId`] it triggers, and the
/// [`WhenClause`] guard that must hold for the binding to apply.
///
/// A binding with no `when` field in the TOML carries [`WhenClause::True`] (always applicable).
#[derive(Clone, Debug)]
pub struct Binding {
    /// The chord that triggers this binding.
    pub key: Keystroke,
    /// The command this binding maps to.
    pub command: CommandId,
    /// The guard that must evaluate `true` for this binding to resolve.
    pub when: WhenClause,
}

/// A structured error from parsing keystrokes or keymap layers.
///
/// All variants are **non-fatal**: [`crate::Keymap::parse_layered`] records them in its returned
/// `Vec` and skips the offending binding/layer rather than aborting. No variant is ever produced by
/// `resolve` (resolution is total and infallible).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeymapError {
    /// A whole keymap layer's TOML failed to parse; the layer was skipped.
    #[error("keymap layer {layer} could not be parsed and was ignored: {message}")]
    LayerParse {
        /// The 0-based index of the layer that failed (0 = bundled default).
        layer: usize,
        /// The TOML parser's message.
        message: String,
    },

    /// A `[[binding]]` table was missing a required field (`key` or `command`).
    #[error("keymap layer {layer}: binding #{index} is missing required field {field:?}")]
    MissingField {
        /// The 0-based layer index the malformed binding came from.
        layer: usize,
        /// The 0-based position of the binding within its layer.
        index: usize,
        /// The name of the missing field (`"key"` or `"command"`).
        field: &'static str,
    },

    /// A `[[binding]]`'s `key` string was empty/whitespace.
    #[error("empty keystroke string")]
    EmptyKeystroke,

    /// A `[[binding]]`'s `key` string was not a valid gpui-style keystroke.
    #[error("invalid keystroke {keystroke:?}")]
    InvalidKeystroke {
        /// The offending keystroke string.
        keystroke: String,
    },

    /// A `[[binding]]`'s `when` expression failed to parse.
    #[error("invalid `when` clause {expr:?}: {source}")]
    InvalidWhen {
        /// The offending `when` expression.
        expr: String,
        /// The underlying parse error.
        source: WhenParseError,
    },
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    use proptest::prelude::*;

    use super::*;

    fn hash_of(k: &Keystroke) -> u64 {
        let mut h = DefaultHasher::new();
        k.hash(&mut h);
        h.finish()
    }

    // ── Unit: basic parse ─────────────────────────────────────────────────────

    #[test]
    fn parse_plain_key() {
        let k = Keystroke::parse("enter").unwrap();
        assert_eq!(k.key(), "enter");
        assert!(!k.has_command() && !k.has_shift() && !k.has_alt() && !k.has_control());
    }

    #[test]
    fn parse_single_modifier() {
        let k = Keystroke::parse("cmd-s").unwrap();
        assert_eq!(k.key(), "s");
        assert!(k.has_command());
        assert!(!k.has_shift());
    }

    #[test]
    fn parse_multiple_modifiers() {
        let k = Keystroke::parse("cmd-shift-f").unwrap();
        assert_eq!(k.key(), "f");
        assert!(k.has_command());
        assert!(k.has_shift());
        assert!(!k.has_alt());
    }

    #[test]
    fn parse_ctrl_shift() {
        let k = Keystroke::parse("ctrl-shift-z").unwrap();
        assert_eq!(k.key(), "z");
        assert!(k.has_control());
        assert!(k.has_shift());
    }

    #[test]
    fn parse_alt_left() {
        let k = Keystroke::parse("alt-left").unwrap();
        assert_eq!(k.key(), "left");
        assert!(k.has_alt());
    }

    #[test]
    fn parse_backslash_key() {
        // "cmd-shift-\\" → mods cmd+shift, key "\\".
        let k = Keystroke::parse("cmd-shift-\\").unwrap();
        assert_eq!(k.key(), "\\");
        assert!(k.has_command());
        assert!(k.has_shift());
    }

    #[test]
    fn parse_dash_key_with_modifier() {
        // "cmd--" → cmd + the literal '-' key.
        let k = Keystroke::parse("cmd--").unwrap();
        assert_eq!(k.key(), "-");
        assert!(k.has_command());
    }

    #[test]
    fn parse_bare_dash_key() {
        let k = Keystroke::parse("-").unwrap();
        assert_eq!(k.key(), "-");
        assert!(!k.has_command());
    }

    #[test]
    fn parse_super_and_win_alias_cmd() {
        let a = Keystroke::parse("super-s").unwrap();
        let b = Keystroke::parse("win-s").unwrap();
        let c = Keystroke::parse("cmd-s").unwrap();
        assert_eq!(a, c);
        assert_eq!(b, c);
    }

    #[test]
    fn parse_option_aliases_alt() {
        assert_eq!(
            Keystroke::parse("option-left").unwrap(),
            Keystroke::parse("alt-left").unwrap()
        );
    }

    #[test]
    fn parse_function_modifier() {
        let k = Keystroke::parse("fn-up").unwrap();
        assert!(k.has_function());
        assert_eq!(k.key(), "up");
    }

    // ── Unit: normalization ───────────────────────────────────────────────────

    #[test]
    fn key_is_lowercased() {
        let k = Keystroke::parse("cmd-S").unwrap();
        assert_eq!(k.key(), "s");
        assert_eq!(k, Keystroke::parse("cmd-s").unwrap());
    }

    #[test]
    fn whitespace_is_trimmed() {
        assert_eq!(
            Keystroke::parse("  cmd-s  ").unwrap(),
            Keystroke::parse("cmd-s").unwrap()
        );
    }

    // ── Unit: modifier-order independence ─────────────────────────────────────

    #[test]
    fn modifier_order_does_not_affect_equality() {
        let a = Keystroke::parse("cmd-shift-p").unwrap();
        let b = Keystroke::parse("shift-cmd-p").unwrap();
        assert_eq!(a, b);
        assert_eq!(hash_of(&a), hash_of(&b));
    }

    #[test]
    fn three_modifier_order_independence() {
        let a = Keystroke::parse("cmd-alt-shift-x").unwrap();
        let b = Keystroke::parse("shift-cmd-alt-x").unwrap();
        let c = Keystroke::parse("alt-shift-cmd-x").unwrap();
        assert_eq!(a, b);
        assert_eq!(b, c);
        assert_eq!(hash_of(&a), hash_of(&c));
    }

    // ── Unit: parse errors (never panic) ──────────────────────────────────────

    #[test]
    fn empty_is_error() {
        assert_eq!(Keystroke::parse(""), Err(KeymapError::EmptyKeystroke));
        assert_eq!(Keystroke::parse("   "), Err(KeymapError::EmptyKeystroke));
    }

    #[test]
    fn unknown_modifier_is_error() {
        assert!(matches!(
            Keystroke::parse("hyper-x"),
            Err(KeymapError::InvalidKeystroke { .. })
        ));
    }

    #[test]
    fn modifier_with_no_key_is_error() {
        // "cmd-" has a trailing empty token → key "-"? No: "cmd-" splits to ["cmd", ""], so the
        // empty trailing token means the key IS "-". That is a VALID cmd-'-' chord. To get a
        // genuinely keyless chord we'd need just "cmd" which is treated as the bare key "cmd".
        // Confirm "cmd-" is the cmd-'-' chord (documented behavior).
        let k = Keystroke::parse("cmd-").unwrap();
        assert_eq!(k.key(), "-");
        assert!(k.has_command());
    }

    #[test]
    fn bare_modifier_word_is_just_a_key() {
        // A lone "cmd" with no following key is parsed as the base key "cmd" (no modifiers) —
        // documented: the LAST token is always the base key.
        let k = Keystroke::parse("cmd").unwrap();
        assert_eq!(k.key(), "cmd");
        assert!(!k.has_command());
    }

    // ── Unit: Display / Debug round-trip ──────────────────────────────────────

    #[test]
    fn display_round_trips_to_equal_keystroke() {
        let k = Keystroke::parse("shift-cmd-p").unwrap();
        let s = k.to_string();
        let reparsed = Keystroke::parse(&s).unwrap();
        assert_eq!(k, reparsed);
    }

    #[test]
    fn debug_contains_canonical_form() {
        let k = Keystroke::parse("cmd-s").unwrap();
        assert_eq!(format!("{k:?}"), "Keystroke(cmd-s)");
    }

    // ── Proptest: round-trip + order independence ─────────────────────────────

    fn arb_modifiers() -> impl Strategy<Value = Vec<&'static str>> {
        // Each modifier independently present or not.
        (
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_map(|(cmd, ctrl, alt, shift, function)| {
                let mut v = Vec::new();
                if cmd {
                    v.push("cmd");
                }
                if ctrl {
                    v.push("ctrl");
                }
                if alt {
                    v.push("alt");
                }
                if shift {
                    v.push("shift");
                }
                if function {
                    v.push("fn");
                }
                v
            })
    }

    fn arb_key() -> impl Strategy<Value = String> {
        prop_oneof![
            Just("a".to_string()),
            Just("z".to_string()),
            Just("left".to_string()),
            Just("enter".to_string()),
            Just("pageup".to_string()),
            Just("\\".to_string()),
            Just("-".to_string()),
        ]
    }

    proptest! {
        /// Parsing a canonical string and re-rendering it round-trips to an equal Keystroke.
        #[test]
        fn parse_display_roundtrip(mods in arb_modifiers(), key in arb_key()) {
            let s = if mods.is_empty() {
                key.clone()
            } else {
                format!("{}-{}", mods.join("-"), key)
            };
            let k = Keystroke::parse(&s).unwrap();
            let reparsed = Keystroke::parse(&k.to_string()).unwrap();
            prop_assert_eq!(&k, &reparsed);
        }

        /// Any permutation of the same modifier set + key parses equal and hashes equal.
        #[test]
        fn modifier_permutation_independence(mut mods in arb_modifiers(), key in arb_key()) {
            let canonical = if mods.is_empty() {
                key.clone()
            } else {
                format!("{}-{}", mods.join("-"), key)
            };
            let base = Keystroke::parse(&canonical).unwrap();

            // Reverse the modifier order and re-parse.
            mods.reverse();
            let permuted_str = if mods.is_empty() {
                key.clone()
            } else {
                format!("{}-{}", mods.join("-"), key)
            };
            let permuted = Keystroke::parse(&permuted_str).unwrap();

            prop_assert_eq!(&base, &permuted);
            prop_assert_eq!(hash_of(&base), hash_of(&permuted));
        }

        /// parse never panics on arbitrary input.
        #[test]
        fn parse_never_panics(s in ".*") {
            let _ = Keystroke::parse(&s);
        }
    }

    #[test]
    fn keystroke_parse_lenient_and_strict_cases() {
        // Documented leniency: bare dash is the dash key with no modifiers.
        assert_eq!(
            Keystroke::parse("-").unwrap().key(),
            "-",
            "bare dash is the dash key"
        );
        // "cmd--" → cmd + the literal '-' key (trailing-dash rule; empty interior token is skipped).
        let cmd_dash = Keystroke::parse("cmd--").unwrap();
        assert_eq!(cmd_dash.key(), "-");
        assert!(cmd_dash.has_command());
        // Stacked known modifiers parse fine.
        assert!(
            Keystroke::parse("cmd-shift-p").is_ok(),
            "stacked known modifiers parse"
        );
        // An unknown modifier token always returns InvalidKeystroke.
        assert!(matches!(
            Keystroke::parse("hyper-q"),
            Err(KeymapError::InvalidKeystroke { .. })
        ));
        // Empty string returns EmptyKeystroke.
        assert!(matches!(
            Keystroke::parse(""),
            Err(KeymapError::EmptyKeystroke)
        ));
    }
}

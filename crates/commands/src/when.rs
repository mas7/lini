//! [`WhenClause`] — a tiny boolean expression tree for Lini command/keybinding guards.
//!
//! ## Grammar
//!
//! ```text
//! expr   := or_expr
//! or_expr  := and_expr ( '||' and_expr )*
//! and_expr := unary_expr ( '&&' unary_expr )*
//! unary_expr := '!' unary_expr | primary
//! primary  := 'true' | 'false' | identifier | '(' expr ')'
//! identifier := [a-zA-Z_][a-zA-Z0-9_]*
//! ```
//!
//! ## Operator precedence (highest → lowest)
//!
//! 1. `!` (logical NOT)
//! 2. `&&` (logical AND)
//! 3. `||` (logical OR)
//!
//! This matches VS Code's `when`-clause behaviour and standard boolean algebra.
//!
//! ## Evaluation rules
//!
//! - `true` / `false` literals evaluate to their values.
//! - A bare identifier is looked up in [`ContextKeys`]; unknown keys evaluate to `false`.
//! - Compound expressions follow the precedence above.
//! - An **empty or whitespace-only** string parses to [`WhenClause::True`] (always applicable).
//!
//! Evaluation is **total and never panics**; all errors are caught at parse time.
//!
//! [`ContextKeys`]: crate::ContextKeys

use thiserror::Error;

use crate::ContextKeys;

/// Maximum nesting depth the `when`-clause recursive-descent parser will accept.
///
/// Each `!`, `(`, or binary operator pushes one recursion frame; a hostile keymap
/// layer (reachable via a cloned repo's workspace `.lini/`) could otherwise drive
/// the parser to a stack-overflow abort. 64 is far beyond any human-authored guard.
const MAX_WHEN_DEPTH: usize = 64;

/// A structured error returned when [`WhenClause::parse`] encounters a malformed expression.
///
/// The evaluator itself never returns errors; only parsing is fallible.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WhenParseError {
    /// An unexpected character or token was encountered at the given byte position.
    #[error("unexpected token at position {position}: {token:?}")]
    UnexpectedToken {
        /// The 0-based byte offset at which the unexpected token starts.
        position: usize,
        /// The unexpected token string (may be a single character).
        token: String,
    },

    /// The input ended before the expression was complete (e.g. trailing `&&`).
    #[error("unexpected end of input at position {position}")]
    UnexpectedEof {
        /// The byte offset at which input ended.
        position: usize,
    },

    /// A closing parenthesis `)` was expected but not found.
    #[error("missing closing ')' for opening at position {position}")]
    UnclosedParen {
        /// The byte offset of the matching `(`.
        position: usize,
    },

    /// The expression nested deeper than [`MAX_WHEN_DEPTH`]; rejected to bound
    /// parser stack usage against hostile input (a too-deep `when` degrades like
    /// any other invalid `when` rather than overflowing the native stack).
    #[error("expression nests deeper than the limit of {limit} at position {position}")]
    TooDeep {
        /// The byte offset at which the depth limit was exceeded.
        position: usize,
        /// The configured maximum depth ([`MAX_WHEN_DEPTH`]).
        limit: usize,
    },
}

/// A boolean expression tree that guards command/keybinding applicability.
///
/// Parsed once at load time via [`WhenClause::parse`], then evaluated repeatedly
/// against fresh [`ContextKeys`] snapshots via [`WhenClause::eval`].
///
/// ## Operator precedence (highest → lowest)
/// `!` > `&&` > `||`
///
/// An absent `when` field in a command is represented by `None` on [`Command::when`];
/// callers treat that as *always applicable* (equivalent to `WhenClause::True`).
///
/// [`Command::when`]: crate::Command::when
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhenClause {
    /// The literal `true` — always applicable.
    True,
    /// The literal `false` — never applicable.
    False,
    /// A named context key (e.g. `"editorFocused"`).
    ///
    /// Evaluates to the key's current boolean value; unknown keys → `false`.
    Key(String),
    /// Logical NOT: `!inner`.
    Not(Box<WhenClause>),
    /// Logical AND: `left && right`.
    And(Box<WhenClause>, Box<WhenClause>),
    /// Logical OR: `left || right`.
    Or(Box<WhenClause>, Box<WhenClause>),
}

impl WhenClause {
    /// Parse a `when`-clause DSL expression.
    ///
    /// An empty or whitespace-only string is treated as `WhenClause::True` (always
    /// applicable). Any malformed token or incomplete expression yields a
    /// [`WhenParseError`] — parsing never panics.
    ///
    /// # Errors
    ///
    /// Returns [`WhenParseError`] if the expression is syntactically invalid.
    pub fn parse(expr: &str) -> Result<Self, WhenParseError> {
        let trimmed = expr.trim();
        if trimmed.is_empty() {
            return Ok(Self::True);
        }
        let mut parser = Parser::new(trimmed);
        let clause = parser.parse_or()?;
        parser.expect_eof()?;
        Ok(clause)
    }

    /// Evaluate this expression against the given [`ContextKeys`] snapshot.
    ///
    /// This method is **total** — it never panics and never returns an error.
    /// Unknown key names evaluate to `false` (as documented on [`ContextKeys::get`]).
    ///
    /// [`ContextKeys::get`]: crate::ContextKeys::get
    pub fn eval(&self, ctx: &ContextKeys) -> bool {
        match self {
            Self::True => true,
            Self::False => false,
            Self::Key(k) => ctx.get(k),
            Self::Not(inner) => !inner.eval(ctx),
            Self::And(l, r) => l.eval(ctx) && r.eval(ctx),
            Self::Or(l, r) => l.eval(ctx) || r.eval(ctx),
        }
    }
}

// ── Recursive-descent parser ──────────────────────────────────────────────────

/// A zero-copy, character-indexed parser for the `when`-clause DSL.
struct Parser<'a> {
    src: &'a str,
    /// Byte offset of the current position.
    pos: usize,
    /// Current recursive-descent nesting depth (bounded by [`MAX_WHEN_DEPTH`]).
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            depth: 0,
        }
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    /// Skip ASCII whitespace.
    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src.as_bytes()[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    /// Peek at the byte at the current position without advancing.
    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.src.as_bytes().get(self.pos).copied()
    }

    /// Attempt to consume the given ASCII literal; returns `true` on success.
    fn eat_str(&mut self, s: &str) -> bool {
        self.skip_ws();
        if self.src[self.pos..].starts_with(s) {
            self.pos += s.len();
            true
        } else {
            false
        }
    }

    /// Assert that all remaining non-whitespace input has been consumed.
    fn expect_eof(&mut self) -> Result<(), WhenParseError> {
        self.skip_ws();
        if self.pos == self.src.len() {
            Ok(())
        } else {
            let token = self.src[self.pos..]
                .chars()
                .next()
                .map(|c| c.to_string())
                .unwrap_or_default();
            Err(WhenParseError::UnexpectedToken {
                position: self.pos,
                token,
            })
        }
    }

    /// Enter one recursion level, returning [`WhenParseError::TooDeep`] past the bound.
    ///
    /// Every recursive grammar rule (`parse_or`/`parse_and`/`parse_unary`) calls this
    /// on entry and [`Parser::leave`] before returning `Ok`. Because `(` recurses back
    /// into `parse_or` and `!` self-recurses into `parse_unary`, BOTH paren-nesting and
    /// `!`-chains are counted — neither can grow the native stack without bound.
    fn enter(&mut self) -> Result<(), WhenParseError> {
        self.depth += 1;
        if self.depth > MAX_WHEN_DEPTH {
            return Err(WhenParseError::TooDeep {
                position: self.pos,
                limit: MAX_WHEN_DEPTH,
            });
        }
        Ok(())
    }

    /// Leave one recursion level (paired with [`Parser::enter`]).
    fn leave(&mut self) {
        self.depth -= 1;
    }

    // ── Grammar rules (lowest → highest precedence) ───────────────────────────

    /// `or_expr := and_expr ( '||' and_expr )*`
    fn parse_or(&mut self) -> Result<WhenClause, WhenParseError> {
        self.enter()?;
        let mut left = self.parse_and()?;
        while self.eat_str("||") {
            let right = self.parse_and()?;
            left = WhenClause::Or(Box::new(left), Box::new(right));
        }
        self.leave();
        Ok(left)
    }

    /// `and_expr := unary_expr ( '&&' unary_expr )*`
    fn parse_and(&mut self) -> Result<WhenClause, WhenParseError> {
        self.enter()?;
        let mut left = self.parse_unary()?;
        while self.eat_str("&&") {
            let right = self.parse_unary()?;
            left = WhenClause::And(Box::new(left), Box::new(right));
        }
        self.leave();
        Ok(left)
    }

    /// `unary_expr := '!' unary_expr | primary`
    fn parse_unary(&mut self) -> Result<WhenClause, WhenParseError> {
        self.enter()?;
        self.skip_ws();
        if self.pos < self.src.len() && self.src.as_bytes()[self.pos] == b'!' {
            // `!=` is not in the grammar; if the caller writes `!=`, the parser sees `!` (negation)
            // followed by `=` (an identifier character), which errors as an unexpected token —
            // the correct rejection behaviour, no guard needed.
            self.pos += 1; // consume '!'
            let inner = self.parse_unary()?;
            self.leave();
            return Ok(WhenClause::Not(Box::new(inner)));
        }
        let primary = self.parse_primary()?;
        self.leave();
        Ok(primary)
    }

    /// `primary := 'true' | 'false' | identifier | '(' expr ')'`
    fn parse_primary(&mut self) -> Result<WhenClause, WhenParseError> {
        self.skip_ws();

        let b = self
            .peek()
            .ok_or(WhenParseError::UnexpectedEof { position: self.pos })?;

        if b == b'(' {
            let open_pos = self.pos;
            self.pos += 1; // consume '('
            let inner = self.parse_or()?;
            self.skip_ws();
            if self.pos >= self.src.len() || self.src.as_bytes()[self.pos] != b')' {
                return Err(WhenParseError::UnclosedParen { position: open_pos });
            }
            self.pos += 1; // consume ')'
            return Ok(inner);
        }

        if b.is_ascii_alphabetic() || b == b'_' {
            return self.parse_identifier();
        }

        let token = self.src[self.pos..]
            .chars()
            .next()
            .map(|c| c.to_string())
            .unwrap_or_default();
        Err(WhenParseError::UnexpectedToken {
            position: self.pos,
            token,
        })
    }

    /// Parse an identifier and map `true`/`false` to literals.
    fn parse_identifier(&mut self) -> Result<WhenClause, WhenParseError> {
        let start = self.pos;
        while self.pos < self.src.len() {
            let b = self.src.as_bytes()[self.pos];
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let ident = &self.src[start..self.pos];
        match ident {
            "true" => Ok(WhenClause::True),
            "false" => Ok(WhenClause::False),
            other => Ok(WhenClause::Key(other.to_owned())),
        }
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use proptest::prelude::*;

    use super::*;
    use crate::ContextKeys;

    // ── Helpers ───────────────────────────────────────────────────────────────

    fn ctx_with(pairs: &[(&str, bool)]) -> ContextKeys {
        let mut ctx = ContextKeys::new();
        for (k, v) in pairs {
            ctx.set(*k, *v);
        }
        ctx
    }

    fn eval(expr: &str, ctx: &ContextKeys) -> bool {
        WhenClause::parse(expr).expect("valid expr").eval(ctx)
    }

    // ── Unit: literals ────────────────────────────────────────────────────────

    #[test]
    fn literal_true() {
        let ctx = ContextKeys::new();
        assert!(eval("true", &ctx));
    }

    #[test]
    fn literal_false() {
        let ctx = ContextKeys::new();
        assert!(!eval("false", &ctx));
    }

    #[test]
    fn empty_is_true() {
        let ctx = ContextKeys::new();
        assert!(eval("", &ctx));
        assert!(eval("   ", &ctx));
        assert!(eval("\t\n", &ctx));
    }

    // ── Unit: key lookup ──────────────────────────────────────────────────────

    #[test]
    fn known_key_true() {
        let ctx = ctx_with(&[("editorFocused", true)]);
        assert!(eval("editorFocused", &ctx));
    }

    #[test]
    fn known_key_false() {
        let ctx = ctx_with(&[("editorFocused", false)]);
        assert!(!eval("editorFocused", &ctx));
    }

    #[test]
    fn unknown_key_is_false() {
        let ctx = ContextKeys::new();
        assert!(!eval("neverSet", &ctx));
    }

    // ── Unit: NOT ─────────────────────────────────────────────────────────────

    #[test]
    fn not_true() {
        let ctx = ContextKeys::new();
        assert!(!eval("!true", &ctx));
    }

    #[test]
    fn not_false() {
        let ctx = ContextKeys::new();
        assert!(eval("!false", &ctx));
    }

    #[test]
    fn double_not() {
        let ctx = ctx_with(&[("a", true)]);
        assert!(eval("!!a", &ctx));
    }

    // ── Unit: AND / OR ────────────────────────────────────────────────────────

    #[test]
    fn and_tt() {
        let ctx = ctx_with(&[("a", true), ("b", true)]);
        assert!(eval("a && b", &ctx));
    }

    #[test]
    fn and_tf() {
        let ctx = ctx_with(&[("a", true), ("b", false)]);
        assert!(!eval("a && b", &ctx));
    }

    #[test]
    fn or_ft() {
        let ctx = ctx_with(&[("a", false), ("b", true)]);
        assert!(eval("a || b", &ctx));
    }

    #[test]
    fn or_ff() {
        let ctx = ctx_with(&[("a", false), ("b", false)]);
        assert!(!eval("a || b", &ctx));
    }

    // ── Unit: precedence ──────────────────────────────────────────────────────

    /// `a || b && c` must parse as `a || (b && c)`, not `(a || b) && c`.
    #[test]
    fn or_before_and_precedence() {
        // a=false, b=true, c=false → a||(b&&c) = false||(true&&false) = false
        let ctx = ctx_with(&[("a", false), ("b", true), ("c", false)]);
        assert!(!eval("a || b && c", &ctx));

        // a=true, b=true, c=false → a||(b&&c) = true||(false) = true
        let ctx2 = ctx_with(&[("a", true), ("b", true), ("c", false)]);
        assert!(eval("a || b && c", &ctx2));

        // (a || b) && c — uses explicit parens
        // a=true, b=false, c=false → false
        let ctx3 = ctx_with(&[("a", true), ("b", false), ("c", false)]);
        assert!(!eval("(a || b) && c", &ctx3));
    }

    // ── Unit: parentheses ─────────────────────────────────────────────────────

    #[test]
    fn parens_override_precedence() {
        let ctx = ctx_with(&[("a", false), ("b", true), ("c", true)]);
        // a=false, b=true, c=true.
        // (a || b) && c = (false || true) && true = true.
        // This exercises the parenthesised sub-expression path; the precedence
        // difference vs. bare `a || b && c` is demonstrated by `or_before_and_precedence`
        // using values where the two groupings produce different results.
        assert!(eval("(a || b) && c", &ctx));
    }

    #[test]
    fn nested_parens() {
        let ctx = ctx_with(&[("a", true)]);
        assert!(eval("((a))", &ctx));
    }

    // ── Unit: parse errors ────────────────────────────────────────────────────

    #[test]
    fn trailing_and_is_error() {
        assert!(WhenClause::parse("a &&").is_err());
    }

    #[test]
    fn leading_and_is_error() {
        assert!(WhenClause::parse("&& a").is_err());
    }

    #[test]
    fn unclosed_paren_is_error() {
        assert!(WhenClause::parse("(a").is_err());
    }

    #[test]
    fn stray_close_paren_is_error() {
        assert!(WhenClause::parse("a)").is_err());
    }

    #[test]
    fn double_and_op_is_error() {
        // `a &&&& b` — `&&&&` is `&&` then `&&`; second `&&` has no RHS before `b`... actually
        // let's test a truly bad input.
        assert!(WhenClause::parse("a && && b").is_err());
    }

    #[test]
    fn error_is_not_panic() {
        // These must not panic regardless of input.
        let _ = WhenClause::parse("@@@");
        let _ = WhenClause::parse("(((");
        let _ = WhenClause::parse(")))");
        let _ = WhenClause::parse("&&");
        let _ = WhenClause::parse("||");
    }

    // ── Proptests: boolean identities ─────────────────────────────────────────

    proptest! {
        /// De Morgan: `!(a && b) == !a || !b`
        #[test]
        fn de_morgan_and(a in any::<bool>(), b in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            ctx.set("b", b);
            let lhs = eval("!(a && b)", &ctx);
            let rhs = eval("!a || !b", &ctx);
            prop_assert_eq!(lhs, rhs);
        }

        /// De Morgan: `!(a || b) == !a && !b`
        #[test]
        fn de_morgan_or(a in any::<bool>(), b in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            ctx.set("b", b);
            let lhs = eval("!(a || b)", &ctx);
            let rhs = eval("!a && !b", &ctx);
            prop_assert_eq!(lhs, rhs);
        }

        /// Double negation: `!!a == a`
        #[test]
        fn double_negation_identity(a in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            prop_assert_eq!(eval("!!a", &ctx), a);
        }

        /// Excluded middle: `a || !a == true`
        #[test]
        fn excluded_middle(a in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            prop_assert!(eval("a || !a", &ctx));
        }

        /// Non-contradiction: `a && !a == false`
        #[test]
        fn non_contradiction(a in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            prop_assert!(!eval("a && !a", &ctx));
        }

        /// Precedence: `a || b && c == a || (b && c)` for all boolean assignments.
        #[test]
        fn precedence_or_over_and(a in any::<bool>(), b in any::<bool>(), c in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            ctx.set("b", b);
            ctx.set("c", c);
            let without_parens = eval("a || b && c", &ctx);
            let explicit_parens = eval("a || (b && c)", &ctx);
            prop_assert_eq!(without_parens, explicit_parens);
        }

        /// Eval is total: no well-formed expression panics.
        #[test]
        fn eval_is_total(a in any::<bool>(), b in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("a", a);
            ctx.set("b", b);
            // Just call eval; if it panics the test fails.
            let _ = eval("a && b || !a && !b", &ctx);
        }

        /// Unknown keys in a random context always read as false.
        #[test]
        fn unknown_key_false_under_random_context(a in any::<bool>()) {
            let mut ctx = ContextKeys::new();
            ctx.set("knownKey", a);
            // "unknownKey" is never set — must be false.
            prop_assert!(!eval("unknownKey", &ctx));
        }
    }

    // ── Unit: recursion-depth bound (DoS guard) ───────────────────────────────

    #[test]
    fn deep_not_chain_is_err_not_crash() {
        let bomb = "!".repeat(100_000);
        let err = WhenClause::parse(&bomb).expect_err("must reject, not overflow");
        assert!(matches!(err, WhenParseError::TooDeep { .. }), "got {err:?}");
    }

    #[test]
    fn deep_paren_chain_is_err_not_crash() {
        let bomb = "(".repeat(100_000);
        let err = WhenClause::parse(&bomb).expect_err("must reject, not overflow");
        assert!(matches!(err, WhenParseError::TooDeep { .. }), "got {err:?}");
    }

    #[test]
    fn depth_at_limit_still_parses() {
        // Frame accounting for a leading `!`-run: parse_or (1) → parse_and (2) →
        // parse_unary (3) consumes the first `!`, then one more parse_unary frame
        // per additional `!`. So a chain of `k` `!`s reaches depth `3 + k - 1`,
        // and the deepest accepted expression has `k = MAX_WHEN_DEPTH - 3`.
        let at_limit = format!("{}a", "!".repeat(MAX_WHEN_DEPTH - 3));
        assert!(
            WhenClause::parse(&at_limit).is_ok(),
            "depth exactly at the limit must parse"
        );

        // One `!` deeper must be rejected as TooDeep (boundary is exact, not crashy).
        let over_limit = format!("{}a", "!".repeat(MAX_WHEN_DEPTH - 2));
        assert!(
            matches!(
                WhenClause::parse(&over_limit),
                Err(WhenParseError::TooDeep { .. })
            ),
            "one level past the limit must be TooDeep"
        );
    }

    proptest! {
        /// No `when` string — however adversarial — ever panics/overflows the parser.
        #[test]
        fn parse_never_crashes_on_repeated_prefix(n in 0usize..200_000) {
            let bomb = "!".repeat(n);
            let _ = WhenClause::parse(&bomb); // Ok or Err, never a crash.
            let bomb2 = "(".repeat(n);
            let _ = WhenClause::parse(&bomb2);
        }
    }
}

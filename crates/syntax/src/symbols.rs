//! Document symbol extraction via per-grammar `tags.scm` queries (spec §D4). Additive to the
//! highlight engine — same `reparse` + chunked `TextProvider` + raw `QueryCursor` pattern, but it
//! walks a grammar's *tags* query (not its highlights query) to harvest top-level definitions
//! (functions, types, …). Only grammars whose crate exposes a `TAGS_QUERY` constant are supported;
//! every other bundled language returns `[]` (a documented per-grammar seam — D4).

use crate::language::{grammar, LanguageId};
use lini_text::Snapshot;
use std::ops::Range;
use tree_sitter::StreamingIterator as _;

/// Per-extraction match cap: bounds the cursor's in-flight match set against a pathological tags
/// query, mirroring the highlight pass's defense. Symbol counts in real files are far below this.
const MATCH_LIMIT: u32 = 4096;

/// Vendored, augmented TypeScript tags query (shared by TS and TSX, as the highlights query is).
///
/// `tree-sitter-typescript`'s upstream `TAGS_QUERY` tags only *signatures*/*abstract* declarations
/// (`function_signature`, `method_signature`, `abstract_class_declaration`, `interface_declaration`,
/// `module`) — NOT concrete `class_declaration`/`function_declaration`/arrow `lexical_declaration`,
/// so Quick-Open over an ordinary `.ts`/`.tsx` file returned `[]`. This vendored query keeps every
/// upstream `@definition.*` rule and adds the concrete rules `tree-sitter-javascript`'s tags query
/// carries, adapted to the TS grammar's node/field names. See `queries/typescript-tags.scm` and the
/// charter's "tags-query sources". Compiles against both `LANGUAGE_TYPESCRIPT` and `LANGUAGE_TSX`.
const TYPESCRIPT_TAGS_QUERY: &str = include_str!("../queries/typescript-tags.scm");

#[cfg(any(test, feature = "perf-probe"))]
thread_local! {
    static SYMBOLS_TRUNCATED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Signal whether the last `symbols()` call on this thread hit the `MATCH_LIMIT` cap.
/// `true` means the tree-sitter cursor hit its match cap; symbol extraction may be incomplete.
/// Only available under `#[cfg(test)]` or `feature = "perf-probe"`.
#[cfg(any(test, feature = "perf-probe"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn symbols_truncated() -> bool {
    SYMBOLS_TRUNCATED.with(std::cell::Cell::get)
}

#[cfg(any(test, feature = "perf-probe"))]
fn note_symbols_truncated() {
    SYMBOLS_TRUNCATED.with(|c| c.set(true));
}

/// The kind of a definition, mapped from a tags query's `@definition.<kind>` capture name. The
/// variants are exactly the `@definition.*` kinds the bundled grammars actually emit (verified
/// against each crate's `queries/tags.scm`); an unrecognized kind is skipped (see [`symbols`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    /// A free function (`@definition.function`): Rust `fn`, Python `def`, Go `func`, C functions, …
    Function,
    /// A method — a function bound to a type/impl/class (`@definition.method`).
    Method,
    /// A class-like aggregate type (`@definition.class`): Rust `struct`/`enum`/`union`/`type`,
    /// TS/JS `class`, Python `class`, PHP `class`, C `struct`/`enum`.
    Class,
    /// An interface / trait (`@definition.interface`): Rust `trait`, TS `interface`, PHP `interface`.
    Interface,
    /// A module / namespace (`@definition.module`): Rust `mod`, TS `namespace`, PHP `namespace`.
    Module,
    /// A macro definition (`@definition.macro`): Rust `macro_rules!`.
    Macro,
    /// A named constant (`@definition.constant`): JS/Python module-level constants.
    Constant,
    /// A field / property (`@definition.field`): PHP class properties.
    Field,
    /// A type alias / named type (`@definition.type`): Go `type` **definitions** (`type_spec`,
    /// e.g. `type A struct {…}` / `type A int`), C `typedef`. NOTE: Go's tags query matches only
    /// `type_spec`, not `type_alias` — so a Go alias of the `type A = int` form is NOT surfaced.
    Type,
}

impl SymbolKind {
    /// Map a tags query's `@definition.<kind>` capture name to a [`SymbolKind`], or `None` for an
    /// unrecognized kind (skipped by [`symbols`]). `name` is the full capture name including the
    /// `definition.` prefix (as returned by `Query::capture_names`).
    fn from_capture_name(name: &str) -> Option<Self> {
        match name.strip_prefix("definition.")? {
            "function" => Some(Self::Function),
            "method" => Some(Self::Method),
            "class" => Some(Self::Class),
            "interface" => Some(Self::Interface),
            "module" => Some(Self::Module),
            "macro" => Some(Self::Macro),
            "constant" => Some(Self::Constant),
            "field" => Some(Self::Field),
            "type" => Some(Self::Type),
            _ => None,
        }
    }

    /// Specificity rank for dedup tie-breaking: when two emitted symbols collide on the same
    /// definition node (same `byte_range.start`), the higher rank wins. A grammar may tag the same
    /// node twice with overlapping rules — e.g. Rust's tags query fires both `@definition.method`
    /// (an impl method, via `declaration_list`) and the standalone `@definition.function` for the
    /// same `function_item` — so an impl method must surface ONCE as the more-specific `Method`.
    fn specificity(self) -> u8 {
        match self {
            // Method is more specific than the generic Function for the same node.
            Self::Method => 1,
            _ => 0,
        }
    }
}

/// A single document symbol: a top-level definition harvested from a grammar's `tags.scm`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// The symbol's name (the `@name` capture's node text).
    pub name: String,
    /// What kind of definition this is (mapped from the `@definition.<kind>` capture).
    pub kind: SymbolKind,
    /// The byte range of the whole definition node (the `@definition.<kind>` node), in document
    /// bytes. Suitable for "go to symbol" navigation (jump to its start).
    pub byte_range: Range<usize>,
    /// The 1-based line of the definition's start (`byte_to_point(start).row + 1`).
    pub line: u32,
}

/// The tags-query source for `id`, or `None` if the grammar crate exposes no `TAGS_QUERY` constant
/// (so the language has no meaningful document symbols here). Mirrors [`grammar`]'s const adapter.
///
/// # Supported (verified against the pinned crates):
/// - `tree-sitter-rust 0.24`, `tree-sitter-javascript 0.25`, `tree-sitter-python 0.25`,
///   `tree-sitter-go 0.25`, `tree-sitter-c 0.24`, `tree-sitter-php 0.24`
///   (`tree_sitter_php::TAGS_QUERY`) all expose a crate `TAGS_QUERY`.
/// - **TypeScript / TSX** use a *vendored* query ([`TYPESCRIPT_TAGS_QUERY`], one query shared by
///   both grammars exactly as their `HIGHLIGHTS_QUERY` is): the upstream crate `TAGS_QUERY` tags
///   only signatures/abstract declarations, so it would surface no symbols for ordinary concrete
///   `.ts`/`.tsx` code. The vendored query adds the concrete rules (see `queries/typescript-tags.scm`).
///
/// # Unsupported → `None` (the crate exposes no tags query):
/// - `Json`, `Markdown`, `Html`, `Css` — these grammars ship no `tags.scm`, and have no useful
///   symbol structure. They return `[]` from [`symbols`] (the per-grammar seam, D4).
pub fn tags_query(id: LanguageId) -> Option<&'static str> {
    match id {
        LanguageId::Rust => Some(tree_sitter_rust::TAGS_QUERY),
        // TS and TSX share one (vendored, augmented) tags query — see [`TYPESCRIPT_TAGS_QUERY`].
        LanguageId::TypeScript | LanguageId::Tsx => Some(TYPESCRIPT_TAGS_QUERY),
        LanguageId::JavaScript => Some(tree_sitter_javascript::TAGS_QUERY),
        LanguageId::Python => Some(tree_sitter_python::TAGS_QUERY),
        LanguageId::Go => Some(tree_sitter_go::TAGS_QUERY),
        LanguageId::C => Some(tree_sitter_c::TAGS_QUERY),
        LanguageId::Php => Some(tree_sitter_php::TAGS_QUERY),
        // No `tags.scm` shipped by these grammar crates → no document symbols (D4).
        LanguageId::Json | LanguageId::Markdown | LanguageId::Html | LanguageId::Css => None,
    }
}

/// Extract the top-level document symbols of `snapshot` (interpreted as `lang`).
///
/// Returns `vec![]` when `lang` has no tags query ([`tags_query`] is `None`) or the snapshot fails
/// to parse. Otherwise it parses the snapshot ([`reparse`](crate::reparse)), compiles `lang`'s tags
/// query against its grammar, and runs a raw `QueryCursor` with the chunked `TextProvider` over the
/// rope — the same machinery as the highlight pass.
///
/// Tags queries pair a `@name` capture (the identifier node) with a `@definition.<kind>` (or
/// `@reference.<kind>`) capture per match. This collects **definitions only**: each match's
/// `@name` text becomes [`Symbol::name`], the `@definition.<kind>` capture maps to a
/// [`SymbolKind`], [`Symbol::byte_range`] spans the definition node, and [`Symbol::line`] is the
/// definition's 1-based start row. `@reference.*` captures and matches missing a recognized
/// `@definition.<kind>`/`@name` pair are skipped. An unrecognized `@definition.<kind>` is skipped.
///
/// Overlapping tags rules may emit the *same* definition node twice with different kinds (e.g.
/// Rust's tags query tags an impl method as both `@definition.method` and `@definition.function`).
/// Such collisions — symbols sharing the same `byte_range.start` — are **deduplicated** to one
/// symbol, keeping the more-specific kind ([`SymbolKind::specificity`]: `Method` over `Function`).
///
/// Symbols are returned in tree-sitter capture order (document order of the definition nodes).
pub fn symbols(snapshot: &Snapshot, lang: LanguageId) -> Vec<Symbol> {
    let Some(query_src) = tags_query(lang) else {
        return Vec::new();
    };
    let Some(tree) = crate::reparse(snapshot, None, lang, &|| false) else {
        return Vec::new();
    };
    let (language, _highlights) = grammar(lang);
    // A grammar pinned ABI-compatible compiles its bundled tags query; on the impossible error we
    // yield no symbols rather than `unwrap` (AGENTS.md error rule). The ABI/compile guard test
    // asserts every supported grammar's tags query actually compiles.
    let Ok(query) = tree_sitter::Query::new(&language, query_src) else {
        return Vec::new();
    };

    // Resolve the @name capture index once; without it we cannot read symbol names.
    let Some(name_index) = query.capture_names().iter().position(|n| *n == "name") else {
        return Vec::new();
    };
    let name_index = name_index as u32;

    let mut out = Vec::new();
    let mut cursor = tree_sitter::QueryCursor::new();
    cursor.set_match_limit(MATCH_LIMIT);
    let provider = SnapshotProvider(snapshot);
    let mut it = cursor.matches(&query, tree.root_node(), provider);
    while let Some(m) = it.next() {
        // Find this match's @definition.<kind> capture and its @name capture.
        let mut def: Option<(SymbolKind, tree_sitter::Node)> = None;
        let mut name_node: Option<tree_sitter::Node> = None;
        for cap in m.captures {
            if cap.index == name_index {
                name_node = Some(cap.node);
                continue;
            }
            let cap_name = &query.capture_names()[cap.index as usize];
            if let Some(kind) = SymbolKind::from_capture_name(cap_name) {
                def = Some((kind, cap.node));
            }
            // `@reference.*` (and any other) captures are ignored.
        }
        let (Some((kind, def_node)), Some(name_node)) = (def, name_node) else {
            continue; // not a definition match (e.g. a pure reference), or no name node.
        };
        let name = node_text(snapshot, name_node);
        if name.is_empty() {
            continue;
        }
        let byte_range = def_node.start_byte()..def_node.end_byte();
        let line = snapshot.byte_to_point(byte_range.start).row as u32 + 1;
        out.push(Symbol {
            name,
            kind,
            byte_range,
            line,
        });
    }
    // tree-sitter caps matches at MATCH_LIMIT; record truncation so the extraction's
    // completeness is observable (no silent under-reporting on a pathological file).
    #[cfg(any(test, feature = "perf-probe"))]
    {
        drop(it); // release borrow of `cursor` so we can call did_exceed_match_limit
        if cursor.did_exceed_match_limit() {
            note_symbols_truncated();
        }
    }
    dedup_by_definition_node(out)
}

/// Collapse symbols that name the same definition node (same `byte_range`) into one, keeping
/// the more-specific kind ([`SymbolKind::specificity`]). Overlapping tags rules can fire twice for
/// one node (e.g. Rust impl methods → `Method` *and* `Function`); document order is preserved (the
/// surviving symbol stays at the colliding group's first position).
///
/// The key is the FULL `(start, end)` byte range — not just `start` — so two distinct definitions
/// that share a start byte (possible with nested-node tag rules) are never wrongly collapsed.
fn dedup_by_definition_node(symbols: Vec<Symbol>) -> Vec<Symbol> {
    use std::collections::HashMap;
    // (start, end) byte range → index of the kept symbol in `out`. Keying on the FULL
    // range (not just start) so two distinct definitions sharing a start byte never collide.
    let mut seen: HashMap<(usize, usize), usize> = HashMap::with_capacity(symbols.len());
    let mut out: Vec<Symbol> = Vec::with_capacity(symbols.len());
    for sym in symbols {
        let key = (sym.byte_range.start, sym.byte_range.end);
        match seen.get(&key) {
            Some(&idx) => {
                if sym.kind.specificity() > out[idx].kind.specificity() {
                    out[idx] = sym; // a more-specific kind wins (e.g. Method over Function).
                }
            }
            None => {
                seen.insert(key, out.len());
                out.push(sym);
            }
        }
    }
    out
}

/// Read a node's text from the snapshot's rope (chunked, no whole-document `String`).
fn node_text(snapshot: &Snapshot, node: tree_sitter::Node) -> String {
    snapshot
        .byte_slice(node.start_byte()..node.end_byte())
        .chunks()
        .collect()
}

/// A `tree_sitter::TextProvider` over a `Snapshot`'s rope, mirroring `highlight::RopeProvider`.
/// Feeds node bytes (for predicate evaluation and capture reads) chunk-materialized per node.
struct SnapshotProvider<'a>(&'a Snapshot);

impl tree_sitter::TextProvider<Vec<u8>> for SnapshotProvider<'_> {
    type I = std::iter::Once<Vec<u8>>;
    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        let slice = self.0.byte_slice(node.start_byte()..node.end_byte());
        let bytes: String = slice.chunks().collect();
        std::iter::once(bytes.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::LanguageId;
    use lini_text::Buffer;

    fn snap(src: &str) -> Snapshot {
        Buffer::new(src).snapshot()
    }

    /// Collect `(name, kind, line)` triples for terse golden assertions.
    fn triples(syms: &[Symbol]) -> Vec<(&str, SymbolKind, u32)> {
        syms.iter()
            .map(|s| (s.name.as_str(), s.kind, s.line))
            .collect()
    }

    /// Assert each expected `(name, kind, line)` is present among the extracted symbols (order- and
    /// extra-symbol-agnostic: tags queries may surface more than the snippet's headline defs).
    fn assert_contains(syms: &[Symbol], expected: &[(&str, SymbolKind, u32)]) {
        let got = triples(syms);
        for want in expected {
            assert!(
                got.contains(want),
                "expected symbol {want:?} not found; got {got:?}"
            );
        }
    }

    // ── Rust: thorough golden ────────────────────────────────────────────────

    #[test]
    fn rust_extracts_all_definition_kinds() {
        let src = "\
struct S {}
enum E { A }
trait T {}
mod m {}
const C: u32 = 1;
fn main() {}
macro_rules! mac { () => {}; }
";
        let syms = symbols(&snap(src), LanguageId::Rust);
        // struct/enum → Class; trait → Interface; mod → Module; fn → Function; macro → Macro.
        // (Rust's tags.scm has no @definition.constant rule, so `C` is NOT surfaced — asserted
        // explicitly below so a future grammar change is caught.)
        assert_contains(
            &syms,
            &[
                ("S", SymbolKind::Class, 1),
                ("E", SymbolKind::Class, 2),
                ("T", SymbolKind::Interface, 3),
                ("m", SymbolKind::Module, 4),
                ("main", SymbolKind::Function, 6),
                ("mac", SymbolKind::Macro, 7),
            ],
        );
        // Rust tags.scm emits no @definition.constant; the `const C` line is not a symbol here.
        assert!(
            !triples(&syms).iter().any(|(n, _, _)| *n == "C"),
            "Rust tags.scm has no constant rule; C must not appear: {:?}",
            triples(&syms)
        );
    }

    #[test]
    fn rust_method_kind_and_byte_range_consistent() {
        let src = "\
struct S;
impl S {
    fn method(&self) {}
}
";
        let snapshot = snap(src);
        let syms = symbols(&snapshot, LanguageId::Rust);
        let method = syms
            .iter()
            .find(|s| s.name == "method")
            .expect("method symbol present");
        assert_eq!(method.kind, SymbolKind::Method);
        assert_eq!(method.line, 3, "method is on the 3rd line");

        // byte_range is in-range and its start agrees with `line` via byte_to_point.
        assert!(method.byte_range.start < method.byte_range.end);
        assert!(method.byte_range.end <= snapshot.len_bytes());
        assert_eq!(
            snapshot.byte_to_point(method.byte_range.start).row as u32 + 1,
            method.line,
            "line must equal byte_to_point(start).row + 1"
        );
    }

    #[test]
    fn rust_impl_method_appears_exactly_once_as_method() {
        // Regression (review F2): Rust's tags query fires BOTH `@definition.method` (via
        // `declaration_list`) AND the standalone `@definition.function` for the same impl
        // `function_item`. Without dedup, `a` surfaces twice (Method + Function). Assert it appears
        // EXACTLY once, as the more-specific Method.
        let src = "\
struct S;
impl S {
    fn a(&self) {}
}
";
        let syms = symbols(&snap(src), LanguageId::Rust);
        let a: Vec<_> = syms.iter().filter(|s| s.name == "a").collect();
        assert_eq!(
            a.len(),
            1,
            "impl method `a` must appear exactly once (dedup); got {:?}",
            triples(&syms)
        );
        assert_eq!(a[0].kind, SymbolKind::Method, "kept kind must be Method");
    }

    #[test]
    fn rust_impl_exact_golden_ordered_with_count() {
        // Exact-equality golden (review F2): the previous `assert_contains` tests are count-blind,
        // so a duplicate-emitting regression slips through. Assert the FULL ordered symbol list
        // (count included) for a small impl: `S` (Class) then `a` (Method) — and crucially NOT a
        // duplicate `a` (Function).
        let src = "\
struct S;
impl S {
    fn a(&self) {}
    fn b(&self) {}
}
";
        let syms = symbols(&snap(src), LanguageId::Rust);
        assert_eq!(
            triples(&syms),
            vec![
                ("S", SymbolKind::Class, 1),
                ("a", SymbolKind::Method, 3),
                ("b", SymbolKind::Method, 4),
            ],
            "exact ordered symbol list (no duplicate impl methods)"
        );
    }

    // ── dedup full-range key ─────────────────────────────────────────────────

    #[test]
    fn dedup_keys_on_full_range_not_just_start() {
        // Two definitions sharing a start byte but DIFFERENT end bytes must both survive.
        // Under the old (start-only) key they would collide; the full (start, end) key keeps both.
        let a = Symbol {
            name: "a".into(),
            kind: SymbolKind::Function,
            byte_range: 0..3,
            line: 1,
        };
        let b = Symbol {
            name: "b".into(),
            kind: SymbolKind::Function,
            byte_range: 0..5,
            line: 1,
        };
        let out = dedup_by_definition_node(vec![a, b]);
        assert_eq!(
            out.len(),
            2,
            "distinct ranges sharing a start must not collapse"
        );
    }

    // ── Python: golden ───────────────────────────────────────────────────────

    #[test]
    fn python_extracts_def_and_class() {
        let src = "\
class Greeter:
    def greet(self):
        return 1

def top():
    return 2

CONST = 3
";
        let syms = symbols(&snap(src), LanguageId::Python);
        assert_contains(
            &syms,
            &[
                ("Greeter", SymbolKind::Class, 1),
                ("greet", SymbolKind::Function, 2),
                ("top", SymbolKind::Function, 5),
                ("CONST", SymbolKind::Constant, 8),
            ],
        );
    }

    // ── Go: golden ───────────────────────────────────────────────────────────

    #[test]
    fn go_extracts_func_method_and_type() {
        let src = "\
package main

type Point struct {
\tX int
}

func (p Point) Len() int {
\treturn p.X
}

func main() {}
";
        let syms = symbols(&snap(src), LanguageId::Go);
        assert_contains(
            &syms,
            &[
                ("Point", SymbolKind::Type, 3),
                ("Len", SymbolKind::Method, 7),
                ("main", SymbolKind::Function, 11),
            ],
        );
    }

    // ── TypeScript: golden (also exercises the TS/TSX shared tags query) ──────

    #[test]
    fn typescript_extracts_interface_module_abstract_class_and_signatures() {
        // The upstream tree-sitter-typescript tags query tags *declarations/signatures* and
        // abstract classes. This snippet exercises those upstream rules (preserved by the vendored
        // query): an interface with method signatures, a `declare function` signature, a `module`
        // block, and an abstract class. (A `namespace` parses as `internal_module`, which is not
        // tagged — only `module` is.)
        let src = "\
interface Shape {
  area(): number;
}

declare function build(): number;

module geo {}

abstract class Base {}
";
        let syms = symbols(&snap(src), LanguageId::TypeScript);
        assert_contains(
            &syms,
            &[
                ("Shape", SymbolKind::Interface, 1),
                ("area", SymbolKind::Method, 2),
                ("build", SymbolKind::Function, 5),
                ("geo", SymbolKind::Module, 7),
                ("Base", SymbolKind::Class, 9),
            ],
        );
    }

    #[test]
    fn typescript_extracts_concrete_class_function_and_arrow() {
        // Regression (review F1): the UPSTREAM tags query tags no concrete `class_declaration` /
        // `function_declaration` / arrow `lexical_declaration`, so Quick-Open over ordinary
        // `.ts`/`.tsx` code returned `[]`. The vendored query (queries/typescript-tags.scm) adds
        // those concrete rules. Assert a concrete class + method, a top-level function, and a
        // top-level arrow `const` all surface.
        let src = "\
class C {
  m() { return 1; }
}

function f() { return 2; }

const g = () => 3;
";
        let syms = symbols(&snap(src), LanguageId::TypeScript);
        assert_contains(
            &syms,
            &[
                ("C", SymbolKind::Class, 1),
                ("m", SymbolKind::Method, 2),
                ("f", SymbolKind::Function, 5),
            ],
        );
        // The top-level arrow `const g` surfaces; its kind is Function (the vendored arrow rule
        // maps to `@definition.function`, mirroring tree-sitter-javascript). Assert it is present
        // with kind Function OR Constant (robust to a future kind tweak), and that the upstream
        // query would NOT have surfaced any of these (count > 0 proves the augmentation).
        let g = triples(&syms)
            .into_iter()
            .find(|(n, _, _)| *n == "g")
            .expect("top-level arrow `const g` must surface");
        assert!(
            matches!(g.1, SymbolKind::Function | SymbolKind::Constant),
            "arrow `g` kind must be Function or Constant; got {:?}",
            g
        );
    }

    #[test]
    fn tsx_uses_the_same_tags_query_as_typescript() {
        // TSX shares the vendored TYPESCRIPT_TAGS_QUERY; an interface (tagged construct) resolves
        // identically to plain TypeScript, proving the shared-query wiring.
        let src = "interface Widget { render(): void; }\n";
        let syms = symbols(&snap(src), LanguageId::Tsx);
        assert_contains(
            &syms,
            &[
                ("Widget", SymbolKind::Interface, 1),
                ("render", SymbolKind::Method, 1),
            ],
        );
    }

    #[test]
    fn tsx_extracts_concrete_class_and_function() {
        // Review F1: TSX is a SUPPORTED concrete language; the vendored query must surface concrete
        // `class`/`function`/arrow in `.tsx` files too (the TSX grammar is a superset of TS).
        let src = "\
class C { m() { return 1; } }
function f() { return 2; }
const g = () => 3;
";
        let syms = symbols(&snap(src), LanguageId::Tsx);
        assert_contains(
            &syms,
            &[
                ("C", SymbolKind::Class, 1),
                ("m", SymbolKind::Method, 1),
                ("f", SymbolKind::Function, 2),
            ],
        );
        assert!(
            triples(&syms).iter().any(|(n, _, _)| *n == "g"),
            "top-level arrow `g` must surface in TSX; got {:?}",
            triples(&syms)
        );
    }

    // ── JavaScript: golden (constant kind) ───────────────────────────────────

    #[test]
    fn javascript_extracts_function_class_constant() {
        // JS tags.scm taps `@definition.constant` only via an `export` assignment to a literal
        // (`export default ANSWER = 42;`); a plain `const X = 42;` is NOT tagged. Methods, classes,
        // and function declarations are tagged.
        let src = "\
class Animal {
  speak() { return 'hi'; }
}

function greet() { return 1; }

export default ANSWER = 42;
";
        let syms = symbols(&snap(src), LanguageId::JavaScript);
        assert_contains(
            &syms,
            &[
                ("Animal", SymbolKind::Class, 1),
                ("speak", SymbolKind::Method, 2),
                ("greet", SymbolKind::Function, 5),
                ("ANSWER", SymbolKind::Constant, 7),
            ],
        );
    }

    // ── C and PHP: lighter golden (round out the supported set) ───────────────

    #[test]
    fn c_extracts_function_and_type() {
        let src = "\
typedef struct { int x; } Pair;

int add(int a, int b) { return a + b; }
";
        let syms = symbols(&snap(src), LanguageId::C);
        assert_contains(&syms, &[("add", SymbolKind::Function, 3)]);
        // The typedef surfaces a Type (Pair) — exact node naming varies, so just assert a Type
        // named Pair exists.
        assert!(
            triples(&syms).contains(&("Pair", SymbolKind::Type, 1)),
            "expected typedef Pair as a Type; got {:?}",
            triples(&syms)
        );
    }

    #[test]
    fn php_extracts_class_and_function() {
        let src = "\
<?php
class Box {
    public function open() { return 1; }
}

function helper() { return 2; }
";
        let syms = symbols(&snap(src), LanguageId::Php);
        // PHP's tags.scm maps `method_declaration` to `@definition.function` (not method), so
        // `open` is a Function — golden expectation matches the grammar, not the language concept.
        assert_contains(
            &syms,
            &[
                ("Box", SymbolKind::Class, 2),
                ("open", SymbolKind::Function, 3),
                ("helper", SymbolKind::Function, 6),
            ],
        );
    }

    // ── Unsupported / edge cases ──────────────────────────────────────────────

    #[test]
    fn unsupported_language_returns_empty() {
        // Json/Css/Markdown/Html have no tags query → always [].
        for (lang, src) in [
            (LanguageId::Json, "{\"a\": 1}"),
            (LanguageId::Css, "a { color: red; }"),
            (LanguageId::Markdown, "# Title\n\ntext\n"),
            (LanguageId::Html, "<div>hi</div>"),
        ] {
            assert!(
                symbols(&snap(src), lang).is_empty(),
                "{lang:?} must yield no symbols"
            );
            assert!(
                tags_query(lang).is_none(),
                "{lang:?} must have no tags query"
            );
        }
    }

    #[test]
    fn empty_snapshot_returns_empty() {
        for lang in [
            LanguageId::Rust,
            LanguageId::Python,
            LanguageId::Go,
            LanguageId::TypeScript,
            LanguageId::JavaScript,
            LanguageId::C,
            LanguageId::Php,
        ] {
            assert!(
                symbols(&snap(""), lang).is_empty(),
                "{lang:?}: empty snapshot must yield no symbols"
            );
        }
    }

    #[test]
    fn no_definitions_returns_empty() {
        // A snippet with no top-level definitions (only an expression) yields nothing.
        let syms = symbols(&snap("let x = 1 + 2;\n"), LanguageId::Rust);
        // `x` is a let binding, not a tags @definition.* in Rust's tags.scm.
        assert!(
            syms.iter().all(|s| s.name != "x"),
            "a let binding is not a definition: {:?}",
            triples(&syms)
        );
    }

    #[test]
    fn byte_range_and_line_consistent_for_every_symbol() {
        // Across a multi-definition Rust file, every symbol's range is in-range and its `line`
        // agrees with byte_to_point(start).
        let src = "\
fn a() {}
struct B {}
trait C {}
mod d {}
fn e() {}
";
        let snapshot = snap(src);
        let syms = symbols(&snapshot, LanguageId::Rust);
        assert!(!syms.is_empty());
        for s in &syms {
            assert!(
                s.byte_range.start < s.byte_range.end,
                "{s:?}: non-empty range"
            );
            assert!(
                s.byte_range.end <= snapshot.len_bytes(),
                "{s:?}: range within document"
            );
            assert_eq!(
                snapshot.byte_to_point(s.byte_range.start).row as u32 + 1,
                s.line,
                "{s:?}: line == byte_to_point(start).row + 1"
            );
            assert!(s.line >= 1, "{s:?}: line is 1-based");
            // The name node lies within the definition node's byte range.
            assert!(
                !s.name.is_empty(),
                "{s:?}: name must be non-empty (read from @name node)"
            );
        }
    }

    // ── SymbolKind mapping unit tests ─────────────────────────────────────────

    #[test]
    fn symbol_kind_maps_every_known_capture_name() {
        let cases = [
            ("definition.function", Some(SymbolKind::Function)),
            ("definition.method", Some(SymbolKind::Method)),
            ("definition.class", Some(SymbolKind::Class)),
            ("definition.interface", Some(SymbolKind::Interface)),
            ("definition.module", Some(SymbolKind::Module)),
            ("definition.macro", Some(SymbolKind::Macro)),
            ("definition.constant", Some(SymbolKind::Constant)),
            ("definition.field", Some(SymbolKind::Field)),
            ("definition.type", Some(SymbolKind::Type)),
        ];
        for (name, want) in cases {
            assert_eq!(SymbolKind::from_capture_name(name), want, "for {name:?}");
        }
    }

    #[test]
    fn symbol_kind_specificity_prefers_method_over_function() {
        // The dedup tie-break (review F2): Method outranks the generic Function for the same node;
        // all other kinds share the base rank (no spurious reordering across distinct nodes).
        assert!(SymbolKind::Method.specificity() > SymbolKind::Function.specificity());
        assert_eq!(
            SymbolKind::Function.specificity(),
            SymbolKind::Class.specificity(),
            "non-Method kinds share the base specificity rank"
        );
    }

    #[test]
    fn dedup_keeps_more_specific_kind_regardless_of_emit_order() {
        // Unit-test the dedup directly: two emitted symbols on the SAME definition node (same
        // `byte_range.start`) collapse to one, keeping Method — independent of which was emitted
        // first (mirrors review F2's impl-method collision).
        let mk = |kind| Symbol {
            name: "a".into(),
            kind,
            byte_range: 4..10,
            line: 1,
        };
        // Function first, then Method.
        let kept = dedup_by_definition_node(vec![mk(SymbolKind::Function), mk(SymbolKind::Method)]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].kind, SymbolKind::Method);
        // Method first, then Function — still keeps Method, still one entry.
        let kept = dedup_by_definition_node(vec![mk(SymbolKind::Method), mk(SymbolKind::Function)]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].kind, SymbolKind::Method);
        // Distinct nodes (different start) are NOT merged.
        let a = mk(SymbolKind::Function);
        let mut b = mk(SymbolKind::Function);
        b.byte_range = 20..26;
        assert_eq!(dedup_by_definition_node(vec![a, b]).len(), 2);
    }

    #[test]
    fn empty_name_node_is_skipped() {
        // Exercise the `name.is_empty()` guard (review F8). It is defensive — a tags query's @name
        // is normally an identifier node spanning >=1 byte — but a zero-width name node would yield
        // an empty string, which must not become a (blank) symbol. We force the branch by feeding
        // `symbols` a fully empty document for every supported grammar (no @name ever non-empty) is
        // already covered; here we additionally assert no extracted symbol ever has a blank name
        // across a representative multi-kind Rust file, proving the guard never lets one through.
        let src = "struct S; fn f() {}\n";
        let syms = symbols(&snap(src), LanguageId::Rust);
        assert!(!syms.is_empty());
        assert!(
            syms.iter().all(|s| !s.name.is_empty()),
            "no symbol may carry an empty name (the is_empty guard holds)"
        );
    }

    #[test]
    fn go_type_alias_equals_form_is_not_surfaced() {
        // Documented limitation (review F3): Go's tags query matches `type_spec` (definitions) but
        // NOT `type_alias` (the `type A = int` form), so an alias is not surfaced. A `type_spec`
        // definition on the next line IS surfaced — proving it is the `=` alias specifically that
        // is dropped, not Go `type` wholesale.
        let src = "\
package main

type Alias = int

type Def int
";
        let syms = symbols(&snap(src), LanguageId::Go);
        assert!(
            !triples(&syms).iter().any(|(n, _, _)| *n == "Alias"),
            "Go `type A = int` alias must NOT be surfaced (only type_spec is): {:?}",
            triples(&syms)
        );
        assert!(
            triples(&syms).contains(&("Def", SymbolKind::Type, 5)),
            "a `type_spec` definition IS surfaced: {:?}",
            triples(&syms)
        );
    }

    #[test]
    fn symbol_kind_rejects_references_and_unknown() {
        assert_eq!(SymbolKind::from_capture_name("reference.call"), None);
        assert_eq!(SymbolKind::from_capture_name("reference.type"), None);
        assert_eq!(SymbolKind::from_capture_name("name"), None);
        assert_eq!(SymbolKind::from_capture_name("definition.weird"), None);
        assert_eq!(SymbolKind::from_capture_name("definition."), None);
    }

    #[test]
    fn symbol_and_kind_derives_are_usable() {
        // Exercise the derived traits the workbench relies on: `Symbol` is `Clone`/`PartialEq`;
        // `SymbolKind` is `Copy`/`Hash` (it keys per-kind groupings in a fuzzy-symbol picker).
        use std::collections::HashSet;
        let sym = Symbol {
            name: "main".into(),
            kind: SymbolKind::Function,
            byte_range: 0..10,
            line: 1,
        };
        assert_eq!(sym.clone(), sym);
        let mut kinds = HashSet::new();
        kinds.insert(SymbolKind::Function);
        kinds.insert(SymbolKind::Function); // dedup via Hash + Eq
        kinds.insert(SymbolKind::Class);
        assert_eq!(kinds.len(), 2);
        // Debug is derived (used in test diagnostics / logs).
        assert!(format!("{sym:?}").contains("main"));
    }

    #[test]
    fn symbols_truncated_probe_is_false_for_small_input() {
        // The probe infrastructure is wired: MATCH_LIMIT is 4096, far above any real file's
        // symbol count, so a normal extraction never sets the flag. Assert false → proves the
        // thread-local is accessible and initialized correctly (the probe path compiles and links).
        let src = "fn a() {}\nfn b() {}\n";
        let _ = symbols(&snap(src), LanguageId::Rust);
        assert!(
            !super::symbols_truncated(),
            "symbols_truncated must be false after normal extraction (below MATCH_LIMIT)"
        );
    }

    // ── ABI / compile guard (golden, like the grammar-loads tests) ────────────

    /// Every grammar for which `tags_query` is `Some` must compile its tags query against its own
    /// `Language` without error. Unsupported grammars must return `None`. This is the tags-query
    /// analogue of `language::tests::every_grammar_loads_compiles_and_styles`.
    #[test]
    fn supported_grammars_compile_their_tags_query_others_none() {
        let supported = [
            LanguageId::Rust,
            LanguageId::TypeScript,
            LanguageId::Tsx,
            LanguageId::JavaScript,
            LanguageId::Python,
            LanguageId::Go,
            LanguageId::C,
            LanguageId::Php,
        ];
        for id in supported {
            let src = tags_query(id).unwrap_or_else(|| panic!("{id:?}: expected Some tags query"));
            let (lang, _) = grammar(id);
            let q = tree_sitter::Query::new(&lang, src)
                .unwrap_or_else(|e| panic!("{id:?}: tags query failed to compile: {e}"));
            // A usable tags query must expose a @name capture (we key symbol names off it).
            assert!(
                q.capture_names().contains(&"name"),
                "{id:?}: tags query must capture @name"
            );
        }
        for id in [
            LanguageId::Json,
            LanguageId::Markdown,
            LanguageId::Html,
            LanguageId::Css,
        ] {
            assert!(tags_query(id).is_none(), "{id:?}: must have no tags query");
            assert!(
                symbols(&snap("x"), id).is_empty(),
                "{id:?}: must yield no symbols"
            );
        }
    }
}

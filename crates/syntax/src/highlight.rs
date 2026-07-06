//! Viewport-first highlighting via a raw `QueryCursor` (NOT `tree-sitter-highlight`) + the per-line
//! token cache (spec §6; brief §3/§4/§6).

use lini_core::StyleId;
use lini_text::Snapshot;
use std::ops::Range;
use std::sync::Arc;
use tree_sitter::StreamingIterator as _;

/// Per-frame match cap (Zed `set_match_limit`): bounds the cursor's in-flight match set, a secondary
/// defense against a pathological query exploding match state within the byte window.
const MATCH_LIMIT: u32 = 64;

/// A flat capture-id → `StyleId` table, built ONCE per (grammar, theme). `get` is O(1); a capture id
/// past the table resolves to `StyleId::DEFAULT`.
#[derive(Clone)]
pub struct HighlightMap(Arc<[StyleId]>);

impl HighlightMap {
    /// Build the table by resolving each capture name (in capture-id order) through `resolve`
    /// (typically `Theme::resolve`). `capture_names` come from `Query::capture_names()`.
    pub fn build(capture_names: &[&str], resolve: impl Fn(&str) -> StyleId) -> Self {
        HighlightMap(capture_names.iter().map(|n| resolve(n)).collect())
    }

    /// The `StyleId` for a capture id (O(1); `DEFAULT` past the end).
    pub fn get(&self, capture_id: usize) -> StyleId {
        self.0.get(capture_id).copied().unwrap_or(StyleId::DEFAULT)
    }
}

/// A run of `len` bytes painted with `style` (run-length, not per-char). Packs into 8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenRun {
    /// The resolved style for this run.
    pub style: StyleId,
    /// The run's byte length on its row.
    pub len: u32,
}

/// Per-visible-row token runs. Row indices are document rows (the editor reads only its visible
/// rows). A row with no entry (off the cached viewport) yields an empty slice when read.
pub struct TokenCache {
    /// `first_row` is the document row of `rows[0]`.
    first_row: usize,
    rows: Vec<Vec<TokenRun>>,
}

impl TokenCache {
    /// The token runs for document `row`. An out-of-cache row returns an empty slice (the editor
    /// then paints one default run — today's plain-text behavior).
    pub fn runs(&self, row: usize) -> &[TokenRun] {
        row.checked_sub(self.first_row)
            .and_then(|i| self.rows.get(i))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// Highlight the rows overlapping `viewport` (a byte range). Runs a raw `QueryCursor` with
/// `set_byte_range` over the (precompiled) highlights `query` (covering the full visible
/// viewport; per-pass cost is bounded by the viewport row count and the degraded-mode guard),
/// walking captures into per-row run lists tagged with `HighlightMap`-resolved `StyleId`s.
/// Captures are clamped at row and capture boundaries; gaps are filled with `StyleId::DEFAULT`
/// runs so each row's runs tile its full glyph byte length.
pub fn highlight(
    tree: &tree_sitter::Tree,
    text: &Snapshot,
    viewport: Range<usize>,
    query: &tree_sitter::Query,
    map: &HighlightMap,
) -> TokenCache {
    let doc_len = text.len_bytes();
    let q_start = viewport.start.min(doc_len);
    // Cover the FULL visible viewport (M3). The row span MUST match what the paint loop
    // renders; a byte cap below `viewport.end` left the lower rows outside the cache, so
    // `runs(row)` returned `&[]` and they painted plain (and never self-healed on scroll).
    // Per-pass cost stays bounded without a separate byte cap: the viewport is intrinsically
    // limited by the display's row count, and a *highlightable* document is already bounded by
    // the degraded-mode guard (≤ MAX_HIGHLIGHT_BYTES total, ≤ MAX_LINE_BYTES per line), so the
    // visible byte span can never exceed the whole (small) document.
    let q_end = viewport.end.max(q_start).min(doc_len);
    let first_row = text.byte_to_point(q_start).row;
    let last_row = text.byte_to_point(q_end.saturating_sub(1).max(q_start)).row;
    let row_count = last_row + 1 - first_row;

    let mut per_row: Vec<Vec<(usize, usize, StyleId)>> = vec![Vec::new(); row_count];

    let mut cursor = tree_sitter::QueryCursor::new();
    cursor.set_byte_range(q_start..q_end);
    cursor.set_match_limit(MATCH_LIMIT);

    let provider = RopeProvider(text);
    let mut it = cursor.captures(query, tree.root_node(), provider);
    // `captures()` yields once PER capture, in document order; `capture_index` selects the relevant
    // capture in this match. Process only that one — re-walking `m.captures` would re-process every
    // capture k times (O(k²)) and break the document-order contract.
    while let Some((m, capture_index)) = it.next() {
        let cap = m.captures[*capture_index];
        let node = cap.node;
        let style = map.get(cap.index as usize);
        if style == StyleId::DEFAULT {
            continue;
        }
        let (mut s, e) = (node.start_byte().max(q_start), node.end_byte().min(q_end));
        while s < e {
            let row = text.byte_to_point(s).row;
            if row < first_row || row >= first_row + row_count {
                break;
            }
            let row_start = text.point_to_byte(lini_core::Point { row, col: 0 });
            // point_to_byte clamps to valid lines, so for the last row of the document
            // asking for row+1 returns the same row's start. Use doc_len instead when on
            // the last row.
            let row_end = if row + 1 < text.len_lines() {
                text.point_to_byte(lini_core::Point {
                    row: row + 1,
                    col: 0,
                })
            } else {
                doc_len
            };
            let span_end = e.min(row_end);
            if span_end == s {
                // empty span — skip to avoid infinite loop (shouldn't happen for valid nodes)
                break;
            }
            per_row[row - first_row].push((s - row_start, span_end - row_start, style));
            s = span_end;
        }
    }

    let rows = per_row
        .into_iter()
        .enumerate()
        .map(|(i, mut caps)| {
            let row = first_row + i;
            let row_start = text.point_to_byte(lini_core::Point { row, col: 0 });
            let row_end = if row + 1 < text.len_lines() {
                text.point_to_byte(lini_core::Point {
                    row: row + 1,
                    col: 0,
                })
            } else {
                doc_len
            };
            let line_len = strip_break_len(text, row, row_end - row_start);
            caps.sort_by_key(|(s, _, _)| *s);
            fill_runs(&caps, line_len)
        })
        .collect();

    TokenCache { first_row, rows }
}

/// Walk possibly-overlapping captures into non-overlapping, gap-filled runs covering
/// `[0, line_len)`. Inner (more-specific, narrower) captures override outer (wider) ones —
/// matching tree-sitter's inner-wins convention. Concretely: captures are sorted widest-first,
/// then painted into a per-byte winner table; narrower captures painted later overwrite the
/// wider ones for their sub-range. The table is then run-length-encoded into `Vec<TokenRun>`.
/// Bytes covered by no capture (gaps) remain `StyleId::DEFAULT`.
///
/// Stale-cache safety: each capture's start/end is clamped to `line_len`; empty/inverted
/// spans are dropped.
fn fill_runs(caps: &[(usize, usize, StyleId)], line_len: usize) -> Vec<TokenRun> {
    if line_len == 0 {
        return Vec::new();
    }

    // Per-byte winner table; DEFAULT for gaps.
    let mut winner = vec![StyleId::DEFAULT; line_len];

    // Sort captures widest-first (descending width); ties preserve input order (stable).
    let mut sorted: Vec<(usize, usize, StyleId)> = caps
        .iter()
        .filter_map(|&(s, e, style)| {
            let s = s.min(line_len);
            let e = e.min(line_len);
            if s < e {
                Some((s, e, style))
            } else {
                None
            }
        })
        .collect();
    sorted.sort_by(|a, b| {
        let width_a = a.1 - a.0;
        let width_b = b.1 - b.0;
        width_b.cmp(&width_a) // descending: widest first
    });

    // Paint: later (narrower) captures overwrite earlier (wider) ones → inner wins.
    for (s, e, style) in sorted {
        for cell in &mut winner[s..e] {
            *cell = style;
        }
    }

    // Run-length encode.
    let mut runs = Vec::new();
    let mut i = 0;
    while i < line_len {
        let style = winner[i];
        let start = i;
        while i < line_len && winner[i] == style {
            i += 1;
        }
        runs.push(TokenRun {
            style,
            len: (i - start) as u32,
        });
    }
    runs
}

/// The maximum byte length of any recognised line break (`\r\n` = 2 bytes).
const MAX_LINE_BREAK_BYTES: usize = 2;

/// The line's glyph byte length (its byte span minus a single trailing line break).
///
/// Probes ONLY the final [`MAX_LINE_BREAK_BYTES`] bytes of the row rather than collecting the whole
/// (possibly 32 KiB) line into a `String`. The break is at most `\r\n` (2 bytes); reading a
/// 2-byte tail is sufficient to detect all single-`\n` and `\r\n` terminators.
fn strip_break_len(text: &Snapshot, row: usize, span_len: usize) -> usize {
    if span_len == 0 {
        return 0;
    }
    let line_start = text.point_to_byte(lini_core::Point { row, col: 0 });
    let line_end = line_start + span_len;
    // Read only the last ≤ MAX_LINE_BREAK_BYTES of the row — no full-row allocation. A fixed byte
    // offset can land INSIDE a trailing multibyte codepoint (e.g. a line ending in a 3-byte `─`),
    // and `byte_slice` panics on a range that splits a codepoint. Snap the tail start DOWN to a char
    // boundary first (`byte -> char -> byte` rounds down); this reads at most one extra char (≤ 4
    // bytes). `line_end` is already a char boundary (a line span ends at a line start or EOF).
    let raw_tail_start = line_end
        .saturating_sub(MAX_LINE_BREAK_BYTES)
        .max(line_start);
    let tail_start = text.char_to_byte(text.byte_to_char(raw_tail_start));
    let tail: String = text.byte_slice(tail_start..line_end).chunks().collect();
    let stripped = tail
        .strip_suffix('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .unwrap_or(&tail);
    let break_len = tail.len() - stripped.len();
    span_len.saturating_sub(break_len)
}

/// A `tree_sitter::TextProvider` over a `Snapshot`'s rope. Returns the node's bytes for predicate
/// evaluation (`#eq?`/`#match?`). Used when a pre-materialised byte vec is not available.
struct RopeProvider<'a>(&'a Snapshot);

impl tree_sitter::TextProvider<Vec<u8>> for RopeProvider<'_> {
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
    use crate::{grammar, reparse, LanguageId};
    use lini_core::StyleId;
    use lini_text::Buffer;

    /// A resolver that gives every distinct capture name a distinct non-default StyleId, so the
    /// golden test asserts run *structure* without depending on a theme.
    fn capture_resolver<'a>(names: &'a [&'a str]) -> impl Fn(&str) -> StyleId + 'a {
        move |name: &str| match names.iter().position(|n| *n == name) {
            Some(i) => StyleId((i + 1) as u32), // +1: 0 is reserved for DEFAULT
            None => StyleId::DEFAULT,
        }
    }

    #[test]
    fn highlight_map_build_and_get() {
        let names = ["keyword", "function"];
        let map = HighlightMap::build(&names, |n| {
            if n == "keyword" {
                StyleId(1)
            } else {
                StyleId::DEFAULT
            }
        });
        assert_eq!(map.get(0), StyleId(1)); // capture id 0 = "keyword"
        assert_eq!(map.get(1), StyleId::DEFAULT); // "function" unmapped
        assert_eq!(map.get(999), StyleId::DEFAULT); // past the end
    }

    #[test]
    fn rust_keyword_run_is_styled_over_a_viewport() {
        let src = "fn main() {}";
        let snap = Buffer::new(src).snapshot();
        let tree = reparse(&snap, None, LanguageId::Rust, &|| false).unwrap();
        let (lang, query_src) = grammar(LanguageId::Rust);
        let query = tree_sitter::Query::new(&lang, query_src).unwrap();
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, capture_resolver(&names));

        let cache = highlight(&tree, &snap, 0..src.len(), &query, &map);
        let row0 = cache.runs(0);
        // The "fn" keyword is the first token; its run must carry a non-default style and the
        // run lengths must cover the whole line.
        assert!(!row0.is_empty());
        let total: u32 = row0.iter().map(|r| r.len).sum();
        assert_eq!(total as usize, src.len());
        assert!(
            row0.iter().any(|r| r.style != StyleId::DEFAULT),
            "at least one styled run"
        );
    }

    /// M3 regression: a viewport spanning more than the old 16 KiB query cap must highlight its
    /// bottom rows. Before the fix, `q_end` was capped at `q_start + 16 KiB`, so rows past
    /// ~16384/line_len fell outside the cache and `runs(row)` returned `&[]` → plain text that
    /// never self-healed on scroll. The cache now covers the full visible viewport.
    #[test]
    fn viewport_beyond_16kib_still_highlights_bottom_rows() {
        // 80 lines of ~338 bytes each → ~27 KiB, well past the old 16 KiB cap (≈ row 48).
        let line = format!("fn {}() {{}}", "x".repeat(330));
        assert!(line.len() > 320, "sanity: each line is long");
        let src = vec![line.as_str(); 80].join("\n");
        assert!(
            src.len() > 16 * 1024,
            "sanity: viewport exceeds the old cap"
        );

        let snap = Buffer::new(&src).snapshot();
        let tree = reparse(&snap, None, LanguageId::Rust, &|| false).unwrap();
        let (lang, query_src) = grammar(LanguageId::Rust);
        let query = tree_sitter::Query::new(&lang, query_src).unwrap();
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, capture_resolver(&names));

        let cache = highlight(&tree, &snap, 0..src.len(), &query, &map);

        // Row 60 (≈ byte 20 340) is well past the old cap row; its `fn` keyword must be styled.
        let row60 = cache.runs(60);
        assert!(
            !row60.is_empty(),
            "row 60 must be in the cache (was empty under the 16 KiB cap)"
        );
        assert!(
            row60.iter().any(|r| r.style != StyleId::DEFAULT),
            "row 60's `fn` keyword must carry a non-default style"
        );
        // And the runs still tile the row exactly.
        let total: u32 = row60.iter().map(|r| r.len).sum();
        assert_eq!(
            total as usize,
            line.len(),
            "row 60 runs must tile its length"
        );
    }

    /// Multi-capture patterns (`println!` fires the 2-capture `macro_invocation` rule; `Vec<u8>` the
    /// multi-capture `type_arguments` rule) exercise the per-capture iteration path the single-capture
    /// golden test misses. Every row's runs must still tile its glyph byte length exactly, across rows.
    #[test]
    fn multi_capture_patterns_tile_each_row_exactly() {
        let src =
            "fn main() {\n    let v: Vec<u8> = Vec::new();\n    println!(\"{}\", v.len());\n}";
        let snap = Buffer::new(src).snapshot();
        let tree = reparse(&snap, None, LanguageId::Rust, &|| false).unwrap();
        let (lang, query_src) = grammar(LanguageId::Rust);
        let query = tree_sitter::Query::new(&lang, query_src).unwrap();
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, capture_resolver(&names));

        let cache = highlight(&tree, &snap, 0..src.len(), &query, &map);
        for (row, line) in src.split('\n').enumerate() {
            let total: u32 = cache.runs(row).iter().map(|r| r.len).sum();
            assert_eq!(
                total as usize,
                line.len(),
                "row {row} runs must tile its glyph length"
            );
        }
        // The macro row carries styled runs (the 2-capture pattern resolved without dropping bytes).
        assert!(cache.runs(2).iter().any(|r| r.style != StyleId::DEFAULT));
    }

    /// Direct unit test for `fill_runs` with a synthetic nested-capture input.
    /// `caps = [(8,14, A), (10,12, B)]` (outer string, inner escape) with `line_len = 14`.
    /// Expected tiling: DEFAULT×8 | A on [8,10) | B on [10,12) | A on [12,14).
    #[test]
    fn fill_runs_nested_inner_overrides_outer() {
        let a = StyleId(1);
        let b = StyleId(2);
        let caps: Vec<(usize, usize, StyleId)> = vec![(8, 14, a), (10, 12, b)];
        let runs = fill_runs(&caps, 14);

        // Tile must sum to line_len exactly.
        let total: u32 = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, 14, "runs must tile [0,14) exactly");

        // Expected (style, len) sequence.
        let expected: &[(StyleId, u32)] = &[
            (StyleId::DEFAULT, 8), // [0,8) gap
            (a, 2),                // [8,10) outer
            (b, 2),                // [10,12) inner wins
            (a, 2),                // [12,14) outer resumes
        ];
        let actual: Vec<(StyleId, u32)> = runs.iter().map(|r| (r.style, r.len)).collect();
        assert_eq!(
            actual, expected,
            "inner capture must override outer in its sub-range"
        );
    }

    /// Direct unit test: two non-nested captures still tile correctly.
    #[test]
    fn fill_runs_non_nested_tiles_correctly() {
        let a = StyleId(1);
        let b = StyleId(2);
        // [2,5) then [7,10) with line_len=12, gap at [0,2), [5,7), [10,12)
        let caps: Vec<(usize, usize, StyleId)> = vec![(2, 5, a), (7, 10, b)];
        let runs = fill_runs(&caps, 12);

        let total: u32 = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, 12, "runs must tile [0,12) exactly");

        let expected: &[(StyleId, u32)] = &[
            (StyleId::DEFAULT, 2), // [0,2)
            (a, 3),                // [2,5)
            (StyleId::DEFAULT, 2), // [5,7)
            (b, 3),                // [7,10)
            (StyleId::DEFAULT, 2), // [10,12)
        ];
        let actual: Vec<(StyleId, u32)> = runs.iter().map(|r| (r.style, r.len)).collect();
        assert_eq!(actual, expected);
    }

    /// Golden test: a string containing an escape sequence (`"a\nb"`) must produce a DISTINCT
    /// styled run at the escape's byte range, not swallow it under the outer string color.
    /// Also verifies exact tiling of the row.
    #[test]
    fn inner_capture_overrides_outer_golden() {
        // `let s = "a\nb";` — the escape \n appears at bytes 10-12 (row-relative) inside the
        // string literal spanning bytes 8-14 (row-relative).
        let src = r#"let s = "a\nb";"#;
        let snap = Buffer::new(src).snapshot();
        let tree = reparse(&snap, None, LanguageId::Rust, &|| false).unwrap();
        let (lang, query_src) = grammar(LanguageId::Rust);
        let query = tree_sitter::Query::new(&lang, query_src).unwrap();
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, capture_resolver(&names));

        let cache = highlight(&tree, &snap, 0..src.len(), &query, &map);
        let row0 = cache.runs(0);

        // Row must tile exactly.
        let total: u32 = row0.iter().map(|r| r.len).sum();
        assert_eq!(total as usize, src.len(), "row must tile its glyph length");

        // Find the style ids for "string" and "string.escape" (or "escape") capture names.
        let string_style = names
            .iter()
            .position(|n| *n == "string")
            .map(|i| StyleId((i + 1) as u32));
        let escape_style = names
            .iter()
            .position(|n| n.contains("escape"))
            .map(|i| StyleId((i + 1) as u32));

        // If both captures exist and are distinct, verify the escape has its own run.
        if let (Some(string_s), Some(escape_s)) = (string_style, escape_style) {
            assert_ne!(
                string_s, escape_s,
                "string and escape must be distinct styles"
            );
            assert!(
                row0.iter().any(|r| r.style == escape_s),
                "escape sub-range must appear as its own styled run (not swallowed by string); \
                 runs: {row0:?}"
            );
        } else {
            // If the Rust grammar doesn't expose both captures, the tiling assertion above is sufficient.
            assert!(
                row0.iter().any(|r| r.style != StyleId::DEFAULT),
                "at least one styled run must exist"
            );
        }
    }

    /// B6: `strip_break_len` must compute the glyph length from a bounded byte tail (≤ 2 bytes),
    /// never by collecting the whole (possibly 32 KiB) row into a `String`. Assert correctness on
    /// the cases that matter: `\n`, `\r\n`, and a row with no trailing break.
    #[test]
    fn strip_break_len_matches_full_row_oracle() {
        // "hello\n" (6 bytes, row 0), "world\r\n" (7 bytes, row 1), "no_break" (8 bytes, row 2)
        let snap = Buffer::new("hello\nworld\r\nno_break").snapshot();
        assert_eq!(strip_break_len(&snap, 0, 6), 5); // "hello\n" → glyph len 5
        assert_eq!(strip_break_len(&snap, 1, 7), 5); // "world\r\n" → glyph len 5
        assert_eq!(strip_break_len(&snap, 2, 8), 8); // "no_break" (no break) → 8
    }

    /// Regression: the trailing-break probe must not split a codepoint. `strip_break_len` reads only
    /// the last ≤ 2 bytes of the row, but a fixed byte offset can land INSIDE a trailing multibyte
    /// char (e.g. a line ending in a 3-byte `─` box-drawing glyph). That made `byte_slice` abort on
    /// the non-unwinding paint path (observed live: `byte_slice(): ... range 11486..11488`). The
    /// tail start is now snapped DOWN to a char boundary. Every row below has its last ≤ 2 bytes
    /// inside a multibyte char: row 0 `─`+`\n`, row 1 `é`+`\n`, row 2 `─` at EOF (no break).
    #[test]
    fn strip_break_len_multibyte_tail_does_not_split_codepoint() {
        let snap = Buffer::new("a─\ncafé\nb─").snapshot();
        assert_eq!(strip_break_len(&snap, 0, 5), 4); // "a─\n" → strip \n → "a─" = 4 bytes
        assert_eq!(strip_break_len(&snap, 1, 6), 5); // "café\n" → strip \n → "café" = 5 bytes
        assert_eq!(strip_break_len(&snap, 2, 4), 4); // "b─" (EOF, no break, mid-char tail) → 4
    }

    #[test]
    fn highlight_handles_multibyte_identifiers() {
        // A string literal containing multi-byte chars: the run byte-lengths must tile
        // the row's full glyph byte length without splitting a codepoint.
        let src = "fn café() { let π = \"naïve ☕\"; }\n";
        let snap = Buffer::new(src).snapshot();
        let tree = reparse(&snap, None, LanguageId::Rust, &|| false).unwrap();
        let (lang, query_src) = grammar(LanguageId::Rust);
        let query = tree_sitter::Query::new(&lang, query_src).unwrap();
        let names: Vec<&str> = query.capture_names().to_vec();
        let map = HighlightMap::build(&names, capture_resolver(&names));
        let cache = highlight(&tree, &snap, 0..src.len(), &query, &map);
        // Row 0's runs must sum to the row's byte length (minus the trailing '\n').
        let row0_bytes = src.find('\n').unwrap();
        let sum: usize = cache.runs(0).iter().map(|r| r.len as usize).sum();
        assert_eq!(sum, row0_bytes, "runs must tile the full multi-byte row");
    }
}

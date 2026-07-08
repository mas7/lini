//! Editor-side visual payload for decorations + per-viewport gather (reuses the quad path).
//!
//! `text::DecorationStore` is pure and style-free. This module holds the `DecorationId` → concrete
//! paint payload side table (`DecorationTable`) and the viewport gather function that produces
//! ready-to-paint `ResolvedSpan`s for the element's quad pass.

use lini_core::DecorationId;
use lini_text::{DecorationStore, Snapshot};
use std::collections::HashMap;
use std::ops::Range;

/// Visual payload for a single `DecorationId`.
///
/// `text` stays pure (no colors). The editor resolves each `DecorationId` to a `DecorationStyle`
/// here, keeping the paint payloads out of the headless core.
#[derive(Debug, Clone, Copy, Default)]
pub struct DecorationStyle {
    /// Background highlight color (rendered as a quad behind the text).
    pub background: Option<gpui::Hsla>,
    /// Color used in the overview ruler / scroll-bar gutter.
    pub overview: Option<gpui::Hsla>,
    /// Color used in the minimap.
    pub minimap: Option<gpui::Hsla>,
}

/// `DecorationId` → `DecorationStyle` side table, owned by the view.
///
/// Separate from `DecorationStore` so the pure `text` crate never sees GPU types.
#[derive(Debug, Clone, Default)]
pub struct DecorationTable(HashMap<DecorationId, DecorationStyle>);

impl DecorationTable {
    /// Register or update the style for a decoration id.
    pub fn set(&mut self, id: DecorationId, s: DecorationStyle) {
        self.0.insert(id, s);
    }

    /// Look up the style for a decoration id.
    pub fn get(&self, id: DecorationId) -> Option<DecorationStyle> {
        self.0.get(&id).copied()
    }
}

/// A decoration span ready to paint: byte range (clipped to the visible window) + resolved style.
pub struct ResolvedSpan {
    /// The byte range within the visible viewport window.
    pub range: Range<usize>,
    /// The resolved paint style.
    pub style: DecorationStyle,
}

/// Return all decoration spans that intersect `visible_bytes`, clipped to that range, with a
/// `background` color. Decorations without a `background` are omitted (they are only used by
/// the overview/minimap paths, not the per-row quad pass).
///
/// The `_snap` parameter is accepted for future use (e.g. converting byte offsets to display
/// columns for line-relative queries); it is currently unused.
pub fn decoration_spans_for_viewport(
    _snap: &Snapshot,
    store: &DecorationStore,
    table: &DecorationTable,
    visible_bytes: Range<usize>,
) -> Vec<ResolvedSpan> {
    store
        .query(visible_bytes.clone())
        .into_iter()
        .filter_map(|d| {
            let style = table.get(d.id)?;
            // Only background-bearing decorations produce a quad here.
            style.background?;
            let a = d.range.start.max(visible_bytes.start);
            let b = d.range.end.min(visible_bytes.end);
            (a < b).then_some(ResolvedSpan { range: a..b, style })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::{Bias, DecorationId};
    use lini_text::{Buffer, Decoration, DecorationStore};

    #[test]
    fn gather_clips_to_viewport_rows() {
        let b = Buffer::new("aaa\nbbb\nccc");
        let snap = b.snapshot();
        let mut store = DecorationStore::default();
        store.insert(Decoration {
            id: DecorationId(1),
            range: 0..2,
            start_bias: Bias::Right,
            end_bias: Bias::Left,
            collapse: false,
        }); // row 0
        let mut table = DecorationTable::default();
        table.set(
            DecorationId(1),
            DecorationStyle {
                background: Some(gpui::hsla(0.0, 0.0, 0.5, 0.3)),
                ..Default::default()
            },
        );
        // Visible bytes cover only row 0 [0,4): the deco is returned.
        let spans = decoration_spans_for_viewport(&snap, &store, &table, 0..4);
        assert_eq!(spans.len(), 1);
        // A window covering only row 2 [8,11) should return nothing.
        assert!(decoration_spans_for_viewport(&snap, &store, &table, 8..11).is_empty());
    }
}

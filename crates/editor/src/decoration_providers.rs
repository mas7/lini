//! Factory functions for building `text::Decoration` slices for well-known decoration kinds.
//!
//! Each provider encapsulates the `DecorationId` allocation strategy for its kind, keeping
//! the id-range bookkeeping out of the view and making the providers unit-testable in isolation.

use lini_core::{Bias, DecorationId};
use lini_text::Decoration;
use std::ops::Range;

/// Base id for occurrence-under-cursor decorations.
///
/// IDs `OCC_ID_BASE..(OCC_ID_BASE + OCC_ID_MAX)` are reserved for occurrence highlights.
/// The view registers a style for each id in this range once at construction time.
pub const OCC_ID_BASE: u32 = 1000;

/// Maximum number of occurrence highlights painted simultaneously.
///
/// Occurrences beyond this limit are silently dropped — the range is bounded to keep id
/// reservation O(1) and the registration loop short.
pub const OCC_ID_MAX: u32 = 256;

/// Build one `Decoration` per occurrence range, tagged with sequential ids starting at
/// `DecorationId(OCC_ID_BASE)`. Occurrences beyond `OCC_ID_MAX` are truncated.
///
/// Each decoration uses `collapse: false` so it survives edits that touch its endpoints;
/// the view replaces the whole set on every selection change anyway.
pub fn occurrence_decorations(occ: &[Range<usize>]) -> Vec<Decoration> {
    occ.iter()
        .take(OCC_ID_MAX as usize)
        .enumerate()
        .map(|(i, r)| Decoration {
            id: DecorationId(OCC_ID_BASE + i as u32),
            range: r.clone(),
            start_bias: Bias::Left,
            end_bias: Bias::Right,
            collapse: false,
        })
        .collect()
}

/// Base id for unicode-hazard decorations.
///
/// IDs `HAZARD_ID_BASE..(HAZARD_ID_BASE + HAZARD_ID_MAX)` are reserved for hazard highlights,
/// disjoint from the occurrence id range. The view registers a style for each id once.
pub const HAZARD_ID_BASE: u32 = 2000;

/// Maximum number of hazard highlights painted simultaneously (bounded like occurrences).
pub const HAZARD_ID_MAX: u32 = 256;

/// Build one `Decoration` per hazardous character range, tagged with sequential ids starting at
/// `DecorationId(HAZARD_ID_BASE)`. Hazards beyond `HAZARD_ID_MAX` are truncated.
///
/// `collapse: false` so a hazard survives edits touching its endpoints; the view replaces the
/// whole hazard set whenever the document content changes.
pub fn hazard_decorations(hazards: &[lini_text::Hazard]) -> Vec<Decoration> {
    hazards
        .iter()
        .take(HAZARD_ID_MAX as usize)
        .enumerate()
        .map(|(i, h)| Decoration {
            id: DecorationId(HAZARD_ID_BASE + i as u32),
            range: h.range.clone(),
            start_bias: Bias::Left,
            end_bias: Bias::Right,
            collapse: false,
        })
        .collect()
}

/// Base id for clickable-link decorations (disjoint from occurrence + hazard ranges).
pub const LINK_ID_BASE: u32 = 3000;

/// Maximum number of link highlights painted simultaneously.
pub const LINK_ID_MAX: u32 = 256;

/// Build one `Decoration` per link range (find-highlight E2), tagged with sequential ids starting
/// at `DecorationId(LINK_ID_BASE)`. Links beyond `LINK_ID_MAX` are truncated.
pub fn link_decorations(links: &[lini_text::Link]) -> Vec<Decoration> {
    links
        .iter()
        .take(LINK_ID_MAX as usize)
        .enumerate()
        .map(|(i, l)| Decoration {
            id: DecorationId(LINK_ID_BASE + i as u32),
            range: l.range.clone(),
            start_bias: Bias::Left,
            end_bias: Bias::Right,
            collapse: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::DecorationId;

    #[test]
    fn link_decorations_tag_and_id() {
        let links = lini_text::links_in_row("see https://a.io and http://b.org", 0);
        let decos = link_decorations(&links);
        assert_eq!(decos.len(), 2);
        for (i, d) in decos.iter().enumerate() {
            assert_eq!(d.id, DecorationId(LINK_ID_BASE + i as u32));
        }
    }

    // The link id range must be disjoint from the occurrence and hazard ranges.
    const _: () = assert!(LINK_ID_BASE >= HAZARD_ID_BASE + HAZARD_ID_MAX);

    #[test]
    fn occurrence_decorations_tag_read() {
        let occ = vec![0..3, 6..9, 12..15];
        let decos = occurrence_decorations(&occ);
        assert_eq!(decos.len(), 3);
        // Each decoration must carry an id in the reserved occurrence range.
        for (i, d) in decos.iter().enumerate() {
            assert_eq!(d.id, DecorationId(OCC_ID_BASE + i as u32));
        }
    }

    #[test]
    fn occurrence_decorations_caps_at_max() {
        let occ: Vec<Range<usize>> = (0..OCC_ID_MAX as usize + 10)
            .map(|i| i * 4..i * 4 + 3)
            .collect();
        let decos = occurrence_decorations(&occ);
        assert_eq!(decos.len(), OCC_ID_MAX as usize);
    }

    #[test]
    fn occurrence_decorations_empty_input_yields_empty() {
        assert!(occurrence_decorations(&[]).is_empty());
    }

    #[test]
    fn hazard_decorations_tag_and_id() {
        let hz = lini_text::hazards_in_row("a\u{200B}b\u{202E}c", 0);
        let decos = hazard_decorations(&hz);
        assert_eq!(decos.len(), hz.len());
        assert!(!decos.is_empty());
        for (i, d) in decos.iter().enumerate() {
            assert_eq!(d.id, DecorationId(HAZARD_ID_BASE + i as u32));
        }
    }

    // The hazard id range must be disjoint from the occurrence range (compile-time check).
    const _: () = assert!(HAZARD_ID_BASE >= OCC_ID_BASE + OCC_ID_MAX);

    #[test]
    fn hazard_decorations_caps_at_max() {
        let hz: Vec<lini_text::Hazard> = (0..HAZARD_ID_MAX as usize + 10)
            .map(|i| lini_text::Hazard {
                range: i * 4..i * 4 + 1,
                kind: lini_text::HazardKind::Invisible,
            })
            .collect();
        assert_eq!(hazard_decorations(&hz).len(), HAZARD_ID_MAX as usize);
    }
}

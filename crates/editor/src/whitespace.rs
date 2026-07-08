//! Pure whitespace-mark classification for rendering middots/arrows. No gpui.
use std::ops::Range;

/// Which whitespace to reveal in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhitespaceMode {
    /// No whitespace marks shown (default — opt-in like rulers).
    #[default]
    None,
    /// Show only leading and trailing whitespace.
    Boundary,
    /// Show only trailing whitespace.
    Trailing,
    /// Show whitespace inside selection ranges only.
    Selection,
    /// Show all whitespace characters.
    All,
}

/// Which whitespace character a mark represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsKind {
    /// A space character — rendered as a middot (·).
    Space,
    /// A tab character — rendered as a right arrow (→).
    Tab,
}

/// One whitespace mark at a byte column within a line.
#[derive(Debug, Clone, Copy)]
pub struct WsMark {
    /// Byte offset within the line (excluding the trailing line break).
    pub byte: usize,
    /// The kind of whitespace at this position.
    pub kind: WsKind,
}

/// Compute whitespace marks for a single line according to `mode`.
///
/// `line` should include its trailing line break (it is stripped internally).
/// `sel_cols` is a list of byte ranges within the line that are selected;
/// used only when `mode == WhitespaceMode::Selection`.
pub fn whitespace_marks(
    line: &str,
    mode: WhitespaceMode,
    sel_cols: &[Range<usize>],
) -> Vec<WsMark> {
    if mode == WhitespaceMode::None {
        return Vec::new();
    }
    let bytes = line.trim_end_matches(['\n', '\r']);
    let trailing_start = bytes.trim_end().len();
    let leading_end = bytes.len() - bytes.trim_start().len();
    let mut out = Vec::new();
    for (i, ch) in bytes.char_indices() {
        let kind = match ch {
            ' ' => WsKind::Space,
            '\t' => WsKind::Tab,
            _ => continue,
        };
        let show = match mode {
            WhitespaceMode::None => false,
            WhitespaceMode::All => true,
            WhitespaceMode::Trailing => i >= trailing_start,
            WhitespaceMode::Boundary => i < leading_end || i >= trailing_start,
            WhitespaceMode::Selection => sel_cols.iter().any(|r| r.contains(&i)),
        };
        if show {
            out.push(WsMark { byte: i, kind });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_mode_marks_every_ws() {
        let m = whitespace_marks("a b\tc", WhitespaceMode::All, &[]);
        let kinds: Vec<_> = m.iter().map(|x| (x.byte, x.kind)).collect();
        assert_eq!(kinds, vec![(1, WsKind::Space), (3, WsKind::Tab)]);
    }

    #[test]
    fn trailing_mode_only_marks_trailing() {
        let m = whitespace_marks("a  ", WhitespaceMode::Trailing, &[]);
        assert_eq!(m.iter().map(|x| x.byte).collect::<Vec<_>>(), vec![1, 2]);
        assert!(whitespace_marks("a  b", WhitespaceMode::Trailing, &[]).is_empty());
    }
}

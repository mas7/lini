//! Pure gutter layout: width from the widest number + per-row number by mode. No gpui.
//!
//! This module is dependency-free (no GPUI, no text types) so it is fully headless-testable and
//! can be called from both `element.rs` (render) and future layout math without coupling concerns.

/// Line-number display mode for the editor gutter.
///
/// Determines which number (if any) is drawn next to each visible row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineNumberMode {
    /// No gutter: the gutter is zero-width and no numbers are drawn.
    Off,
    /// Absolute 1-based line numbers (the classic mode).
    On,
    /// Relative line numbers: distance from the caret row, with the caret row showing its absolute
    /// 1-based number (VS Code / Neovim `relativenumber` + `number` combined behaviour).
    Relative,
    /// Show only multiples of `n` (every nth line); all other rows are blank.
    /// When `n` is 0 the mode is treated as `Off` (no division-by-zero).
    Interval(usize),
}

/// Resolved gutter geometry for a single frame.
///
/// Built in `EditorView::render` from the document's line count and the active
/// [`LineNumberMode`]; consumed by [`crate::element::EditorElement`] during `prepaint`/`paint`.
#[derive(Debug, Clone, Copy)]
pub struct GutterLayout {
    /// The gutter width in logical pixels (0.0 when mode is [`LineNumberMode::Off`]).
    pub width: f32,
    /// The active display mode for this frame.
    pub mode: LineNumberMode,
}

/// Padding columns (in character advances) added on each side of the widest number.
const PAD_COLS: f32 = 2.0;

/// Compute the gutter width in logical pixels.
///
/// Returns `0.0` when `mode` is [`LineNumberMode::Off`]. Otherwise reserves enough width for
/// the widest possible number in `line_count` (the digit count of the largest 1-based line
/// number) plus [`PAD_COLS`] padding characters on each side, measured in `char_advance` px.
pub fn gutter_width(mode: LineNumberMode, line_count: usize, char_advance: f32) -> f32 {
    if mode == LineNumberMode::Off {
        return 0.0;
    }
    let digits = line_count.max(1).to_string().len() as f32;
    (digits + PAD_COLS) * char_advance
}

/// The 1-based number to render on `model_row`, or `None` to leave the row blank.
///
/// - [`LineNumberMode::Off`] — always `None`.
/// - [`LineNumberMode::On`] — `model_row + 1` (1-based absolute).
/// - [`LineNumberMode::Relative`] — absolute number on the caret row; `|model_row − caret_row|`
///   on all other rows (mirrors VS Code's `editor.lineNumbers: "relative"` with `"on"` for the
///   caret row itself).
/// - [`LineNumberMode::Interval(n)`] — `Some(model_row + 1)` when `(model_row + 1) % n == 0`;
///   `None` otherwise. A value of `n = 0` is treated as `Off`.
pub fn line_number_for_row(
    mode: LineNumberMode,
    model_row: usize,
    caret_row: usize,
) -> Option<usize> {
    match mode {
        LineNumberMode::Off => None,
        LineNumberMode::On => Some(model_row + 1),
        LineNumberMode::Relative => Some(if model_row == caret_row {
            model_row + 1
        } else {
            model_row.abs_diff(caret_row)
        }),
        LineNumberMode::Interval(n) => {
            let one = model_row + 1;
            (n != 0 && one.is_multiple_of(n)).then_some(one)
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn absolute_and_relative_numbers() {
        assert_eq!(line_number_for_row(LineNumberMode::On, 4, 9), Some(5)); // 1-based
        assert_eq!(line_number_for_row(LineNumberMode::Relative, 4, 9), Some(5)); // |9-4|
        assert_eq!(
            line_number_for_row(LineNumberMode::Relative, 9, 9),
            Some(10)
        ); // caret row absolute
        assert_eq!(line_number_for_row(LineNumberMode::Off, 4, 9), None);
        assert_eq!(
            line_number_for_row(LineNumberMode::Interval(5), 4, 9),
            Some(5)
        ); // row 4 -> 5
        assert_eq!(line_number_for_row(LineNumberMode::Interval(5), 3, 9), None);
    }

    #[test]
    fn width_grows_with_digits() {
        let w9 = gutter_width(LineNumberMode::On, 9, 8.0);
        let w1000 = gutter_width(LineNumberMode::On, 1000, 8.0);
        assert!(w1000 > w9);
        assert_eq!(gutter_width(LineNumberMode::Off, 1000, 8.0), 0.0);
    }
}

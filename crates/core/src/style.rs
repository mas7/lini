//! `StyleId` — the theme-agnostic style handle (spec §4, D6).

/// A theme-agnostic handle to a resolved text style. `syntax` produces `StyleId`s (capture →
/// `StyleId` via an injected resolver); `config` maps each `StyleId` to a concrete style. Keeping
/// this in `core` means `syntax` never depends on `config` (spec D6 — the layering refinement).
///
/// `StyleId::DEFAULT` (= 0) means "unstyled": the editor paints it with its foreground color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StyleId(pub u32);

impl StyleId {
    /// The unstyled / default style. Index 0 of any theme's style table is reserved for it.
    pub const DEFAULT: StyleId = StyleId(0);

    /// The raw index into a theme's style table.
    pub fn get(self) -> u32 {
        self.0
    }
}

impl Default for StyleId {
    /// `StyleId::DEFAULT` (unstyled).
    fn default() -> Self {
        StyleId::DEFAULT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_zero_and_roundtrips() {
        assert_eq!(StyleId::DEFAULT, StyleId(0));
        assert_eq!(StyleId::DEFAULT.get(), 0);
        let s = StyleId(7);
        assert_eq!(s.get(), 7);
        assert_ne!(s, StyleId::DEFAULT);
    }
}

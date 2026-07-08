//! `DecorationId` — theme-agnostic handle to a decoration's visual payload (mirrors `StyleId`).

/// A theme-agnostic handle to a decoration's visual payload (resolved in the editor layer).
///
/// Decorations are range markers on the buffer (diagnostics, search highlights, diff hunks, etc.).
/// `text` stores them purely; `editor` resolves each `DecorationId` to a concrete visual style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DecorationId(pub u32);

impl DecorationId {
    /// The raw index into the editor's decoration style table.
    pub fn get(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoration_id_roundtrips_and_is_ordered() {
        assert_eq!(DecorationId(0).get(), 0);
        assert!(DecorationId(1) < DecorationId(2));
        let d = DecorationId(7);
        assert_eq!(d, DecorationId(7));
    }
}

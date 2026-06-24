//! `status_bar` — the workbench status-bar model + element (Phase 6, spec §3.5).
//!
//! `StatusModel` is the GPU-free data behind the bar: the cursor `line:col`, the active
//! language label, and the ordered set of host-contributed items (`set-status-item`, §3.3).
//! It is pure so it is unit-testable headlessly; `StatusBarElement` (Task C2) renders it.

use lini_core::Point;

/// A single host-contributed status-bar item: a stable `id` plus its current `text`.
///
/// Items render right-of the built-in cursor/language segments, in first-insertion order.
/// Re-setting an existing `id` updates its `text` in place (no reorder) — so a live counter
/// (the `word-count` example) does not jitter as it updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    /// Stable contribution id (e.g. `"word-count.count"`); unique within the bar.
    pub id: String,
    /// The text the guest set via `set-status-item`.
    pub text: String,
}

/// The status-bar model: cursor position, active language, contributed items.
#[derive(Debug, Clone, Default)]
pub struct StatusModel {
    /// 1-based cursor line (`Point.row + 1`); `None` when no editor is focused.
    line: Option<u32>,
    /// 1-based cursor column (`Point.col + 1`); `None` when no editor is focused.
    col: Option<u32>,
    /// Active language label (e.g. `"Rust"`), or `None` for plain text / no editor.
    language: Option<String>,
    /// Host-contributed items, in first-insertion order, deduped by `id`.
    items: Vec<StatusItem>,
}

impl StatusModel {
    /// An empty model: no cursor, no language, no items.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the cursor from a 0-based `Point`, converting to the 1-based `line:col` shown.
    pub fn set_cursor(&mut self, head: Point) {
        self.line = Some(head.row.saturating_add(1) as u32);
        self.col = Some(head.col.saturating_add(1) as u32);
    }

    /// Clear the cursor (no editor focused).
    pub fn clear_cursor(&mut self) {
        self.line = None;
        self.col = None;
    }

    /// Set the active-language label (`None` ⇒ plain text / hidden).
    pub fn set_language(&mut self, language: Option<String>) {
        self.language = language;
    }

    /// The rendered cursor segment, e.g. `"Ln 12, Col 4"`, or `None` when no editor is focused.
    pub fn cursor_text(&self) -> Option<String> {
        match (self.line, self.col) {
            (Some(l), Some(c)) => Some(format!("Ln {l}, Col {c}")),
            _ => None,
        }
    }

    /// The active-language label, if any.
    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }

    /// Insert or update a contributed item (the `set-status-item` sink). A new `id` is
    /// appended; an existing `id` updates its `text` in place without reordering.
    pub fn set_item(&mut self, id: impl Into<String>, text: impl Into<String>) {
        let id = id.into();
        let text = text.into();
        if let Some(existing) = self.items.iter_mut().find(|it| it.id == id) {
            existing.text = text;
        } else {
            self.items.push(StatusItem { id, text });
        }
    }

    /// Remove a contributed item by id (e.g. when a guest deactivates); no-op if absent.
    pub fn remove_item(&mut self, id: &str) {
        self.items.retain(|it| it.id != id);
    }

    /// The contributed items in render order (first-insertion).
    pub fn items(&self) -> &[StatusItem] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use lini_core::Point;

    #[test]
    fn cursor_text_is_one_based_and_formatted() {
        let mut m = StatusModel::new();
        assert_eq!(m.cursor_text(), None, "no cursor before any editor focus");
        m.set_cursor(Point { row: 11, col: 3 });
        assert_eq!(
            m.cursor_text().as_deref(),
            Some("Ln 12, Col 4"),
            "0-based Point (11,3) must render as 1-based Ln 12, Col 4"
        );
        m.clear_cursor();
        assert_eq!(
            m.cursor_text(),
            None,
            "clearing the cursor hides the segment"
        );
    }

    #[test]
    fn set_item_appends_then_updates_in_place() {
        let mut m = StatusModel::new();
        m.set_item("word-count.count", "0 words");
        m.set_item("lsp.status", "ready");
        m.set_item("word-count.count", "42 words"); // update existing — no reorder
        assert_eq!(
            m.items(),
            &[
                StatusItem {
                    id: "word-count.count".into(),
                    text: "42 words".into()
                },
                StatusItem {
                    id: "lsp.status".into(),
                    text: "ready".into()
                },
            ],
            "an existing id updates text in place and keeps first-insertion order"
        );
        m.remove_item("lsp.status");
        assert_eq!(m.items().len(), 1, "remove_item drops the item by id");
    }

    #[test]
    fn language_label_roundtrips() {
        let mut m = StatusModel::new();
        assert_eq!(m.language(), None);
        m.set_language(Some("Rust".into()));
        assert_eq!(m.language(), Some("Rust"));
        m.set_language(None);
        assert_eq!(m.language(), None);
    }

    #[test]
    fn remove_item_is_noop_when_absent() {
        let mut m = StatusModel::new();
        m.set_item("a", "alpha");
        m.remove_item("nonexistent"); // must not panic
        assert_eq!(m.items().len(), 1, "absent id remove_item is a no-op");
        m.remove_item("a");
        assert_eq!(m.items().len(), 0, "remove_item drops the only item");
    }
}

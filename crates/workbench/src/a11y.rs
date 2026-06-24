//! `a11y` — the AccessKit role roster for the core chrome (spec §3.6, P6-D8).
//!
//! GPUI surfaces AccessKit roles/labels via `StatefulInteractiveElement::role`/`aria_label`
//! and custom `Element::a11y_role`. The full `TreeUpdate` is only emitted to a live platform
//! adapter (a connected screen reader), so v1's *headless* assertion is at the source layer:
//! this module names the canonical `Role` for each chrome surface, the elements/views set
//! exactly these, and the Phase-6 gate asserts the custom elements' `a11y_role()` matches.

use gpui::Role;

/// A core chrome surface that carries an AccessKit role + label (spec §3.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeSurface {
    /// The editor text area.
    EditorTextArea,
    /// The file-explorer tree container.
    ExplorerTree,
    /// A single explorer row (file/folder).
    ExplorerTreeItem,
    /// The pane tab strip.
    TabList,
    /// A single tab.
    Tab,
    /// The command-palette / quick-open results list.
    PaletteListbox,
    /// A single palette/quick-open row.
    PaletteOption,
    /// The status bar.
    StatusBar,
}

impl ChromeSurface {
    /// The canonical AccessKit role for this surface (the contract every element honors).
    pub fn role(self) -> Role {
        match self {
            ChromeSurface::EditorTextArea => Role::TextInput,
            ChromeSurface::ExplorerTree => Role::Tree,
            ChromeSurface::ExplorerTreeItem => Role::TreeItem,
            ChromeSurface::TabList => Role::TabList,
            ChromeSurface::Tab => Role::Tab,
            ChromeSurface::PaletteListbox => Role::ListBox,
            ChromeSurface::PaletteOption => Role::ListBoxOption,
            ChromeSurface::StatusBar => Role::Group,
        }
    }

    /// A human-readable accessible label for the surface (the `aria_label` it sets).
    pub fn label(self) -> &'static str {
        match self {
            ChromeSurface::EditorTextArea => "Editor",
            ChromeSurface::ExplorerTree => "Explorer",
            ChromeSurface::ExplorerTreeItem => "File",
            ChromeSurface::TabList => "Open editors",
            ChromeSurface::Tab => "Tab",
            ChromeSurface::PaletteListbox => "Results",
            ChromeSurface::PaletteOption => "Result",
            ChromeSurface::StatusBar => "Status bar",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chrome_surface_has_the_expected_role() {
        // Pin the role contract — the elements/views below must match these.
        assert_eq!(ChromeSurface::EditorTextArea.role(), Role::TextInput);
        assert_eq!(ChromeSurface::ExplorerTree.role(), Role::Tree);
        assert_eq!(ChromeSurface::ExplorerTreeItem.role(), Role::TreeItem);
        assert_eq!(ChromeSurface::TabList.role(), Role::TabList);
        assert_eq!(ChromeSurface::Tab.role(), Role::Tab);
        assert_eq!(ChromeSurface::PaletteListbox.role(), Role::ListBox);
        assert_eq!(ChromeSurface::PaletteOption.role(), Role::ListBoxOption);
        assert_eq!(ChromeSurface::StatusBar.role(), Role::Group);
    }

    #[test]
    fn every_surface_has_a_nonempty_label() {
        for s in [
            ChromeSurface::EditorTextArea,
            ChromeSurface::ExplorerTree,
            ChromeSurface::ExplorerTreeItem,
            ChromeSurface::TabList,
            ChromeSurface::Tab,
            ChromeSurface::PaletteListbox,
            ChromeSurface::PaletteOption,
            ChromeSurface::StatusBar,
        ] {
            assert!(
                !s.label().is_empty(),
                "{s:?} must carry an accessible label"
            );
        }
    }
}

#[cfg(test)]
mod smoke {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use crate::Workbench;
    use gpui::TestAppContext;
    use lini_fs::{FileSystemProvider as _, InMemoryFs};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    #[gpui::test]
    async fn assembled_chrome_draws_with_roles_without_panic(cx: &mut TestAppContext) {
        let fs = Arc::new(InMemoryFs::new());
        fs.create_dir(Path::new("/p")).unwrap();
        fs.write(Path::new("/p/a.rs"), b"fn a() {}\n").unwrap();
        let provider: Arc<dyn lini_fs::FileSystemProvider> = fs;
        let (_wb, vcx) =
            cx.add_window_view(|w, c| Workbench::new(provider, PathBuf::from("/p"), w, c));
        // Drawing the assembled workbench exercises every `.role()`/`a11y_role` path; the
        // gate is that the role-bearing chrome renders without panicking.
        vcx.run_until_parked();
    }
}

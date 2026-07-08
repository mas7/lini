//! The built-in command set re-expressed as registry [`CommandContribution`]s.
//!
//! This is the command half of "built-ins are contributions too": instead of
//! `workbench::commands_setup::build_registry` being the sole source of the palette command set,
//! these contributions feed the [`crate::registry::Registry`] at startup (Task B5 wires the
//! workbench side). The ids, titles, and `when` clauses here are **identical** to those registered
//! by `build_registry` — parity is enforced by the B5 test in `lini-workbench`.
//!
//! The workbench still owns **dispatch**: contributions carry metadata only (id + title + raw
//! `when` source), never handler closures. The `when` strings are parsed downstream by
//! `lini-commands`; this module carries them as data only.

use crate::manifest::CommandContribution;

/// Return the built-in command set as [`CommandContribution`] metadata, in the same registration
/// order as `workbench::commands_setup::build_registry`.
///
/// The ids and titles are string literals (not the `CMD_*` constants from `lini-workbench`) because
/// the extension crate is L3 and must not take an upward edge to L4 `lini-workbench`. The B5 parity
/// test in `lini-workbench` enforces these literals match `build_registry` exactly.
pub fn command_contributions() -> Vec<CommandContribution> {
    vec![
        CommandContribution {
            id: "workbench.saveFile".to_string(),
            title: "Save File".to_string(),
            when: None,
        },
        CommandContribution {
            id: "workbench.toggleSidebar".to_string(),
            title: "Toggle Sidebar".to_string(),
            when: None,
        },
        CommandContribution {
            id: "workbench.quickOpen".to_string(),
            title: "Quick Open\u{2026}".to_string(),
            when: None,
        },
        CommandContribution {
            id: "workbench.commandPalette".to_string(),
            title: "Command Palette\u{2026}".to_string(),
            when: None,
        },
        CommandContribution {
            id: "workbench.focusSearch".to_string(),
            title: "Search in Files".to_string(),
            when: None,
        },
        CommandContribution {
            id: "splits.splitRight".to_string(),
            title: "Split Right".to_string(),
            when: None,
        },
        CommandContribution {
            id: "splits.splitDown".to_string(),
            title: "Split Down".to_string(),
            when: None,
        },
        CommandContribution {
            id: "splits.closePane".to_string(),
            title: "Close Pane".to_string(),
            when: None,
        },
        CommandContribution {
            id: "pane.closeActiveTab".to_string(),
            title: "Close Tab".to_string(),
            when: None,
        },
        CommandContribution {
            id: "editor.undo".to_string(),
            title: "Undo".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "editor.redo".to_string(),
            title: "Redo".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "editor.cut".to_string(),
            title: "Cut".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "editor.copy".to_string(),
            title: "Copy".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "editor.paste".to_string(),
            title: "Paste".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "editor.selectAll".to_string(),
            title: "Select All".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "explorer.delete".to_string(),
            title: "Delete Selected".to_string(),
            when: None,
        },
        CommandContribution {
            id: "pane.openFind".to_string(),
            title: "Find in File".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "pane.findNext".to_string(),
            title: "Find Next".to_string(),
            when: Some("findFocused".to_string()),
        },
        CommandContribution {
            id: "pane.findPrev".to_string(),
            title: "Find Previous".to_string(),
            when: Some("findFocused".to_string()),
        },
        CommandContribution {
            id: "pane.findDismiss".to_string(),
            title: "Close Find".to_string(),
            when: Some("findFocused".to_string()),
        },
        CommandContribution {
            id: "editor.jumpToBracket".to_string(),
            title: "Jump to Bracket".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "editor.selectToBracket".to_string(),
            title: "Select to Bracket".to_string(),
            when: Some("editorFocused".to_string()),
        },
        CommandContribution {
            id: "pane.replace".to_string(),
            title: "Replace in File".to_string(),
            when: Some("findFocused".to_string()),
        },
        CommandContribution {
            id: "pane.replaceAll".to_string(),
            title: "Replace All in File".to_string(),
            when: Some("findFocused".to_string()),
        },
        CommandContribution {
            id: "pane.toggleReplace".to_string(),
            title: "Toggle Replace Bar".to_string(),
            when: Some("editorFocused".to_string()),
        },
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// Frozen set: (id, title, when). Must match `workbench::commands_setup::build_registry`
    /// exactly (B5 parity test enforces the live side; this test guards the contribution data).
    const EXPECTED: &[(&str, &str, Option<&str>)] = &[
        ("workbench.saveFile", "Save File", None),
        ("workbench.toggleSidebar", "Toggle Sidebar", None),
        ("workbench.quickOpen", "Quick Open\u{2026}", None),
        ("workbench.commandPalette", "Command Palette\u{2026}", None),
        ("workbench.focusSearch", "Search in Files", None),
        ("splits.splitRight", "Split Right", None),
        ("splits.splitDown", "Split Down", None),
        ("splits.closePane", "Close Pane", None),
        ("pane.closeActiveTab", "Close Tab", None),
        ("editor.undo", "Undo", Some("editorFocused")),
        ("editor.redo", "Redo", Some("editorFocused")),
        ("editor.cut", "Cut", Some("editorFocused")),
        ("editor.copy", "Copy", Some("editorFocused")),
        ("editor.paste", "Paste", Some("editorFocused")),
        ("editor.selectAll", "Select All", Some("editorFocused")),
        ("explorer.delete", "Delete Selected", None),
        ("pane.openFind", "Find in File", Some("editorFocused")),
        ("pane.findNext", "Find Next", Some("findFocused")),
        ("pane.findPrev", "Find Previous", Some("findFocused")),
        ("pane.findDismiss", "Close Find", Some("findFocused")),
        (
            "editor.jumpToBracket",
            "Jump to Bracket",
            Some("editorFocused"),
        ),
        (
            "editor.selectToBracket",
            "Select to Bracket",
            Some("editorFocused"),
        ),
        ("pane.replace", "Replace in File", Some("findFocused")),
        (
            "pane.replaceAll",
            "Replace All in File",
            Some("findFocused"),
        ),
        (
            "pane.toggleReplace",
            "Toggle Replace Bar",
            Some("editorFocused"),
        ),
    ];

    #[test]
    fn command_contributions_match_frozen_set() {
        let contribs = command_contributions();
        let got: Vec<(&str, &str, Option<&str>)> = contribs
            .iter()
            .map(|c| (c.id.as_str(), c.title.as_str(), c.when.as_deref()))
            .collect();
        assert_eq!(got, EXPECTED.to_vec());
    }
}

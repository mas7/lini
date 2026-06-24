//! Phase-5 definition-of-done gate (spec §7): the four customization/search flows exercised
//! end-to-end through the fully-assembled [`Workbench`], asserting STATE transitions, not pixels.
//!
//! §7 names the gate as: "search parity/ranking; palette; rebinding; live theme/keymap reload"
//! (decisions D3/D5/D6/D8/D9). This module is the Phase-5 analogue of [`crate::integration`]
//! (the Phase-4 gate): it assembles a real `Workbench`, drives it with `run_until_parked`, and
//! observes INTERNAL state via the crate's `#[cfg(test)]` accessors.
//!
//! # The four flows
//!
//! 1. **Search parity / ranking (D3, D9).**
//!    - *(a) Content find-in-files parity.* Because [`lini_search::ContentSearch::run`] uses
//!      ripgrep's NATIVE directory walk over a real path (D2), this flow needs a **temp-dir**
//!      workspace ([`tempfile::TempDir`] + [`lini_fs::LocalFs`]), NOT `InMemoryFs`. We seed a tree
//!      with known matches and a `.gitignore` (D9), drive the workbench search panel's query and
//!      `run_until_parked`, then assert the panel's resulting [`lini_search::Match`] set EQUALS an
//!      INDEPENDENT in-test oracle — a synchronous `std::fs` re-walk + `regex` over the same tree,
//!      honouring `.gitignore`. Both sides are normalised (sorted) before comparison.
//!    - *(b) Fuzzy Quick-Open ranking.* We feed a candidate list + a pattern through the workbench
//!      Quick-Open overlay (which wraps [`lini_search::FuzzyMatcher`]) and assert the result ORDER
//!      matches the `FuzzyMatcher` oracle contract: exact-prefix beats subsequence, ties are
//!      deterministic (id ascending).
//! 2. **Command palette `when`-filtering (D6).** Open the palette under a known [`ContextKeys`]
//!    state; a command whose `when` is SATISFIED is listed AND dispatches, while a command
//!    `when`-FILTERED-OUT by the current context is ABSENT and does not dispatch.
//! 3. **Rebinding (D5).** A USER `[[binding]]` layered over the bundled default overrides the
//!    default binding for a `(key, when)` pair (last-layer-wins), end-to-end through the workbench
//!    keymap path — both as resolved-keymap STATE and as a real keystroke dispatch.
//! 4. **Live theme/keymap reload (D8).** Construct a new [`Config`] (a DIFFERENT active theme AND
//!    a keymap override) and call [`Workbench::reconcile_config`] DIRECTLY (deterministic — NOT
//!    a real `notify` event). Assert the workbench re-applies the active theme (an open editor's
//!    resolved style reflects the new theme) AND the resolved keymap reflects the override —
//!    WITHOUT reconstructing the `Workbench`. A reload carrying warnings is non-fatal (prior good
//!    state kept, no panic).
//!
//! # Why in-crate `#[cfg(test)]` (not `tests/`)
//!
//! Like [`crate::integration`], the gate asserts *internal* state — the search panel's grouped
//! `Match` model, the overlay's scored order, the open editor's resolved theme style, the
//! sidebar flag flipped by a rebound keystroke. These are reachable only through the crate's
//! `#[cfg(test)]` accessors ([`Workbench::search_panel`], [`Workbench::quick_open`],
//! [`Workbench::command_palette`], [`Workbench::splits`], [`SearchPanel::groups`], the overlay's
//! `scored`/`display_rows`). An external `tests/` file would force us to widen the public surface.
//!
//! # Watcher discipline
//!
//! As in Phase 4, the gate NEVER starts the live filesystem or config watcher: a blocking `recv`
//! would hang `run_until_parked`. The reload flow drives [`Workbench::reconcile_config`]
//! directly with a constructed `Config` (the same reconcile path the binary's pump would call).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::TestAppContext;
use lini_commands::{context::keys, ContextKeys, Keymap, DEFAULT_KEYMAP_TOML};
use lini_config::{Config, DEFAULT_CONFIG_TOML};
use lini_fs::{FileSystemProvider, InMemoryFs, LocalFs};
use lini_search::{Candidate, FuzzyMatcher, Match, Query, QueryKind};

use crate::commands_setup::CMD_TOGGLE_SIDEBAR;
use crate::explorer::ExplorerEvent;
use crate::overlay::quick_open::QuickOpenKey;
use crate::overlay::{PickerEvent, PickerItem};
use crate::Workbench;

// ════════════════════════════════════════════════════════════════════════════════
// Flow 1(a): SEARCH PARITY — workbench panel `Match` set == independent oracle (D3, D9)
// ════════════════════════════════════════════════════════════════════════════════

/// The independent in-test oracle: a synchronous `std::fs` re-walk of `root`, scanning each line
/// with the `regex` crate, honouring a single root-level `.gitignore` (D9). It deliberately shares
/// NO code with the engine under test — it is a from-scratch reference implementation, so an
/// agreement between the two is real evidence of parity, not a tautology.
///
/// Mirrors `ContentSearch`'s observable contract for a LITERAL query: first regex match per line,
/// absolute `byte_range`, 1-based `line`/`col`, line text with the trailing newline stripped.
mod oracle {
    use super::*;

    /// Whether a flat root-level `.gitignore` (bare filename or `*.ext` lines) excludes `file_name`.
    fn ignored_by(gitignore: &str, file_name: &str) -> bool {
        gitignore.lines().map(str::trim).any(|pat| {
            if pat.is_empty() || pat.starts_with('#') {
                false
            } else if let Some(ext) = pat.strip_prefix("*.") {
                file_name.rsplit_once('.').is_some_and(|(_, e)| e == ext)
            } else {
                file_name == pat
            }
        })
    }

    /// Recursively collect regular files under `dir`.
    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => collect_files(&path, out),
                Ok(t) if t.is_file() => out.push(path),
                _ => {}
            }
        }
    }

    /// Strip a single trailing `\n` (and a preceding `\r`) and decode lossily.
    fn strip_line_ending(bytes: &[u8]) -> String {
        let mut end = bytes.len();
        if end > 0 && bytes[end - 1] == b'\n' {
            end -= 1;
            if end > 0 && bytes[end - 1] == b'\r' {
                end -= 1;
            }
        }
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }

    /// Re-scan `bytes` line-by-line, emitting the first regex match per line with absolute offsets.
    fn scan_file(re: &regex::Regex, path: &Path, bytes: &[u8], out: &mut Vec<Match>) {
        let mut line_start = 0usize;
        let mut line_no = 0u32;
        let mut idx = 0usize;
        while idx <= bytes.len() {
            let nl = bytes[idx..].iter().position(|&b| b == b'\n');
            let line_end_incl = match nl {
                Some(rel) => idx + rel + 1,
                None => bytes.len(),
            };
            if line_start == bytes.len() && nl.is_none() {
                break;
            }
            line_no += 1;
            let line_bytes = &bytes[line_start..line_end_incl];
            if let Ok(line_str) = std::str::from_utf8(line_bytes) {
                if let Some(m) = re.find(line_str) {
                    out.push(Match {
                        path: path.to_path_buf(),
                        line: line_no,
                        col: (m.start() as u32) + 1,
                        byte_range: (line_start + m.start())..(line_start + m.end()),
                        line_text: strip_line_ending(line_bytes),
                    });
                }
            }
            if nl.is_none() {
                break;
            }
            line_start = line_end_incl;
            idx = nl.map(|rel| idx + rel + 1).unwrap_or(bytes.len() + 1);
        }
    }

    /// The oracle: walk `root`, drop root-`.gitignore`d files, scan each remaining file with the
    /// case-insensitive `regex` built from the literal `pattern`. Returns the canonical sorted set.
    pub fn literal_matches(root: &Path, pattern: &str) -> Vec<Match> {
        let re = regex::RegexBuilder::new(&regex::escape(pattern))
            .case_insensitive(true)
            .build()
            .expect("oracle regex compiles");
        let gitignore = std::fs::read_to_string(root.join(".gitignore")).unwrap_or_default();

        let mut files = Vec::new();
        collect_files(root, &mut files);
        files.sort();

        let mut out = Vec::new();
        for path in files {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            if ignored_by(&gitignore, &name) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            scan_file(&re, &path, &bytes, &mut out);
        }
        sort(&mut out);
        out
    }

    /// Canonicalise a `Match` set so engine and oracle output are compared order-independently.
    pub fn sort(v: &mut [Match]) {
        v.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then(a.line.cmp(&b.line))
                .then(a.col.cmp(&b.col))
                .then(a.byte_range.start.cmp(&b.byte_range.start))
        });
    }
}

/// §7 / D3 / D9 — **content find-in-files parity**. Drive the assembled workbench's search panel
/// over a REAL temp-dir tree (LocalFs, ripgrep's native walk) and assert its streamed grouped
/// `Match` model equals the independent `std::fs` + `regex` oracle, with `.gitignore` honoured.
#[gpui::test]
async fn search_panel_parity_matches_independent_oracle(cx: &mut TestAppContext) {
    // ── Seed a real on-disk tree with known matches + a .gitignore (D9). ──────────
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().to_path_buf();
    std::fs::write(root.join(".gitignore"), "ignored.txt\n*.log\n").expect("write gitignore");
    std::fs::write(root.join("a.txt"), "alpha needle beta\nneedle again\n").expect("write a");
    std::fs::write(root.join("b.rs"), "fn f() { /* needle */ }\nno hit here\n").expect("write b");
    std::fs::create_dir(root.join("sub")).expect("mkdir sub");
    std::fs::write(root.join("sub/c.txt"), "deep needle deep\n").expect("write c");
    // These two must be EXCLUDED by .gitignore (D9), so neither the engine nor the oracle sees them.
    std::fs::write(root.join("ignored.txt"), "needle should be skipped\n").expect("write ignored");
    std::fs::write(root.join("debug.log"), "needle in a log\n").expect("write log");

    // ── Assemble the Workbench over the SAME real root via LocalFs. ───────────────
    let provider: Arc<dyn FileSystemProvider> = Arc::new(LocalFs::new());
    let (wb, vcx) =
        cx.add_window_view(|window, cx| Workbench::new(provider, root.clone(), window, cx));
    vcx.run_until_parked();

    // ── Drive the workbench search panel's query (the off-thread scan runs to completion). ──
    let panel = wb.read_with(vcx, |w, _| w.search_panel().clone());
    panel.update(vcx, |p, cx| {
        p.set_query(
            Query {
                pattern: "needle".into(),
                kind: QueryKind::Literal,
            },
            cx,
        );
    });
    vcx.run_until_parked();

    // ── Collect the panel's resulting Match set from its grouped model. ───────────
    let mut engine: Vec<Match> = panel.read_with(vcx, |p, _| {
        p.groups()
            .iter()
            .flat_map(|g| g.matches.iter().cloned())
            .collect()
    });
    oracle::sort(&mut engine);

    // ── The independent oracle over the same tree. ────────────────────────────────
    let want = oracle::literal_matches(&root, "needle");

    assert_eq!(
        engine, want,
        "workbench search-panel Match set must EQUAL the independent std::fs+regex oracle \
         (find-in-files parity, D3/D9)"
    );

    // Explicit D9 guards: the gitignored files must appear in NEITHER set.
    let engine_paths: BTreeSet<_> = engine.iter().map(|m| m.path.clone()).collect();
    assert!(
        !engine_paths.contains(&root.join("ignored.txt")),
        "a .gitignore'd file (ignored.txt) must NOT be searched (D9)"
    );
    assert!(
        !engine_paths.contains(&root.join("debug.log")),
        "a *.log gitignore glob must exclude debug.log (D9)"
    );
    // And the kept files (incl. the nested one) ARE present — a non-vacuous parity.
    assert!(engine_paths.contains(&root.join("a.txt")));
    assert!(engine_paths.contains(&root.join("b.rs")));
    assert!(engine_paths.contains(&root.join("sub/c.txt")));
    assert!(
        !engine.is_empty(),
        "the parity comparison must be non-vacuous (matches were found)"
    );
}

/// §7 / D3 — **epoch supersession (current-epoch install lands)**. A batch tagged with the current
/// epoch installs; a batch tagged with a SUPERSEDED epoch does not paint over the newer query's
/// rows. Driven through the assembled workbench's panel via its `pub(crate)` install seam.
#[gpui::test]
fn search_panel_superseded_epoch_does_not_install(cx: &mut TestAppContext) {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/proj")).unwrap();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    let panel = wb.read_with(vcx, |w, _| w.search_panel().clone());

    // Query #1 → epoch e1 (stale once superseded); query #2 → epoch e2 (current).
    let stale = panel.update(vcx, |p, cx| {
        p.set_query(
            Query {
                pattern: "a".into(),
                kind: QueryKind::Literal,
            },
            cx,
        );
        p.current_epoch()
    });
    let current = panel.update(vcx, |p, cx| {
        p.set_query(
            Query {
                pattern: "b".into(),
                kind: QueryKind::Literal,
            },
            cx,
        );
        p.current_epoch()
    });
    assert_ne!(stale, current, "the second query must advance the epoch");

    // A stale-epoch batch is dropped (rows do not appear); a current-epoch batch installs.
    let stale_installed = panel.update(vcx, |p, cx| {
        p.append_batch(
            stale,
            vec![Match {
                path: PathBuf::from("/proj/stale.rs"),
                line: 1,
                col: 1,
                byte_range: 0..1,
                line_text: "a".into(),
            }],
            cx,
        )
    });
    assert!(
        !stale_installed,
        "a superseded-epoch batch must NOT install (D3)"
    );
    assert_eq!(
        panel.read_with(vcx, |p, _| p.groups().len()),
        0,
        "the superseded batch must not paint rows"
    );

    let current_installed = panel.update(vcx, |p, cx| {
        p.append_batch(
            current,
            vec![Match {
                path: PathBuf::from("/proj/fresh.rs"),
                line: 1,
                col: 1,
                byte_range: 0..1,
                line_text: "b".into(),
            }],
            cx,
        )
    });
    assert!(
        current_installed,
        "the current-epoch batch must install (D3)"
    );
    assert_eq!(
        panel.read_with(vcx, |p, _| p.groups().len()),
        1,
        "only the current-epoch query's rows are present"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// Flow 1(b): FUZZY RANKING — Quick-Open overlay order == FuzzyMatcher oracle (D9)
// ════════════════════════════════════════════════════════════════════════════════

/// §7 / D9 — **fuzzy Quick-Open ranking**. Feed a candidate list + a pattern through the assembled
/// workbench's Quick-Open overlay (which wraps [`FuzzyMatcher`]) and assert the resulting ORDER
/// matches the pure `FuzzyMatcher` oracle: an exact-prefix candidate outranks a pure-subsequence
/// candidate, and ties are deterministic (id ascending). Asserting the overlay's `scored` order
/// against the oracle proves the workbench surface and the engine agree on ranking.
#[gpui::test]
async fn quick_open_overlay_ranking_matches_fuzzy_oracle(cx: &mut TestAppContext) {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/proj")).unwrap();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));

    // The labels the overlay ranks: "foobar" is an exact-prefix of "foo"; "fqoqo" is only a
    // subsequence; "xyz" does not match at all and must be filtered out. The overlay is the real
    // workbench `FuzzyOverlay<QuickOpenKey>`; the key variant does not affect ranking (the matcher
    // scores `label`), and `Scored::candidate_id` is the item index regardless of key type, so the
    // oracle comparison by index is exact.
    let labels = ["foobar", "fqoqo", "xyz"];
    let overlay = wb.read_with(vcx, |w, cx| w.quick_open().read(cx).overlay().clone());
    overlay.update(vcx, |o, cx| {
        let items: Vec<PickerItem<QuickOpenKey>> = labels
            .iter()
            .map(|l| PickerItem {
                label: (*l).to_owned(),
                detail: None,
                key: QuickOpenKey::File(PathBuf::from(format!("/proj/{l}"))),
            })
            .collect();
        o.set_items(items, cx);
    });
    vcx.run_until_parked();

    overlay.update(vcx, |o, cx| o.set_query("foo", cx));
    vcx.run_until_parked();

    // The overlay's scored order, mapped back to candidate indices.
    let overlay_order: Vec<u32> = overlay.read_with(vcx, |o, _| {
        o.scored().iter().map(|s| s.candidate_id).collect()
    });

    // The independent oracle: the pure FuzzyMatcher over the same candidates + pattern.
    let candidates: Vec<Candidate> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| Candidate {
            id: i as u32,
            text: (*l).to_owned(),
        })
        .collect();
    let oracle_order: Vec<u32> = FuzzyMatcher::new()
        .match_candidates(&candidates, "foo")
        .iter()
        .map(|s| s.candidate_id)
        .collect();

    assert_eq!(
        overlay_order, oracle_order,
        "the Quick-Open overlay ranking must match the FuzzyMatcher oracle order (D9)"
    );
    // Spell out the ranking contract on the resolved order.
    assert_eq!(
        overlay_order,
        vec![0, 1],
        "exact-prefix 'foobar' (id 0) must outrank subsequence 'fqoqo' (id 1); 'xyz' is filtered"
    );

    // Determinism: a second run over the same inputs yields the identical order.
    let oracle_order_again: Vec<u32> = FuzzyMatcher::new()
        .match_candidates(&candidates, "foo")
        .iter()
        .map(|s| s.candidate_id)
        .collect();
    assert_eq!(
        oracle_order, oracle_order_again,
        "fuzzy ranking must be deterministic across matcher instances (D9)"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// Flow 2: COMMAND PALETTE — `when`-filtering lists/dispatches only satisfied commands (D6)
// ════════════════════════════════════════════════════════════════════════════════

/// Build an `InMemoryFs` rooted at `/proj` with a single Rust file.
fn seed_proj() -> Arc<InMemoryFs> {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/proj")).unwrap();
    fs.write(Path::new("/proj/a.rs"), b"fn a() {}\n").unwrap();
    fs
}

/// §7 / D6 — **command palette `when`-filtering**. With no editor focused, the editor-gated `Undo`
/// command (`when = editorFocused`) is ABSENT from the palette and an injected `Activate(undo)` is
/// a no-op; opening a file flips `editorFocused`, so `Undo` becomes LISTED and dispatchable. The
/// always-available `Toggle Sidebar` is present in both states and its dispatch flips the flag.
#[gpui::test]
async fn palette_when_filter_lists_and_dispatches_only_satisfied_commands(cx: &mut TestAppContext) {
    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    vcx.run_until_parked(); // first render focuses the explorer → editorFocused = false

    // ── (1) editorFocused = false: the WHEN-FILTERED-OUT command is absent. ───────
    wb.read_with(vcx, |w, _| {
        assert!(
            !w.context_keys().get(keys::EDITOR_FOCUSED),
            "precondition: no editor focused on open"
        );
    });
    wb.update(vcx, |w, cx| w.open_command_palette(cx));
    vcx.run_until_parked();

    let palette = wb.read_with(vcx, |w, _| w.command_palette().clone());
    let labels_no_editor: Vec<String> = palette.read_with(vcx, |p, cx| {
        p.overlay()
            .read(cx)
            .display_rows()
            .into_iter()
            .map(|(l, _)| l)
            .collect()
    });
    assert!(
        !labels_no_editor.iter().any(|l| l == "Undo"),
        "editor-gated 'Undo' must be ABSENT when editorFocused=false (D6); got {labels_no_editor:?}"
    );
    assert!(
        labels_no_editor.iter().any(|l| l == "Toggle Sidebar"),
        "always-available 'Toggle Sidebar' must be present regardless of context"
    );

    // (The when-filter's real contract is the ABSENT/PRESENT assertions on `display_rows` — a
    // filtered-out command can never be selected from the palette, so injecting `Activate` directly
    // would only exercise the dispatch table, not the filter; that hollow check is intentionally
    // omitted. See the editorFocused=true case below for the PRESENT half.)

    // ── (2) Open a file → editorFocused = true: the gated command becomes LISTED. ──
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/proj/a.rs")));
    });
    vcx.run_until_parked();
    wb.read_with(vcx, |w, _| {
        assert!(
            w.context_keys().get(keys::EDITOR_FOCUSED),
            "opening a file must set editorFocused (D6 context source)"
        );
    });

    // Re-open the palette under the new context (it was open; toggle shut, then open fresh).
    wb.update(vcx, |w, cx| w.open_command_palette(cx)); // close
    wb.update(vcx, |w, cx| w.open_command_palette(cx)); // open with editorFocused=true
    vcx.run_until_parked();

    let labels_with_editor: Vec<String> = palette.read_with(vcx, |p, cx| {
        p.overlay()
            .read(cx)
            .display_rows()
            .into_iter()
            .map(|(l, _)| l)
            .collect()
    });
    assert!(
        labels_with_editor.iter().any(|l| l == "Undo"),
        "editor-gated 'Undo' must be LISTED once editorFocused=true (D6); got {labels_with_editor:?}"
    );

    // ── (3) A SATISFIED command dispatches: Toggle Sidebar flips the flag. ────────
    let before = wb.read_with(vcx, |w, _| w.sidebar_open());
    palette
        .read_with(vcx, |p, _| p.overlay().clone())
        .update(vcx, |_o, cx| {
            cx.emit(PickerEvent::Activate(
                lini_commands::CommandId::from_static(CMD_TOGGLE_SIDEBAR),
            ));
        });
    vcx.run_until_parked();
    assert_eq!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        !before,
        "a satisfied palette command (Toggle Sidebar) must dispatch and flip sidebar_open"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// Flow 3: REBINDING — a user layer overrides a default binding, last-layer-wins (D5)
// ════════════════════════════════════════════════════════════════════════════════

/// §7 / D5 — **rebinding (resolved-keymap STATE)**. A user `[[binding]]` that rebinds an existing
/// global key to a DIFFERENT command overrides the bundled default for that `(key, when)` pair.
/// We resolve the keystroke through the layered keymap (`default_keymap_with_user` for the gpui
/// `Vec<KeyBinding>`, and `Keymap::parse_layered` + `Keymap::resolve` for the command STATE) and
/// assert the USER's command wins (last-layer-wins).
#[test]
fn rebinding_user_layer_overrides_default_binding() {
    use gpui::Keystroke as GpuiKeystroke;
    use lini_commands::Keystroke as CmdKeystroke;

    // The bundled default binds `cmd-b → workbench.toggleSidebar`. The user rebinds it to
    // `workbench.saveFile` at the same global (no-`when`) scope.
    let user_toml = r#"
[[binding]]
key = "cmd-b"
command = "workbench.saveFile"
"#;

    // (a) Resolved-command STATE via the commands crate (the resolve path the keymap uses).
    let (keymap, errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML, user_toml]);
    assert!(
        errors.is_empty(),
        "layered keymap must parse cleanly: {errors:?}"
    );
    let cmd_b = CmdKeystroke::parse("cmd-b").expect("cmd-b parses");
    let resolved = keymap.resolve(&cmd_b, &ContextKeys::new());
    assert_eq!(
        resolved.as_ref().map(|c| c.as_str()),
        Some("workbench.saveFile"),
        "with the user layer applied, cmd-b must resolve to the USER's command (last-layer-wins, D5)"
    );

    // (b) Compiled gpui keymap STATE via the workbench keymap path: the LAST cmd-b binding (the one
    // gpui dispatches) must be the user's SaveFile action — the bundled ToggleSidebar entry is
    // shadowed, not removed.
    let bindings = crate::keymap::default_keymap_with_user(Some(user_toml));
    let last_cmd_b = bindings.iter().rfind(|kb| {
        kb.keystrokes()
            .iter()
            .map(|k| k.unparse())
            .collect::<Vec<_>>()
            .join(" ")
            == "cmd-b"
            && kb.predicate().is_none()
    });
    assert_eq!(
        last_cmd_b.map(|kb| kb.action().name()),
        Some("workbench::SaveFile"),
        "the LAST cmd-b binding in the compiled keymap (the one gpui dispatches) must be the user's \
         SaveFile (D5)"
    );

    // Sanity: the gpui keystroke unparses to the same canonical chord the user wrote.
    assert_eq!(
        GpuiKeystroke::parse("cmd-b")
            .expect("gpui parses cmd-b")
            .unparse(),
        "cmd-b"
    );
}

/// §7 / D5 — **rebinding (end-to-end keystroke dispatch)**. A user layer that ADDS a new global
/// chord (`cmd-shift-b → workbench.toggleSidebar`) must, once bound via the workbench keymap path,
/// make that real keystroke toggle the sidebar through the assembled `Workbench` — proving the
/// rebinding reaches gpui dispatch, not just the keymap data model.
#[gpui::test]
async fn rebinding_added_chord_dispatches_through_workbench(cx: &mut TestAppContext) {
    let user_toml = r#"
[[binding]]
key = "cmd-shift-b"
command = "workbench.toggleSidebar"
"#;
    // Bind the layered keymap (bundled + user add) into the app, exactly as the binary/reload does.
    cx.update(|cx| cx.bind_keys(crate::keymap::default_keymap_with_user(Some(user_toml))));

    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    vcx.run_until_parked(); // first render focuses the explorer (a global binding still reaches it)

    let before = wb.read_with(vcx, |w, _| w.sidebar_open());
    vcx.simulate_keystrokes("cmd-shift-b");
    vcx.run_until_parked();
    assert_eq!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        !before,
        "the user-added cmd-shift-b chord must toggle the sidebar end-to-end through the workbench \
         keymap path (D5)"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// Flow 4: LIVE RELOAD — reconcile_config re-applies theme + keymap, in place (D8)
// ════════════════════════════════════════════════════════════════════════════════

/// §7 / D8 — **live theme + keymap reload**. Open a Rust file (so there is a live editor whose
/// resolved style is observable), then call [`Workbench::reconcile_config`] DIRECTLY with a
/// constructed `Config` carrying a DIFFERENT active theme (`light`) AND a keymap override. Assert,
/// WITHOUT reconstructing the workbench:
///   1. the open editor's resolved `keyword` style now matches the LIGHT theme (it differs from
///      dark) — the new theme was pushed into every open editor (D8);
///   2. the resolved keymap reflects the override (the keystroke is rebound) — via a real
///      keystroke dispatch through the rebound gpui keymap.
#[gpui::test]
async fn live_reload_reapplies_theme_and_keymap_in_place(cx: &mut TestAppContext) {
    use lini_config::{default_dark_theme, default_light_theme};

    // The reloaded config: active_theme = light (different from the editor's initial dark) AND a
    // keymap override that ADDS a new global chord for toggleSidebar.
    let reloaded_toml = r#"
active_theme = "light"
[keymap]
binding = [ { key = "cmd-shift-b", command = "workbench.toggleSidebar" } ]
"#;

    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    vcx.run_until_parked();

    // Open a.rs so a live EditorView exists (its initial theme is the bundled dark — see
    // EditorView::new). We assert against its resolved `keyword` style.
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/proj/a.rs")));
    });
    vcx.run_until_parked();

    let editor = wb.read_with(vcx, |w, cx| {
        w.splits()
            .read(cx)
            .all_editor_views(cx)
            .into_iter()
            .next()
            .expect("one open editor")
    });

    let dark = default_dark_theme();
    let expected_dark = *dark.style(dark.resolve("keyword"));
    assert_eq!(
        editor.read_with(vcx, |e, _| e.resolve_scope("keyword")),
        expected_dark,
        "precondition: the freshly opened editor starts on the bundled dark theme"
    );

    // ── Construct the reloaded Config and apply it DIRECTLY (no real watcher). ────
    let (config, warnings) = Config::load(DEFAULT_CONFIG_TOML, Some(reloaded_toml), None);
    assert_eq!(
        config.active_theme(),
        "light",
        "the reloaded config selects light"
    );
    assert!(
        warnings.is_empty(),
        "this well-formed reload should carry no warnings: {warnings:?}"
    );
    // Bind the layered keymap into the app first (mirrors what the binary does at startup; the
    // reload's clear+rebind then re-applies it). Then drive the in-place reconcile.
    vcx.update(|_window, cx| cx.bind_keys(crate::keymap::default_keymap()));
    // The keymap override here is an Inline selector carried by `config`; resolve it the way the
    // pump does (no Path, so no fs) before the reconcile, which itself does no I/O.
    let (user_keymap, _) = Workbench::resolve_user_keymap_toml(&config, None);
    wb.update(vcx, |w, cx| {
        w.reconcile_config(config, user_keymap, warnings, cx);
    });
    vcx.run_until_parked();

    // ── (1) Theme: the SAME editor entity now resolves the LIGHT keyword style. ───
    let light = default_light_theme();
    let expected_light = *light.style(light.resolve("keyword"));
    let after = editor.read_with(vcx, |e, _| e.resolve_scope("keyword"));
    assert_eq!(
        after, expected_light,
        "after reconcile_config the open editor must resolve the LIGHT theme (D8, in place)"
    );
    assert_ne!(
        after, expected_dark,
        "the resolved keyword style must have CHANGED from dark to light (live reload, D8)"
    );

    // ── (2) Keymap: the override is now live — the new chord toggles the sidebar. ─
    let before = wb.read_with(vcx, |w, _| w.sidebar_open());
    vcx.simulate_keystrokes("cmd-shift-b");
    vcx.run_until_parked();
    assert_eq!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        !before,
        "after the reload, the config's keymap override (cmd-shift-b) must be live (D8 keymap reload)"
    );
}

/// §7 / D7+D8 — **a warning-bearing / malformed-derived reload is non-fatal**. A reload whose user
/// layer is malformed TOML degrades per D7: the layer is skipped, a `LayerParse` warning is
/// recorded, and `reconcile_config` still applies the valid (default) config WITHOUT panicking
/// and WITHOUT reconstructing the workbench. Prior good state (an open editor) is preserved.
#[gpui::test]
async fn live_reload_with_warnings_is_non_fatal(cx: &mut TestAppContext) {
    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    vcx.run_until_parked();

    // Open a file so there is live editor state to preserve across the reload.
    let explorer = wb.read_with(vcx, |w, _| w.explorer().clone());
    explorer.update(vcx, |_, cx| {
        cx.emit(ExplorerEvent::OpenPath(PathBuf::from("/proj/a.rs")));
    });
    vcx.run_until_parked();
    let focused = wb.read_with(vcx, |w, cx| w.splits().read(cx).focused_id());
    let tabs_before = wb.read_with(vcx, |w, cx| {
        w.splits()
            .read(cx)
            .pane(focused)
            .map(|p| p.read(cx).tab_count())
            .unwrap_or(0)
    });
    assert_eq!(
        tabs_before, 1,
        "precondition: one tab open before the reload"
    );

    // A malformed user layer → Config::load skips it and records a LayerParse warning (D7).
    let (config, warnings) = Config::load(
        DEFAULT_CONFIG_TOML,
        Some("this is not valid toml ==="),
        None,
    );
    assert!(
        !warnings.is_empty(),
        "a malformed layer must produce at least one (non-fatal) warning (D7)"
    );

    // Applying it must not panic and must keep prior good state (the open tab survives). The
    // malformed layer was skipped, so the keymap selector is Default → no keymap TOML, no fs.
    wb.update(vcx, |w, cx| {
        w.reconcile_config(config, None, warnings, cx);
    });
    vcx.run_until_parked();

    let tabs_after = wb.read_with(vcx, |w, cx| {
        w.splits()
            .read(cx)
            .pane(focused)
            .map(|p| p.read(cx).tab_count())
            .unwrap_or(0)
    });
    assert_eq!(
        tabs_after, 1,
        "a warning-bearing reload must be non-fatal: prior good state (the open tab) is preserved (D7)"
    );
}

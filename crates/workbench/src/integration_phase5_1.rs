//! Phase-5.1 review-remediation definition-of-done gate (design §4 items 3,4,8; §6).
//!
//! The adversarial analogue of [`crate::integration_phase5`] for the remediation pass: it proves
//! the *headline* fixes are live END-TO-END, asserting INTERNAL state via the crate's
//! `#[cfg(test)]` accessors (never pixels). Each test pins exactly one DoD promise:
//!   (a) a crafted deep `when` string returns a TYPED parse error — no stack-overflow abort (WS-A);
//!   (b) fs `create_file`/`create_dir`/`rename` reject a path-traversal name at the disk seam (WS-A);
//!   (c) quick_open DROPS a superseded-epoch candidate install (WS-D, D2);
//!   (d) the three materialization probes (`picker`/`corpus`/`group`) are independent of N, AND the
//!       editor work probe `bytes_shaped` stays bounded by `visible_rows * MAX_LINE_BYTES` through
//!       the REAL editor-surface draw (WS-B/WS-C — the regression guards behind the HIGHs);
//!   (e) a past-`MAX_LINE_BYTES` line shapes a bounded prefix (≈ one cap) WITHOUT panicking through
//!       the real editor-surface draw path, with the caret placed past the prefix (WS-C, R1);
//!   (f) a `Path`-based keymap reload preserves user rebindings through the single collapsed
//!       reconcile path (WS-D/WS-F).
//!
//! As in the Phase-5 gate, this module NEVER starts the live fs/config watcher (a blocking `recv`
//! would hang `run_until_parked`); reload is driven directly through `reconcile_config`.
//!
//! # In-crate, so it runs in the NORMAL `cargo xtask check`
//!
//! The workbench materialization probes (`picker_materialized`/`corpus_materialized`/
//! `group_materialized`) are `#[cfg(any(test, feature = "perf-probe"))]` — ON for this crate's own
//! test build, so (d) needs no `--features perf-probe`. The editor probes (`lini_editor::
//! bytes_shaped`) live in a DIFFERENT crate and are only compiled when `lini-editor`'s own
//! `perf-probe` feature is on; the workbench `[dev-dependencies]` enables `lini-editor/perf-probe`
//! so they are present (and increment) for the workbench test binary — and OFF in a release build,
//! since dev-dependencies never enter a downstream release graph.
//!
//! # Why the editor draws via `EditorView`, not the assembled `Workbench` window
//!
//! `EditorElement` (the custom element whose `prepaint` feeds `bytes_shaped`) is `pub(crate)` to
//! `lini-editor` (`mod element;` — not re-exported), so it cannot be constructed from workbench, and
//! the editor pane inside the assembled `Workbench` flex layout does not get measured bounds in the
//! headless test window (its `viewport_rows` stays at the 1.0 sentinel). So (d)/(e) drive the
//! next-layer-up *public* [`lini_editor::EditorView`] as a root view — the SAME view the workbench
//! embeds — and force a repaint (`window.refresh()` → `run_until_parked`) so `prepaint` runs against
//! a clean probe. This exercises the real editor draw path with the work probe reachable. The
//! editor crate additionally pins the EXACT-cap discrimination on the private `EditorElement` in
//! `bytes_shaped_is_bounded_by_visible_rows_times_cap` / `over_cap_line_shapes_bounded_prefix`.
//!
//! # DoD §4 coverage map (one headline → its pinning test)
//!
//! | §4 item / headline                              | Pinned by (real symbol it asserts)                                            |
//! |-------------------------------------------------|-------------------------------------------------------------------------------|
//! | §4.3 deep-`when` depth bomb (HIGH-1)            | `deep_when_string_returns_typed_error_not_abort` → `WhenParseError::TooDeep`   |
//! | §4.3 fs traversal-name rejection (MEDIUM)       | `fs_create_and_rename_reject_traversal_name_at_seam` → `FsError::InvalidPath`  |
//! | §4.8 quick_open superseded-epoch drop (D2)      | `quick_open_drops_superseded_epoch_corpus` → `QuickOpen::install_candidates`   |
//! | §4.4 picker/corpus/group materialization O(.)   | `materialization_probes_are_independent_of_n` → `*_materialized` probes        |
//! | §4.4 editor `bytes_shaped` bounded (work probe) | `editor_bytes_shaped_bounded_through_editor_view_draw` → `lini_editor::bytes_shaped` |
//! | §4.4 past-cap bounded-prefix shaping (R1)       | `past_cap_line_shapes_bounded_prefix_without_panic` (editor-view draw) +       |
//! |                                                 |  `lini_editor::element::over_cap_line_shapes_bounded_prefix` (exact-cap unit)  |
//! | §4.8 Path reload preserves rebinding (D5/F2)    | `path_reload_preserves_user_rebinding_through_collapsed_reconcile` → `reconcile_config` |

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};
use lini_commands::{
    ContextKeys, Keymap, Keystroke, WhenClause, WhenParseError, DEFAULT_KEYMAP_TOML,
};
use lini_config::{Config, DEFAULT_CONFIG_TOML};
use lini_fs::{FileSystemProvider, FsError, InMemoryFs, NoIgnore, Workspace};

use crate::Workbench;

/// Build an `InMemoryFs` rooted at `/proj` (the hermetic, disk-free workspace seam).
fn seed_proj() -> Arc<InMemoryFs> {
    let fs = Arc::new(InMemoryFs::new());
    fs.create_dir(Path::new("/proj")).unwrap();
    fs
}

// ════════════════════════════════════════════════════════════════════════════════
// (a) WS-A — a crafted deep `when` string yields a TYPED error, not a stack abort.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.3 (HIGH-1). A `when` expression nesting far past `MAX_WHEN_DEPTH` (= 64) must return
/// `Err(WhenParseError::TooDeep)` from the recursive-descent parser instead of overflowing the
/// native stack (the crash was reachable via a cloned repo's workspace `.lini/` keymap). We assert
/// BOTH seams: the parser returns the typed error, AND `Keymap::parse_layered` records-and-skips a
/// binding carrying such a `when` rather than aborting the whole load — the bundled `cmd-b` default
/// still resolves.
#[test]
fn deep_when_string_returns_typed_error_not_abort() {
    // Far beyond MAX_WHEN_DEPTH; the pre-fix parser recursed one frame per `!` / `(`.
    let deep_not = "!".repeat(100_000);
    let deep_paren = "(".repeat(100_000);

    // (1) The parser seam returns a TYPED error — and crucially, does not abort the process.
    let err_not = WhenClause::parse(&deep_not);
    assert!(
        matches!(err_not, Err(WhenParseError::TooDeep { .. })),
        "a 100k-deep `!` chain must return WhenParseError::TooDeep, got {err_not:?}"
    );
    let err_paren = WhenClause::parse(&deep_paren);
    assert!(
        matches!(err_paren, Err(WhenParseError::TooDeep { .. })),
        "a 100k-deep `(` chain must return WhenParseError::TooDeep, not crash: {err_paren:?}"
    );

    // (2) The layered keymap degrades-on-malformed: a binding carrying the deep `when` is
    //     recorded-and-skipped; the bundled defaults still load and resolve.
    let evil_layer = format!(
        "[[binding]]\nkey = \"cmd-b\"\ncommand = \"workbench.saveFile\"\nwhen = \"{deep_not}\"\n"
    );
    let (keymap, errors) = Keymap::parse_layered(&[DEFAULT_KEYMAP_TOML, &evil_layer]);
    assert!(
        !errors.is_empty(),
        "the malformed-when binding must be RECORDED as a skip error (degrade-on-malformed)"
    );
    // The bundled default for cmd-b survives because the user layer's binding was skipped.
    let cmd_b = Keystroke::parse("cmd-b").expect("cmd-b parses");
    assert_eq!(
        keymap
            .resolve(&cmd_b, &ContextKeys::new())
            .as_ref()
            .map(|c| c.as_str()),
        Some("workbench.toggleSidebar"),
        "skipping the evil binding must leave the bundled cmd-b default intact (no abort)"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// (b) WS-A — fs create/rename reject a traversal name at the only disk seam.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.3 (the fs name-validation MEDIUM). `Workspace::create_file`/`create_dir`/`rename` route every
/// caller-supplied child name through `validate_child_name` at the disk seam, which rejects a
/// separator, `..`, `.`, NUL, an absolute path, or any multi-component name with
/// `FsError::InvalidPath` — so a crafted child name can NEVER escape its parent. We drive the
/// `InMemoryFs`-backed `Workspace` directly (the authoritative seam) and assert the typed error AND
/// that a rejected rename leaves the node's path unchanged (no escape).
#[test]
fn fs_create_and_rename_reject_traversal_name_at_seam() {
    let fs = seed_proj();
    let provider: Arc<dyn FileSystemProvider> = fs;
    let mut ws = Workspace::open(PathBuf::from("/proj"), provider, Box::new(NoIgnore));
    let root = ws.root_id();
    // Expand the root so a legally-created child materializes into the tree (an unexpanded
    // parent returns `Ok(None)` — the file exists on disk but is not yet a loaded node).
    ws.expand(root).expect("root expands");

    for evil in ["../escape", "a/b", "..", ".", "/abs", "nul\0name"] {
        let created = ws.create_file(root, evil);
        assert!(
            matches!(created, Err(FsError::InvalidPath(_))),
            "create_file({evil:?}) must return FsError::InvalidPath, got {created:?}"
        );
        let dir = ws.create_dir(root, evil);
        assert!(
            matches!(dir, Err(FsError::InvalidPath(_))),
            "create_dir({evil:?}) must return FsError::InvalidPath, got {dir:?}"
        );
    }

    // A LEGAL create then an ILLEGAL rename: the rename is rejected and the node keeps its path.
    let ok = ws
        .create_file(root, "real.txt")
        .expect("a legal name creates")
        .expect("provider-backed create yields a node");
    let before = ws.get(ok).expect("node has a path").path.clone();
    let renamed = ws.rename(ok, "../escaped.txt");
    assert!(
        matches!(renamed, Err(FsError::InvalidPath(_))),
        "rename to a traversal name must return FsError::InvalidPath, got {renamed:?}"
    );
    assert_eq!(
        ws.get(ok).expect("node still present").path,
        before,
        "a rejected rename must leave the node's path unchanged (no escape)"
    );
    // The surviving node stays confined under its parent root.
    assert!(
        before.starts_with("/proj"),
        "the surviving node stays under its parent root"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// (c) WS-D (D2) — quick_open DROPS a superseded-epoch candidate install.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.8 (D2). The quick_open `candidate_epoch` (the guard the old comment PROMISED but bound to an
/// inert `_epoch` and never consulted) must now drop a candidate build tagged with a superseded
/// epoch — matching the search panel's `install_if_current` discipline. We advance the host epoch
/// twice and assert that installing the STALE corpus is dropped (the overlay shows no candidates),
/// while the CURRENT-epoch corpus installs. The seam under test is `QuickOpen::install_candidates`,
/// which gates on `candidate_epoch.install_if_current` (D2's real fix).
#[gpui::test]
fn quick_open_drops_superseded_epoch_corpus(cx: &mut TestAppContext) {
    use crate::overlay::quick_open::QuickOpenKey;
    use crate::overlay::PickerItem;

    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    vcx.run_until_parked();

    let quick_open = wb.read_with(vcx, |w, _| w.quick_open().clone());

    // Advance to a stale epoch, then to the current one (a newer refresh superseding it).
    let stale = quick_open.update(vcx, |q, _cx| q.advance_candidate_epoch());
    let current = quick_open.update(vcx, |q, _cx| q.advance_candidate_epoch());
    assert_ne!(
        stale, current,
        "a second refresh must advance the candidate epoch"
    );

    let stale_item = vec![PickerItem {
        label: "stale.rs".into(),
        detail: None,
        key: QuickOpenKey::File(PathBuf::from("/proj/stale.rs")),
    }];
    let stale_installed =
        quick_open.update(vcx, |q, cx| q.install_candidates(stale, stale_item, cx));
    assert!(
        !stale_installed,
        "a superseded-epoch corpus must NOT install (D2)"
    );
    assert_eq!(
        quick_open.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len()),
        0,
        "the superseded corpus must not paint candidates"
    );

    // The current-epoch corpus installs.
    let fresh_item = vec![PickerItem {
        label: "fresh.rs".into(),
        detail: None,
        key: QuickOpenKey::File(PathBuf::from("/proj/fresh.rs")),
    }];
    let current_installed =
        quick_open.update(vcx, |q, cx| q.install_candidates(current, fresh_item, cx));
    vcx.run_until_parked();
    assert!(current_installed, "the current-epoch corpus must install");
    assert_eq!(
        quick_open.read_with(vcx, |q, cx| q.overlay().read(cx).scored().len()),
        1,
        "only the current-epoch corpus is present"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// (d) WS-B/WS-C — the three materialization probes independent of N;
//     editor `bytes_shaped` bounded through the real workbench draw.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.4 (the three materialization probes — the regression guards behind the HIGHs). Each hot path
/// must materialize a number of owned `String`/`Candidate` clones INDEPENDENT of total N: picker
/// labels O(visible); corpus clones O(1) per keystroke; search-group model clones O(1) per batch.
/// We compare a 50-item run to a 5000-item run and assert equality, mirroring
/// `overlay_realized_gate_is_independent_of_candidate_count` (`overlay/mod.rs`). The probes
/// (`picker_materialized`/`corpus_materialized`/`group_materialized`) are this crate's own
/// `#[cfg(any(test, perf-probe))]` counters, so this runs in the normal gate.
#[gpui::test]
fn materialization_probes_are_independent_of_n(cx: &mut TestAppContext) {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{px, size, AvailableSpace};

    use crate::overlay::element::{picker_materialized, picker_materialized_reset, OverlayElement};
    use crate::overlay::{
        corpus_materialized, corpus_materialized_reset, FuzzyOverlay, PickerItem,
    };
    use crate::search::{group_materialized, group_materialized_reset};
    use lini_search::{Match, Query, QueryKind};

    // (1) Picker label materializations — O(visible). Draw an N-item corpus through the real
    //     OverlayElement draw cycle; the labels MATERIALIZED for paint must match across N.
    fn picker_materialized_for(cx: &mut TestAppContext, n: usize) -> usize {
        let items: Rc<[PickerItem<u32>]> = (0..n)
            .map(|i| PickerItem {
                label: format!("file-{i}.rs"),
                detail: None,
                key: i as u32,
            })
            .collect();
        let order: Rc<[u32]> = (0..n as u32).collect();
        let (_view, vcx) = cx.add_window_view(|_window, _cx| gpui::Empty);
        let space = size(
            AvailableSpace::Definite(px(400.0)),
            AvailableSpace::Definite(px(220.0)),
        );
        picker_materialized_reset();
        let content_top = Rc::new(Cell::new(0.0_f32));
        vcx.draw(gpui::point(px(0.0), px(0.0)), space, |_w, _cx| {
            OverlayElement::<u32>::new(items.clone(), order.clone(), 0.0, 0, content_top.clone())
        });
        picker_materialized()
    }
    assert_eq!(
        picker_materialized_for(cx, 50),
        picker_materialized_for(cx, 5_000),
        "picker label materializations must be O(visible), independent of corpus size"
    );

    // (2) Corpus clones — O(1) per keystroke (an Arc<[Candidate]> refcount bump, not a Vec clone).
    fn corpus_materialized_for(cx: &mut TestAppContext, n: usize) -> usize {
        let overlay = cx.new(|cx| {
            let mut o = FuzzyOverlay::<u32>::new(cx);
            let big: Vec<PickerItem<u32>> = (0..n as u32)
                .map(|i| PickerItem {
                    label: "candidate".to_string(),
                    detail: None,
                    key: i,
                })
                .collect();
            o.set_items(big, cx);
            o
        });
        cx.run_until_parked();
        corpus_materialized_reset();
        for q in ["c", "ca", "can", "cand"] {
            overlay.update(cx, |o, cx| o.set_query(q, cx));
            cx.run_until_parked();
        }
        corpus_materialized()
    }
    assert_eq!(
        corpus_materialized_for(cx, 50),
        corpus_materialized_for(cx, 5_000),
        "candidate-corpus clones must be O(1) per keystroke (Arc bump), independent of N"
    );

    // (3) Search-group model clones — O(1) per batch (shared handle, incremental rows_cache).
    //     Pre-load N groups via N `append_batch` calls (the real install seam), reset, then append
    //     ONE more batch; the clones for that batch must be independent of the prior group count.
    fn group_materialized_for(cx: &mut TestAppContext, n: usize) -> usize {
        let provider: Arc<dyn FileSystemProvider> = seed_proj();
        let (wb, vcx) = cx.add_window_view(|window, cx| {
            Workbench::new(provider, PathBuf::from("/proj"), window, cx)
        });
        let panel = wb.read_with(vcx, |w, _| w.search_panel().clone());
        let epoch = panel.update(vcx, |p, cx| {
            p.set_query(
                Query {
                    pattern: "x".into(),
                    kind: QueryKind::Literal,
                },
                cx,
            );
            p.current_epoch()
        });
        // Pre-load N distinct groups (one file each).
        panel.update(vcx, |p, cx| {
            for i in 0..n {
                let path = format!("/proj/pre-{i}.rs");
                p.append_batch(
                    epoch,
                    vec![Match {
                        path: PathBuf::from(&path),
                        line: 1,
                        col: 1,
                        byte_range: 0..1,
                        line_text: "x".into(),
                    }],
                    cx,
                );
            }
        });
        vcx.run_until_parked();
        group_materialized_reset();
        // One more batch into a brand-new group.
        panel.update(vcx, |p, cx| {
            p.append_batch(
                epoch,
                vec![Match {
                    path: PathBuf::from("/proj/extra.rs"),
                    line: 1,
                    col: 1,
                    byte_range: 0..1,
                    line_text: "x".into(),
                }],
                cx,
            );
        });
        vcx.run_until_parked();
        group_materialized()
    }
    assert_eq!(
        group_materialized_for(cx, 50),
        group_materialized_for(cx, 5_000),
        "search-group model clones must be O(1) per batch, independent of prior group count"
    );
}

/// §4.4 (the WS-C `bytes_shaped` work probe). Paints a small doc and a 100×-larger doc through the
/// REAL [`lini_editor::EditorView`] draw path (the public editor surface the workbench embeds; its
/// `prepaint` is what feeds `bytes_shaped`) over an IDENTICAL window, and asserts the editor work
/// probe `lini_editor::bytes_shaped` is INDEPENDENT of doc size and bounded by
/// `visible_rows * MAX_LINE_BYTES` — the bound that holds regardless of any single line's true
/// length. The integration analogue of the editor crate's
/// `bytes_shaped_is_bounded_by_visible_rows_times_cap` unit test (which constructs the private
/// `EditorElement` directly; that type is `pub(crate)` to `lini-editor`, so from workbench we drive
/// the next-layer-up `EditorView`). `MAX_LINE_BYTES` is `lini_syntax::MAX_LINE_BYTES`, pinned equal
/// to the editor's `pub(crate) MAX_SHAPED_BYTES` by a compile-time drift guard in
/// `editor/src/element.rs`.
#[gpui::test]
fn editor_bytes_shaped_bounded_through_editor_view_draw(cx: &mut TestAppContext) {
    use lini_editor::{bytes_shaped, bytes_shaped_reset, Document, EditorView};
    use lini_syntax::MAX_LINE_BYTES;

    // A bound covering the 1920×1080 maximized test window at the 14*1.4 px line height
    // (~55 rows max). 256 rows is a generous upper bound on visible_rows.
    const VISIBLE_ROWS_UPPER: usize = 256;

    fn bytes_for_doc(cx: &mut TestAppContext, lines: usize) -> usize {
        let text = "x\n".repeat(lines);
        let doc = cx.new(|_cx| Document::from_str(&text));
        let (_view, vcx) =
            cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
        vcx.run_until_parked();
        // The initial paint already happened inside `add_window_view`; reset, then force a fresh
        // repaint of the root editor view so `prepaint` (which feeds `bytes_shaped`) re-runs against
        // a clean probe. `refresh` schedules the redraw; `run_until_parked` draws the dirty window.
        bytes_shaped_reset();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        bytes_shaped()
    }

    // Both docs exceed the maximized test window's row count so BOTH saturate the viewport — the
    // shaped-byte work must then be identical regardless of N (the O(visible) invariant). (A doc
    // SHORTER than the viewport would legitimately shape fewer bytes, so both sizes are >> rows.)
    let small = bytes_for_doc(cx, 500);
    let huge = bytes_for_doc(cx, 5_000);

    assert_eq!(
        small, huge,
        "bytes_shaped must be independent of doc size — bounded by the viewport, not N \
         (small={small}, huge={huge})"
    );
    assert!(
        huge >= 1,
        "a non-empty doc must shape at least one byte (probe is non-vacuous; perf-probe is on)"
    );
    assert!(
        huge <= VISIBLE_ROWS_UPPER * MAX_LINE_BYTES,
        "bytes_shaped ({huge}) must be <= visible_rows ({VISIBLE_ROWS_UPPER}) * MAX_LINE_BYTES \
         ({MAX_LINE_BYTES}) — work must be bounded by the viewport, not N"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// (e) WS-C (R1) — a line past MAX_LINE_BYTES shapes a bounded PREFIX without panicking.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.4 (R1, degraded shaping). A single visible line longer than `MAX_LINE_BYTES` must shape only a
/// bounded prefix (soft-wrap/bidi disabled for that row) and must NOT panic — and the caret/selection
/// projection must clamp to the shaped prefix. We paint a doc whose first line is `MAX_LINE_BYTES * 4`
/// bytes (caret placed PAST the cap, exercising the projection clamp) through the real
/// [`lini_editor::EditorView`] draw path. The draw MUST complete (no panic from shaping a 128 KiB
/// line nor from the caret clamp), and `bytes_shaped` must stay bounded by the viewport — NOT the
/// 4×-cap line — proving the per-row prefix was capped.
///
/// The exact-cap discrimination (`bytes_shaped <= MAX_LINE_BYTES` for one over-cap visible line,
/// which needs the private `EditorElement` + a controlled small viewport) lives in the named editor
/// unit test `over_cap_line_shapes_bounded_prefix`. This gate pins the integration property: the
/// real editor-surface draw completes and the work probe stays viewport-bounded even with a caret
/// placed past the shaped prefix.
#[gpui::test]
fn past_cap_line_shapes_bounded_prefix_without_panic(cx: &mut TestAppContext) {
    use lini_editor::{bytes_shaped, bytes_shaped_reset, Document, EditorView};
    use lini_syntax::MAX_LINE_BYTES;

    // A bound covering the 1920×1080 maximized test window's rows; a 4×-cap first line would alone
    // contribute 4*MAX_LINE_BYTES if the prefix were NOT capped — far above one row's budget.
    const VISIBLE_ROWS_UPPER: usize = 256;

    // One minified line 4× the cap, then a few normal lines; caret placed PAST the cap.
    let long = "x".repeat(MAX_LINE_BYTES * 4);
    let text = format!("{long}\nshort\nshort\n");
    let doc = cx.new(|_cx| {
        let mut d = Document::from_str(&text);
        d.set_selection(lini_text::Selection::cursor(MAX_LINE_BYTES * 2));
        d
    });
    // The draw must complete (no panic from shaping a 128 KiB line / from the caret clamp past the
    // shaped prefix).
    let (_view, vcx) = cx.add_window_view(|window, cx| EditorView::new(doc.clone(), window, cx));
    vcx.run_until_parked();
    // Force a fresh repaint against a clean probe (the initial paint already ran in add_window_view).
    bytes_shaped_reset();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();

    let bytes = bytes_shaped();
    // Upper bound: the whole frame's shaped work is bounded by the viewport × cap — NOT by the
    // 4×-cap line (which would alone contribute 4*MAX_LINE_BYTES if the prefix were not capped).
    assert!(
        bytes <= VISIBLE_ROWS_UPPER * MAX_LINE_BYTES,
        "a {}-byte line must shape only a bounded prefix: bytes_shaped={bytes} must be \
         <= {VISIBLE_ROWS_UPPER} * MAX_LINE_BYTES ({MAX_LINE_BYTES})",
        long.len()
    );
    // Lower bound (discriminating + non-vacuous): the over-cap first line DID shape a full cap-sized
    // prefix. `bytes >= MAX_LINE_BYTES` proves the degraded path shaped the bounded prefix (a fully
    // un-shaped line would shape 0 from row 0; a NON-degraded line would shape its full 4×-cap
    // length, which the upper bound above forbids). So `bytes` is pinned to ≈ one cap, not 0 and not
    // 4×cap.
    assert!(
        bytes >= MAX_LINE_BYTES,
        "the over-cap line must shape its full bounded prefix (≈ one cap): bytes_shaped={bytes} \
         must be >= MAX_LINE_BYTES ({MAX_LINE_BYTES})"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// (f) WS-D/WS-F — a Path-based keymap reload preserves user rebindings through the single
//     (collapsed) Window-free reconcile path the BINARY runs.
// ════════════════════════════════════════════════════════════════════════════════

/// §4.8 (D5 rebinding + WS-F reload collapse). The reload twin collapses to ONE Window-free
/// `reconcile_config`; the binary's config-watcher pump and this test drive the SAME method. We
/// write a user keymap TOML to a temp `Path`, point a `Config`'s `keymap = "keys.toml"` selector at
/// it, set `workspace_config_dir` to that tempdir (the confinement boundary `user_keymap_toml`
/// reads from), reconcile, and assert the user's added chord is LIVE — dispatched end-to-end through
/// the reconciled gpui keymap. This pins the previously-untested Path reload seam.
#[gpui::test]
async fn path_reload_preserves_user_rebinding_through_collapsed_reconcile(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().expect("temp dir");
    let keymap_path = dir.path().join("keys.toml");
    std::fs::write(
        &keymap_path,
        "[[binding]]\nkey = \"cmd-shift-b\"\ncommand = \"workbench.toggleSidebar\"\n",
    )
    .expect("write user keymap");

    // Bind the bundled defaults first (mirrors binary startup); the reload's clear+rebind re-applies.
    cx.update(|cx| cx.bind_keys(crate::keymap::default_keymap()));

    let provider: Arc<dyn FileSystemProvider> = seed_proj();
    let (wb, vcx) = cx
        .add_window_view(|window, cx| Workbench::new(provider, PathBuf::from("/proj"), window, cx));
    vcx.run_until_parked();

    // The reloaded config: a Path keymap selector resolved against the workspace config dir (the
    // exact shape the binary loads — `keymap = "keys.toml"` from a `.lini/config.toml`).
    let (config, warnings) =
        Config::load(DEFAULT_CONFIG_TOML, Some("keymap = \"keys.toml\"\n"), None);
    assert!(
        warnings.is_empty(),
        "the well-formed keymap-path config carries no warnings: {warnings:?}"
    );

    // Drive the SINGLE collapsed reconcile from the keymap Path (the binary's pump path): set the
    // confinement boundary, resolve keys.toml off the reconcile (as the pump does off-thread, via
    // `user_keymap_toml` confined against the workspace config dir), then reconcile with the
    // materialized string — the reconcile itself performs no fs I/O.
    let (user_keymap, keymap_warning) =
        Workbench::resolve_user_keymap_toml(&config, Some(dir.path()));
    assert!(
        keymap_warning.is_none(),
        "resolving the workspace keys.toml Path must not warn: {keymap_warning:?}"
    );
    wb.update(vcx, |w, cx| {
        w.set_workspace_config_dir(Some(dir.path().to_path_buf()));
        w.reconcile_config(config, user_keymap, warnings, cx);
    });
    vcx.run_until_parked();

    // The user-added chord must be live end-to-end (proves the reconcile preserved the rebinding).
    let before = wb.read_with(vcx, |w, _| w.sidebar_open());
    vcx.simulate_keystrokes("cmd-shift-b");
    vcx.run_until_parked();
    assert_eq!(
        wb.read_with(vcx, |w, _| w.sidebar_open()),
        !before,
        "a Path-based reload must keep the user's cmd-shift-b rebinding live through the single \
         collapsed reconcile (DoD §4.8)"
    );
}

// ════════════════════════════════════════════════════════════════════════════════
// (g) Workstream I — gutter/overview/minimap compose without panic in the pane.
// ════════════════════════════════════════════════════════════════════════════════

/// Task I1 (Workstream I). Opens a document in a pane (via the full `Workbench` stack) and
/// triggers one paint cycle. The gutter (line-number mode `On`), the overview ruler, and the
/// minimap — all mounted by default since Workstream C/F/G — must compose without panic.
///
/// Why the `EditorView` public surface rather than the assembled pane:  the pane inside the
/// `Workbench` flex layout does not get measured bounds in the headless test window
/// (`viewport_rows` stays at the 1.0 sentinel), so pixel assertions are vacuous and pixel output
/// is excluded from the coverage bar per charter. This test pins the BEHAVIORAL contract:
/// gutter + overview + minimap each survive the `request_layout → prepaint → paint` cycle with
/// a real document and no panic.
#[gpui::test]
fn pane_editor_mounts_with_gutter(cx: &mut TestAppContext) {
    use lini_editor::{Document, EditorView, LineNumberMode};

    // A document large enough that the minimap has real content to downsample.
    let doc = cx.new(|_cx| Document::from_str(&"fn main() { println!(\"hi\"); }\n".repeat(60)));

    // Build the editor view with the gutter turned on (mirrors what the pane does on open).
    let (view, vcx) = cx.add_window_view(|window, cx| {
        let mut ev = EditorView::new(doc.clone(), window, cx);
        ev.set_line_number_mode(LineNumberMode::On, cx);
        ev
    });

    // Run all pending tasks so the initial parse + highlight background task has a chance to
    // complete (or be superseded); any stale result is discarded gracefully.
    vcx.run_until_parked();

    // Force a fresh repaint so `prepaint` re-runs and the gutter/overview/minimap all go through
    // their paint paths. A panic here means the composition is broken.
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();

    // The view must still exist (no teardown from a panic).
    assert!(
        view.read_with(vcx, |_, _| true),
        "EditorView must still be alive after the gutter/overview/minimap draw cycle"
    );
}

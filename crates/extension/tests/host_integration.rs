//! Phase-6 wasmtime host integration (DoD §4): load the real `word-count` component and prove the
//! full pipeline — `activate` -> `read-text` (host import, capability-gated) -> `set-status-item`
//! with the right live count — plus `on-change` recompute. The guest is built by `cargo xtask
//! build-fixtures`; the host runs headlessly (no GPUI), driven by `pollster::block_on`.
//!
//! Self-skipping: if the fixture `.wasm` is absent (machine never ran `build-fixtures`), each test
//! returns early with a hint so `cargo test --workspace` / `cargo xtask check` stay green. CI builds
//! the fixture, so the round-trip actually executes there (and locally, once the fixture is built).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;
use lini_extension::capability::Capability;
use lini_extension::limits::{MAX_ACTIVATION_DEADLINE, MAX_GUEST_MEMORY_BYTES};
use support::{
    bare_host, host, spin_and_grow_component, word_count_component, FakeEditor, FakeStatusBar,
};

/// Independent host-side oracle: the word count of the same buffer the guest reads, computed with a
/// separate code path (`split_whitespace`) so the assertion does not trust the guest's own count.
fn oracle_count(text: &str) -> u32 {
    text.split_whitespace().count() as u32
}

#[test]
fn activate_reads_buffer_and_sets_status_item_with_word_count() {
    let Some(path) = word_count_component() else {
        eprintln!("skipping: run `cargo xtask build-fixtures` to build the word-count component");
        return;
    };
    pollster::block_on(async {
        let editor = FakeEditor::with("the quick brown fox jumps");
        let status = FakeStatusBar::default();
        let mut h = host(editor.clone(), status.clone());

        let component = h.load_component(&path).await.unwrap();
        let mut inst = h.instantiate(component).await.unwrap();
        inst.activate(&mut h).await.unwrap();

        let (id, text) = status
            .last
            .lock()
            .unwrap()
            .clone()
            .expect("status item set");
        assert_eq!(id, "word-count.count");
        assert_eq!(
            text,
            format!("{} words", oracle_count("the quick brown fox jumps"))
        );
        assert_eq!(text, "5 words");
    });
}

#[test]
fn on_change_recomputes_the_count() {
    let Some(path) = word_count_component() else {
        eprintln!("skipping: run `cargo xtask build-fixtures` to build the word-count component");
        return;
    };
    pollster::block_on(async {
        let editor = FakeEditor::with("one two");
        let status = FakeStatusBar::default();
        let mut h = host(editor.clone(), status.clone());

        let component = h.load_component(&path).await.unwrap();
        let mut inst = h.instantiate(component).await.unwrap();
        inst.activate(&mut h).await.unwrap();
        assert_eq!(status.last.lock().unwrap().clone().unwrap().1, "2 words");

        *editor.text.lock().unwrap() = "one two three four".to_string();
        inst.on_change(&mut h).await.unwrap();
        assert_eq!(status.last.lock().unwrap().clone().unwrap().1, "4 words");
    });
}

#[test]
fn fs_access_is_capability_denied_and_does_not_touch_the_real_filesystem() {
    let Some(path) = word_count_component() else {
        eprintln!("skipping: run `cargo xtask build-fixtures` to build the word-count component");
        return;
    };
    pollster::block_on(async {
        let editor = FakeEditor::with("alpha beta");
        let status = FakeStatusBar::default();
        let mut h = host(editor, status);

        let component = h.load_component(&path).await.unwrap();
        let mut inst = h.instantiate(component).await.unwrap();
        // `activate` only reads text + sets the status item — no fs, so no denial yet.
        inst.activate(&mut h).await.unwrap();
        assert!(
            h.capability_denials().is_empty(),
            "activate must not have triggered any capability denial"
        );

        // Fire the guest's test-only command, which calls the host `read-file` import. The fixture is
        // granted only `editor:read`, so the host MUST refuse with `io-error::denied`; the guest
        // catches it (logs "denied") and the instance SURVIVES — no host filesystem access happened.
        inst.on_command(&mut h, "word-count.__poke_fs")
            .await
            .unwrap();

        // The host audits every denied capability call; assert exactly one `fs:read` denial.
        let denials = h.capability_denials();
        assert_eq!(
            denials.len(),
            1,
            "exactly one fs capability denial expected"
        );
        assert!(
            matches!(denials[0], Capability::FsRead(_)),
            "the denied capability must be fs:read, got {:?}",
            denials[0]
        );

        // The instance is still alive + functional after the denial: a later change still recomputes.
        inst.on_change(&mut h).await.unwrap();
    });
}

#[test]
fn spinning_guest_is_epoch_interrupted_within_the_deadline() {
    let Some(path) = spin_and_grow_component() else {
        eprintln!(
            "skipping: run `cargo xtask build-fixtures` to build the spin-and-grow component"
        );
        return;
    };
    pollster::block_on(async {
        let mut h = bare_host();
        let component = h.load_component(&path).await.unwrap();
        let mut inst = h.instantiate(component).await.unwrap();
        inst.activate(&mut h).await.unwrap();

        // Drive the epoch deadline DETERMINISTICALLY: `run_with_epoch_budget` arms a small per-store
        // epoch deadline, then a bounded background ticker increments the shared engine epoch until
        // the spinning guest's next epoch check crosses the deadline and traps. The ticker is bounded
        // (it stops after a fixed number of increments) so the call cannot hang the test.
        let result = h
            .run_with_epoch_budget(MAX_ACTIVATION_DEADLINE, &mut inst, "spin")
            .await;

        let err = result.expect_err("a spinning guest must be interrupted, not return Ok");
        assert!(
            err.is_epoch_interrupt(),
            "expected an epoch-deadline interrupt, got {err:?}"
        );
    });
}

#[test]
fn over_cap_allocation_is_memory_denied() {
    let Some(path) = spin_and_grow_component() else {
        eprintln!(
            "skipping: run `cargo xtask build-fixtures` to build the spin-and-grow component"
        );
        return;
    };
    pollster::block_on(async {
        let mut h = bare_host();
        let component = h.load_component(&path).await.unwrap();
        let mut inst = h.instantiate(component).await.unwrap();
        inst.activate(&mut h).await.unwrap();

        // The store's ResourceLimiter caps linear memory at MAX_GUEST_MEMORY_BYTES; the guest's
        // unbounded growth is denied inside the sandbox (memory_growing -> Err), trapping the guest
        // WITHOUT OOMing the host.
        let err = inst
            .on_command(&mut h, "grow")
            .await
            .expect_err("an over-cap allocation must trap the guest");
        assert!(
            err.is_memory_denied(),
            "expected a memory-cap denial, got {err:?}"
        );
        const {
            assert!(
                MAX_GUEST_MEMORY_BYTES > 0,
                "memory cap must be a positive bound"
            );
        }
    });
}

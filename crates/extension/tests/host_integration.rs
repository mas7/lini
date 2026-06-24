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
use support::{host, word_count_component, FakeEditor, FakeStatusBar};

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

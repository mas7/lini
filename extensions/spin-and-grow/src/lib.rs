//! `spin-and-grow` — a Phase-6 adversarial fixture used ONLY by the host integration test to prove
//! the deterministic sandbox limits: `on-command("spin")` loops forever (the epoch-interrupt
//! target); `on-command("grow")` allocates far past `MAX_GUEST_MEMORY_BYTES` (the memory-cap
//! target — the host's `ResourceLimiter` denies the grow and the guest traps without OOMing the
//! host). It declares NO capabilities; the limits are enforced regardless. Built standalone for
//! wasm32-wasip2 by `cargo xtask build-fixtures`.

// On the host target the guest bindings are cfg-gated out, leaving the lib empty — keep it
// warning-clean there (mirrors `word-count`).
#![allow(dead_code)]

#[cfg(target_arch = "wasm32")]
mod guest {
    wit_bindgen::generate!({
        world: "extension",
        path: "../../crates/extension/wit", // canonical frozen WIT — one source of truth, no drift
    });

    struct SpinAndGrow;

    impl Guest for SpinAndGrow {
        fn activate() {}

        fn on_change() {}

        fn on_command(id: String) {
            match id.as_str() {
                "spin" => loop {
                    // Tight loop with a side effect the optimizer cannot elide, so the wasmtime
                    // epoch checks fire and a crossed deadline traps the guest.
                    core::hint::spin_loop();
                },
                "grow" => {
                    // Force linear-memory growth far past the store's memory cap; the host's
                    // ResourceLimiter denies the grow (memory_growing -> Err) and this allocation
                    // traps inside the guest WITHOUT OOMing the host.
                    let mut v: Vec<u8> = Vec::new();
                    loop {
                        v.extend(core::iter::repeat(0u8).take(16 * 1024 * 1024));
                        core::hint::black_box(v.len());
                    }
                }
                _ => {}
            }
        }
    }

    export!(SpinAndGrow);
}

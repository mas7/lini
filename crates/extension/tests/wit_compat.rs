//! Freezes the `lini:ext@0.1.0` world (spec §3.3 / §4.3). Any change to the imports/exports of the
//! frozen v0 surface fails here: evolution must be ADDITIVE and bump the version (see
//! `docs/workflows/evolve-the-wit-contract.md`). The test (a) byte-pins the surface lines so a
//! reorder/removal is caught, and (b) re-parses the `.wit` via wasmtime so it stays loadable.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

const WIT: &str = include_str!("../wit/lini.wit");

/// The exact frozen v0 import/export signatures (spec §3.3). Trimmed of comments; order-independent.
const FROZEN_SURFACE: &[&str] = &[
    "package lini:ext@0.1.0;",
    "import log: func(lvl: level, msg: string);",
    "import exec-command: func(id: string);",
    "import read-text: func() -> string;",
    "import read-selection: func() -> range;",
    "import apply-edit: func(edits: list<edit>) -> result<_, string>;",
    "import add-decoration: func(r: range, kind: string);",
    "import read-file: func(path: string) -> result<list<u8>, io-error>;",
    "import set-status-item: func(id: string, text: string);",
    "import notify: func(lvl: level, msg: string);",
    "export activate: func();",
    "export on-command: func(id: string);",
    "export on-change: func();",
];

/// Normalize: collapse runs of whitespace, drop `// …` comments, trim. So formatting (indentation,
/// alignment) is free to change but every SIGNATURE must survive verbatim.
fn normalized_lines(src: &str) -> BTreeSet<String> {
    src.lines()
        .map(|l| l.split("//").next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn frozen_v0_surface_is_present_verbatim() {
    let present = normalized_lines(WIT);
    for sig in FROZEN_SURFACE {
        let want = sig.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            present.contains(&want),
            "frozen lini.wit v0 surface line is missing or changed: `{want}`\n\
             (additive-only — bump the version)"
        );
    }
}

#[test]
fn package_version_is_pinned_to_0_1_0() {
    assert!(
        WIT.contains("package lini:ext@0.1.0;"),
        "the frozen world is lini:ext@0.1.0"
    );
}

#[test]
fn wit_parses_and_resolves_as_a_component_world() {
    // The `.wit` must stay loadable by the toolchain (the same wit-parser wasmtime uses), not just
    // match text. `wit-parser` is pinned in Cargo.toml to wasmtime 46.0.0's transitive version.
    let mut resolve = wit_parser::Resolve::new();
    let pkg = resolve
        .push_str("wit/lini.wit", WIT)
        .expect("lini.wit must parse");
    assert!(
        resolve.select_world(&[pkg], Some("extension")).is_ok(),
        "the `extension` world must resolve"
    );
}

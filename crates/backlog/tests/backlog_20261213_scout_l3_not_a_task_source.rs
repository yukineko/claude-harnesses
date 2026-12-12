#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (memory audit 2026-12-13, rule scout-l3-not-a-task-source; user ruling
//! 2026-11-12): a scout candidate from lens L3 (industry / web: "others do it,
//! this repo lacks it") is never adopted. Observed at HEAD: nothing in
//! `backlog add` looks at the lens tag, so `--tag L3 --tag scout` with a
//! reproducing test is filed exactly like an L1 item.
//!
//! Observable: `add --tag L3 --tag scout --repro-test <red>` must be refused
//! (non-zero exit). CONTROL (passes today): the identical add with
//! `--tag L1 --tag scout` succeeds and files a pending row.
//!
//! DOES NOT PROVE: detection of L3 items that carry no `L3` tag (web-only
//! evidence in the notes), nor that `--notes` URLs are handled; only the
//! lens-tag path is pinned.

mod common;
use common::*;

const FAKE_CARGO_RED: &str = r#"#!/bin/bash
echo "running 1 test"
echo "test red_one ... FAILED"
echo "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
exit 101
"#;

const TEST_REL: &str = "crates/x/tests/red_one.rs";
const REPRO: &str = "cargo test -p x --test red_one";

fn fixture(tag: &str) -> Fixture {
    let f = Fixture::new(tag);
    f.write_exec_shim("cargo", FAKE_CARGO_RED);
    f.write("marker", "broken");
    f.write(
        TEST_REL,
        "#[test]\n#[ignore = \"RED: x\"]\nfn red_one() {\n    panic!(\"bug\");\n}\n",
    );
    f.commit_paths(&["marker", TEST_REL], "test: RED repro");
    f
}

#[test]
fn control_l1_scout_item_with_red_is_filed() {
    let f = fixture("scout-l1");
    let p = f.project();
    let o = f.run(&[
        "add",
        "--title",
        "t",
        "--project",
        &p,
        "--repro-test",
        REPRO,
        "--tag",
        "L1",
        "--tag",
        "scout",
    ]);
    assert_eq!(o.code, 0, "control: L1 add must succeed: {}", o.both());
}

#[test]
fn l3_scout_item_is_refused_even_with_a_red() {
    let f = fixture("scout-l3");
    let p = f.project();
    let o = f.run(&[
        "add",
        "--title",
        "t",
        "--project",
        &p,
        "--repro-test",
        REPRO,
        "--tag",
        "L3",
        "--tag",
        "scout",
    ]);
    assert_ne!(
        o.code,
        0,
        "L3 scout candidate must not be adopted (ruling 2026-11-12): {}",
        o.both()
    );
}

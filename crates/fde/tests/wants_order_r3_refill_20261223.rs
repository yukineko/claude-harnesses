// This whole file is an integration test, so unwrap/expect/panic are allowed
// (the workspace [workspace.lints.clippy] deny is for production code).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! wants-order R3: loop SKILL 3-1b (refill) adds charter-derived work to the
//! wants list with `backlog want add`, no longer with `compass enqueue`.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.
//!
//! What this does NOT prove: that the prose is correct or followed, or that
//! `not-clear` is still tied to "do not add a want, report, go to Step 4";
//! only the string itself is pinned (as the acceptance says).

use std::path::PathBuf;

const REL: &str = "crates/fde/skills/loop/SKILL.md";

/// From the `### 3-1b.` heading line up to the next `### ` (or `## `) line.
fn refill_section() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(REL);
    let text =
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()));
    let mut lines = text.lines().skip_while(|l| !l.starts_with("### 3-1b."));
    let head = lines
        .next()
        .unwrap_or_else(|| panic!("{REL}: no `### 3-1b.` section"));
    let mut out = format!("{head}\n");
    for l in lines.take_while(|l| !l.starts_with("### ") && !l.starts_with("## ")) {
        out.push_str(l);
        out.push('\n');
    }
    out
}

#[test]
fn refill_adds_wants() {
    assert!(
        refill_section().contains("backlog want add"),
        "`### 3-1b.` must contain `backlog want add`"
    );
}

#[test]
fn refill_no_longer_uses_compass_enqueue() {
    assert!(
        !refill_section().contains("compass enqueue"),
        "`### 3-1b.` must not contain `compass enqueue`"
    );
}

#[test]
fn refill_keeps_the_not_clear_exit() {
    assert!(
        refill_section().contains("not-clear"),
        "`### 3-1b.` must still contain `not-clear`"
    );
}

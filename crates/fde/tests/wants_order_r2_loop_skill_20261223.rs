// This whole file is an integration test, so unwrap/expect/panic are allowed
// (the workspace [workspace.lints.clippy] deny is for production code).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! wants-order R2: loop SKILL 3-1 / 3-1a write the order
//! p0 -> p1 -> wants-list -> p2 -> refill, and 3-1a advances `want_to_advance`.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.
//!
//! What this does NOT prove: that the prose is correct, consistent, or followed;
//! it only pins that the strings exist (or not) in the named places.

use std::path::PathBuf;

const REL: &str = "crates/fde/skills/loop/SKILL.md";

fn doc() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(REL);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// Sections: each starts at a `### ` line and ends before the next `### ` or
/// `## ` line.
fn sections(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if line.starts_with("### ") {
            out.push(String::new());
            open = true;
        } else if line.starts_with("## ") {
            open = false;
        }
        if open {
            let s = out.last_mut().expect("open section");
            s.push_str(line);
            s.push('\n');
        }
    }
    out
}

fn section(heading: &str) -> String {
    sections(&doc())
        .into_iter()
        .find(|s| s.starts_with(heading))
        .unwrap_or_else(|| panic!("{REL}: no section starting with `{heading}`"))
}

fn must_have(text: &str, needle: &str, label: &str) {
    assert!(text.contains(needle), "{label} must contain `{needle}`");
}

fn must_lack(text: &str, needle: &str, label: &str) {
    assert!(
        !text.contains(needle),
        "{label} must not contain `{needle}`"
    );
}

#[test]
fn section_3_1_names_want_to_advance_and_3_1a() {
    let s = section("### 3-1.");
    must_have(&s, "want_to_advance", "`### 3-1.`");
    must_have(&s, "3-1a", "`### 3-1.`");
}

#[test]
fn section_3_1a_names_want_to_advance() {
    must_have(&section("### 3-1a."), "want_to_advance", "`### 3-1a.`");
}

#[test]
fn section_3_1a_drops_the_old_condition() {
    must_lack(
        &section("### 3-1a."),
        "issue キューに claim できるものが無く",
        "`### 3-1a.`",
    );
}

#[test]
fn section_3_1a_parks_human_judgment_wants_and_drops_them() {
    let s = section("### 3-1a.");
    must_have(&s, "fde pending add", "`### 3-1a.`");
    must_have(&s, "backlog want drop", "`### 3-1a.`");
}

#[test]
fn section_3_1a_re_adds_answered_wants() {
    let s = section("### 3-1a.");
    must_have(&s, "fde pending resolve", "`### 3-1a.`");
    must_have(&s, "backlog want add", "`### 3-1a.`");
}

#[test]
#[ignore = "RED(bc67ee65): loop SKILL keeps the old p0-p1-ready-want-p2 order"]
fn whole_skill_has_no_old_order() {
    must_lack(&doc(), "p0 → p1 → ready の want → p2", REL);
}

#[test]
#[ignore = "RED(bc67ee65): loop SKILL keeps the old p0-p1-ready-want-p2 order"]
fn whole_skill_states_the_new_order() {
    must_have(&doc(), "p0 → p1 → wants-list → p2", REL);
}

#[test]
fn stop_exit_section_names_p_wants() {
    let exits: Vec<String> = sections(&doc())
        .into_iter()
        .filter(|s| s.contains("止めてよいのは次の出口だけ"))
        .collect();
    assert!(
        !exits.is_empty(),
        "{REL}: no section contains `止めてよいのは次の出口だけ`"
    );
    for s in &exits {
        must_have(s, "P-wants", "the stop-exit section");
    }
}

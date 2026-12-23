// This whole file is an integration test, so unwrap/expect/panic are allowed
// (the workspace [workspace.lints.clippy] deny is for production code).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! wants-order R4: the documents that write the order (wants-list spec, backlog
//! SKILL and READMEs) state the new order.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.
//!
//! What this does NOT prove: that the prose is correct or matches the binary;
//! an old order worded differently (e.g. other arrows or wording) is not caught.

use std::path::PathBuf;

const SPEC: &str = "docs/specs/wants-list.md";
const SKILL: &str = "crates/backlog/skills/backlog/SKILL.md";
const README_EN: &str = "crates/backlog/README.md";
const README_JA: &str = "crates/backlog/README.ja.md";

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// Blank-line separated paragraphs.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for l in text.lines() {
        if l.trim().is_empty() {
            out.push(String::new());
        } else {
            let p = out.last_mut().expect("non-empty");
            p.push_str(l);
            p.push('\n');
        }
    }
    out.retain(|p| !p.is_empty());
    out
}

fn must_have(rel: &str, needle: &str) {
    assert!(read(rel).contains(needle), "{rel} must contain `{needle}`");
}

fn must_lack(rel: &str, needle: &str) {
    assert!(
        !read(rel).contains(needle),
        "{rel} must not contain `{needle}`"
    );
}

#[test]
fn spec_states_the_new_order() {
    must_have(
        SPEC,
        "p0/p1 issue → want（ready・captured・specified）→ p2 issue → 補充（charter から wants-list へ）",
    );
}

#[test]
fn spec_drops_old_compass_refill_item() {
    must_lack(SPEC, "4. キューが空なら既存どおり compass 補充");
}

#[test]
fn spec_drops_old_p1_p2_item() {
    must_lack(SPEC, "3. p1 / p2 の issue。");
}

#[test]
fn spec_names_want_to_advance() {
    must_have(SPEC, "want_to_advance");
}

#[test]
fn spec_marks_every_recorded_old_order_as_revised() {
    const OLD: &str = "**p0 issue → p1 issue → `ready` の want → p2 issue**";
    for p in paragraphs(&read(SPEC)) {
        if p.contains(OLD) {
            assert!(
                p.contains("2026-12-23 に改訂"),
                "{SPEC}: paragraph records the old order without `2026-12-23 に改訂`:\n{p}"
            );
        }
    }
}

#[test]
fn backlog_docs_have_no_old_order() {
    const OLD: &str = "p0 → p1 → ready の want → p2";
    let bad: Vec<&str> = [SKILL, README_EN, README_JA]
        .into_iter()
        .filter(|rel| read(rel).contains(OLD))
        .collect();
    assert!(bad.is_empty(), "still contain `{OLD}`: {bad:?}");
}

#[test]
fn backlog_skill_names_want_to_advance() {
    must_have(SKILL, "want_to_advance");
}

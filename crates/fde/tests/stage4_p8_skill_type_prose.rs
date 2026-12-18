// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage-4 piece 8 prose pin (commit 66ec521f1): `fde intake` refuses a spec with
//! no (or an unknown, or a second) `type: ...` assumption, so the two skills that
//! tell the model how to write a spec MUST say so. Style: stage3_p13_loop_skill.rs
//! (pins stable tokens, not wording).
//!
//! Pinned: `crates/fde/skills/loop/SKILL.md` section 3-2 and
//! `crates/fde/skills/fde/SKILL.md` section (a) each name all five types, say
//! "exactly one", and say `legacy` is `blocking = true`.
//!
//! NOT proven: that the model obeys the prose, or that `fde intake` refuses
//! (that is stage4_p8_spec_type.rs).

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

const TYPES: [&str; 5] = ["existing", "new", "legacy", "web", "harness"];

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("{} must exist: {e}", p.display())),
    )
}

/// Lines from the first line starting with `start` up to (not including) the next
/// line starting with `stop_prefix`.
fn section(md: &str, start: &str, stop_prefix: &str) -> String {
    let mut out = Vec::new();
    let mut inside = false;
    for l in md.lines() {
        if !inside {
            if l.starts_with(start) {
                inside = true;
                out.push(l);
            }
            continue;
        }
        if l.starts_with(stop_prefix) {
            break;
        }
        out.push(l);
    }
    assert!(inside, "heading {start:?} not found");
    out.join("\n")
}

fn assert_declares_type(sec: &str, what: &str) {
    // Either the compact `type: existing|new|legacy|web|harness` or one
    // `type: <t>` per type.
    let compact = sec.contains("type: existing|new|legacy|web|harness");
    for t in TYPES {
        assert!(
            compact || sec.contains(&format!("type: {t}")),
            "{what}: must name the assumption `type: {t}`:\n{sec}"
        );
    }
    assert!(
        sec.contains("ちょうど") && sec.contains("1 つ"),
        "{what}: must say the spec needs exactly one (ちょうど ... 1 つ) type assumption"
    );
    let legacy_blocking = sec
        .lines()
        .any(|l| l.contains("legacy") && l.contains("blocking = true"));
    assert!(
        legacy_blocking,
        "{what}: must say `legacy` is `blocking = true` (on the same line as `legacy`)"
    );
}

#[test]
fn loop_skill_section_3_2_declares_exactly_one_type_assumption() {
    let md = read("skills/loop/SKILL.md");
    let sec = section(&md, "### 3-2.", "### ");
    assert_declares_type(&sec, "loop/SKILL.md 3-2");
}

#[test]
fn fde_skill_section_a_declares_exactly_one_type_assumption() {
    let md = read("skills/fde/SKILL.md");
    let sec = section(&md, "## (a) 把握", "## ");
    assert_declares_type(&sec, "fde/SKILL.md (a)");
}

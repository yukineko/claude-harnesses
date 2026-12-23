// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! noarg-loop R1: a bare `/fde` (no arguments) runs the loop SKILL's normal
//! loop without asking for a task, and both SKILL documents say so.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)); the
//! implementer must not edit these tests to pass.
//!
//! Expected on the code before the change:
//!  * FAIL: every `noarg_section_*` test and
//!    `loop_skill_counts_bare_fde_as_explicit_launch`.
//!  * PASS (control): `status_section_keeps_the_consent_ask`.
//!
//! What this does NOT prove: that the prose is correct, consistent (a negated
//! sentence containing the same words would pass) or followed by a model; that
//! the loop really runs or stops. It only pins that the keywords exist in the
//! right section.

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display())),
    )
}

/// Heading level of a markdown heading line, if it is one.
fn level(line: &str) -> Option<usize> {
    let n = line.chars().take_while(|c| *c == '#').count();
    (n > 0 && line[n..].starts_with(' ')).then_some(n)
}

/// The first section whose heading line contains `needle`: from the heading to
/// the next heading of the same or a higher level. Lines inside code fences are
/// never treated as headings.
fn section(doc: &str, needle: &str) -> String {
    let mut fenced = false;
    let mut start: Option<usize> = None;
    let mut out = Vec::new();
    for line in doc.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let lv = if fenced { None } else { level(line) };
        match start {
            None => {
                if let Some(n) = lv {
                    if line.contains(needle) {
                        start = Some(n);
                        out.push(line);
                    }
                }
            }
            Some(n) => {
                if lv.is_some_and(|m| m <= n) {
                    break;
                }
                out.push(line);
            }
        }
    }
    assert!(start.is_some(), "no heading containing {needle:?}");
    out.join("\n")
}

fn noarg_section() -> String {
    section(&read("skills/fde/SKILL.md"), "引数なし")
}

fn must_contain(s: &str, needle: &str) {
    assert!(s.contains(needle), "missing {needle:?} in:\n{s}");
}

/// Some sentence (split on `。` and blank lines; hard wraps are joined) holds
/// every needle.
fn must_have_sentence(s: &str, needles: &[&str]) {
    let found = s.split("\n\n").any(|para| {
        para.replace('\n', "")
            .split('。')
            .any(|sent| needles.iter().all(|n| sent.contains(n)))
    });
    assert!(found, "no sentence with all of {needles:?} in:\n{s}");
}

#[test]
fn noarg_section_targets_only_a_bare_fde() {
    let s = noarg_section();
    let squeezed: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    must_contain(&squeezed, "引数が1つも無い");
    must_contain(&s, "status");
    must_contain(&s, "target-dir");
}

#[test]
fn noarg_section_does_not_ask_for_the_task() {
    must_have_sentence(&noarg_section(), &["AskUserQuestion", "聞かない"]);
}

#[test]
fn noarg_section_runs_the_loop_from_step_1_with_claim() {
    let s = noarg_section();
    must_contain(&s, "loop/SKILL.md");
    must_contain(&s, "Step 1");
    must_contain(&s, "`backlog next --claim`");
}

#[test]
fn noarg_section_states_the_claim_order() {
    must_contain(&noarg_section(), "p0 → p1 → wants-list → p2");
}

#[test]
fn noarg_section_counts_as_explicit_loop_launch() {
    must_contain(&noarg_section(), "明示的な起動");
}

#[test]
fn noarg_section_stops_on_the_users_stop_word() {
    must_have_sentence(&noarg_section(), &["止めて", "停止"]);
}

#[test]
fn loop_skill_counts_bare_fde_as_explicit_launch() {
    let s = read("skills/loop/SKILL.md");
    assert!(
        s.lines()
            .any(|l| l.contains("引数なしの `/fde`") && l.contains("明示的な起動")),
        "skills/loop/SKILL.md needs one line saying 引数なしの `/fde` is a 明示的な起動"
    );
}

#[test]
fn status_section_keeps_the_consent_ask() {
    let s = section(&read("skills/fde/SKILL.md"), "/fde status");
    must_contain(&s, "未登録");
    must_contain(&s, "AskUserQuestion");
    must_contain(&s, "許諾");
}

#[test]
fn target_section_defers_bare_fde_to_the_noarg_section() {
    let s = section(&read("skills/fde/SKILL.md"), "target の決め方");
    must_contain(&s, "引数なし");
}

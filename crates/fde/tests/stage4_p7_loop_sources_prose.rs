// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage-4 piece 7 prose pin (docs/DESIGN-fde-stage4-sources.md piece 7, D-2 D-3
//! D-4 D-5 D-9): `crates/fde/skills/loop/SKILL.md` must gain
//!   - Step 3-0 measure   (`hypothesis list --status awaiting-measurement`,
//!                         `hypothesis measure <ID>`; undetermined stays awaiting),
//!   - Step 3-1b compass refill (`compass gap` -> one opportunity ->
//!                         `compass enqueue --opportunity <id> --repro-test <cmd>`,
//!                         once per cycle, only when the charter is clear),
//!   - Step 4 pivot-check (`compass pivot-check`; a pivot goes back to the human).
//!
//! Style: stage3_p13_loop_skill.rs / stage4_p8_skill_type_prose.rs (stable tokens,
//! not wording). Headings are located by prefix: `### 3-0`, `### 3-1b`,
//! `## Step 4`.
//!
//! Real CLI facts checked on this base (crates/compass/src/main.rs,
//! crates/hypothesis/src/main.rs): `hypothesis measure <ID>`, `hypothesis list
//! --status`, `compass gap`, `compass pivot-check` exist as named;
//! `compass enqueue` takes the opportunity as the FLAG `--opportunity <id>`
//! (not a positional) plus `--repro-test <cmd>`. The tests pin the real shape.
//!
//! NOT proven: that the model obeys the prose (that is piece 12's real run), or
//! that the CLIs behave (their own crates' tests).

use std::fs;
use std::path::PathBuf;

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/loop/SKILL.md");
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{} must exist: {e}", p.display()))
}

/// From the first line starting with `start` up to (not including) the next
/// heading line (`#`...).
fn section(md: &str, start: &str) -> String {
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
        if l.starts_with('#') {
            break;
        }
        out.push(l);
    }
    assert!(
        inside,
        "heading starting with {start:?} not found in loop SKILL.md"
    );
    out.join("\n")
}

fn heading_pos(md: &str, start: &str) -> usize {
    md.lines()
        .position(|l| l.starts_with(start))
        .unwrap_or_else(|| panic!("heading {start:?} not found"))
}

/// Lines inside ``` fences only (the commands the model would actually run).
fn code_lines(sec: &str) -> Vec<String> {
    let mut inside = false;
    let mut out = Vec::new();
    for l in sec.lines() {
        if l.trim_start().starts_with("```") {
            inside = !inside;
            continue;
        }
        if inside {
            out.push(l.to_string());
        }
    }
    out
}

fn assert_has(sec: &str, what: &str, toks: &[&str]) {
    for t in toks {
        assert!(sec.contains(t), "{what}: must contain {t:?}:\n{sec}");
    }
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md has no Step 3-0 measure section yet"]
fn step_3_0_measure_exists_before_the_pick_and_uses_the_real_commands() {
    let md = skill();
    let sec = section(&md, "### 3-0");
    // Before the backlog pick (3-1).
    assert!(
        heading_pos(&md, "### 3-0") < heading_pos(&md, "### 3-1."),
        "3-0 must precede 3-1"
    );
    assert_has(
        &sec,
        "Step 3-0",
        &[
            "hypothesis list --status awaiting-measurement",
            "hypothesis measure",
        ],
    );
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md has no Step 3-0 measure section yet"]
fn step_3_0_exit_codes_and_undetermined_stays_awaiting() {
    let sec = section(&skill(), "### 3-0");
    // exit 0 validated/rejected, 1 unchanged, 2 undetermined (D-2).
    assert_has(
        &sec,
        "Step 3-0",
        &["validated", "rejected", "unchanged", "undetermined"],
    );
    // Undetermined is left awaiting and reported; never validated by default (D-2).
    assert_has(&sec, "Step 3-0", &["据え置", "報告"]);
    assert!(
        sec.contains("validate しない") || sec.contains("既定で validate"),
        "Step 3-0: must say undetermined is never validated by default:\n{sec}"
    );
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md has no Step 3-0 measure section yet"]
fn step_3_0_never_validates_or_rejects_directly_and_does_not_count_awaiting() {
    let md = skill();
    let sec = section(&md, "### 3-0");
    for l in code_lines(&sec) {
        assert!(
            !l.contains("hypothesis validate") && !l.contains("hypothesis reject"),
            "Step 3-0 runnable line must not call validate/reject directly (only `measure` decides, D-3): {l}"
        );
    }
    // awaiting count is not a continuation condition (D-3).
    assert!(sec.contains("数えない"), "Step 3-0: must say awaiting-measurement is not counted for continuation (数えない):\n{sec}");
    // ...and the final report lists them (D-3): Step 4 mentions 計測待ち.
    let s4 = section(&md, "## Step 4");
    assert!(
        s4.contains("計測待ち"),
        "Step 4: final report must list 計測待ち N 件:\n{s4}"
    );
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md has no Step 3-1b compass refill section yet"]
fn step_3_1b_refill_uses_gap_then_enqueue_with_the_real_flags() {
    let md = skill();
    let sec = section(&md, "### 3-1b");
    assert!(
        heading_pos(&md, "### 3-1.") < heading_pos(&md, "### 3-1b")
            && heading_pos(&md, "### 3-1b") < heading_pos(&md, "### 3-2."),
        "3-1b must sit between 3-1 and 3-2"
    );
    // Real shape: opportunity is a FLAG (compass enqueue --opportunity <id> --repro-test <cmd>).
    assert_has(
        &sec,
        "Step 3-1b",
        &[
            "compass gap",
            "compass enqueue",
            "--opportunity",
            "--repro-test",
            "compass evaluate",
        ],
    );
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md has no Step 3-1b compass refill section yet"]
fn step_3_1b_is_once_per_cycle_after_one_repick_and_needs_red() {
    let sec = section(&skill(), "### 3-1b");
    // Only when backlog is still empty after one re-pick; once per cycle; 0 items ends the loop (D-4).
    assert_has(&sec, "Step 3-1b", &["1 回", "再ピック"]);
    // RED required (D-5): not reproduced => nothing is enqueued/run; untestable => D record, report.
    assert_has(&sec, "Step 3-1b", &["RED", "--untestable", "測れない"]);
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md has no Step 3-1b compass refill section yet"]
fn step_3_1b_never_self_answers_the_charter_and_goes_to_step_4() {
    let md = skill();
    let sec = section(&md, "### 3-1b");
    // D-4: charter carving is the human's; no self-answered carve.
    assert!(
        sec.contains("自答しない"),
        "Step 3-1b: must say 自答しない:\n{sec}"
    );
    assert!(
        sec.contains("Step 4"),
        "Step 3-1b: unclear charter must go to Step 4:\n{sec}"
    );
    assert!(
        sec.contains("要彫り直し"),
        "Step 3-1b: must report 'charter 要彫り直し':\n{sec}"
    );
    for l in code_lines(&sec) {
        for banned in [
            "compass apply",
            "charter --write",
            "policy answer --resolve",
        ] {
            assert!(
                !l.contains(banned),
                "Step 3-1b runnable line must not call {banned:?} (self-answered carve, D-4): {l}"
            );
        }
    }
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md Step 4 has no pivot-check yet"]
fn step_4_runs_pivot_check_and_returns_a_pivot_to_the_human() {
    let sec = section(&skill(), "## Step 4");
    assert_has(&sec, "Step 4", &["compass pivot-check", "pivot"]);
    // A pivot result is returned to the human (D-9), not acted on.
    assert!(
        sec.contains("人間に返") || sec.contains("人に返"),
        "Step 4: a pivot result must be returned to the human (人間に返す):\n{sec}"
    );
}

#[test]
#[ignore = "RED: stage-4 p7 loop SKILL.md allowed-tools lacks Bash(hypothesis:*) / Bash(compass:*)"]
fn frontmatter_allows_the_new_commands() {
    let md = skill();
    let allowed = md
        .lines()
        .find(|l| l.starts_with("allowed-tools:"))
        .expect("allowed-tools line");
    assert!(
        allowed.contains("Bash(hypothesis:*)"),
        "allowed-tools must allow hypothesis: {allowed}"
    );
    assert!(
        allowed.contains("Bash(compass:*)"),
        "allowed-tools must allow compass: {allowed}"
    );
}

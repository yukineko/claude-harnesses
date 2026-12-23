//! Stage-3 piece 14: the meanings that the deleted flow `skill_contract.rs`
//! pinned on the flow skill are re-pinned here on `/fde:loop`
//! (`skills/loop/SKILL.md`). Ported from `d4dbf973d:crates/flow/tests/skill_contract.rs`
//! where it fits; written against the fde loop's own structure.
//!
//! Nothing here pins P-condukt's repeat-stop behaviour in either direction.
#![allow(clippy::panic)]

use std::fs;
use std::path::PathBuf;

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/loop/SKILL.md");
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{} must exist: {e}", p.display()))
}

/// Section starting at the first line accepted by `is_start`, up to (not
/// including) the next heading of the same or higher level. Panics when the
/// heading is absent (a missing section is not a pass).
fn section(text: &str, is_start: impl Fn(&str) -> bool, level: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| is_start(l))
        .unwrap_or_else(|| panic!("loop SKILL.md: expected section heading not found"));
    let mut out = vec![lines[start]];
    for l in &lines[start + 1..] {
        let hashes = l.chars().take_while(|c| *c == '#').count();
        if hashes > 0 && hashes <= level && l[hashes..].starts_with(' ') {
            break;
        }
        out.push(l);
    }
    out.join("\n")
}

fn paragraphs(text: &str) -> Vec<String> {
    text.split("\n\n").map(str::to_string).collect()
}

/// Logical command lines of every fenced block (backslash continuations
/// joined, comment-only lines dropped, trailing `# comment` kept out of the way
/// by not being stripped: assertions only look for flags that precede it).
fn fenced_logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    let mut cur = String::new();
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with("```") {
            in_fence = !in_fence;
            cur.clear();
            continue;
        }
        if !in_fence || t.starts_with('#') {
            continue;
        }
        let body = t.trim_end();
        if let Some(stripped) = body.strip_suffix('\\') {
            cur.push_str(stripped.trim_end());
            cur.push(' ');
        } else {
            cur.push_str(body);
            out.push(std::mem::take(&mut cur));
        }
    }
    out
}

/// Backtick spans (inline code) in prose lines outside fences.
fn inline_spans(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for l in text.lines() {
        if l.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for (i, s) in l.split('`').enumerate() {
            if i % 2 == 1 {
                out.push(s.to_string());
            }
        }
    }
    out
}

// 1. -------------------------------------------------- sync before the pick

#[test]
fn sync_apply_runs_in_the_pick_step_before_next_claim() {
    let md = skill();
    let pick = section(&md, |l| l.starts_with("### 3-1"), 3);
    let sync = pick
        .find("backlog sync --apply")
        .unwrap_or_else(|| panic!("pick step (### 3-1) must run `backlog sync --apply`:\n{pick}"));
    let next = pick
        .find("backlog next --claim")
        .unwrap_or_else(|| panic!("pick step must run `backlog next --claim`:\n{pick}"));
    assert!(
        sync < next,
        "`backlog sync --apply` must precede `backlog next --claim` in the pick step"
    );
}

// 2. ------------------------------------------------ budget is not an exit

#[test]
fn budget_is_information_that_only_narrows_batch_width() {
    let md = skill();
    let paras: Vec<String> = paragraphs(&md)
        .into_iter()
        .filter(|p| p.contains("budgetguard"))
        .collect();
    assert!(!paras.is_empty(), "SKILL.md must address budgetguard");
    assert!(
        paras.iter().any(|p| p.contains("N=1")
            && p.contains("情報")
            && (p.contains("超過") || p.contains("逼迫"))
            && p.contains("判定不能")),
        "a budgetguard paragraph must say: information only; over/pressure/undetermined narrows to N=1:\n{}",
        paras.join("\n---\n")
    );
}

#[test]
fn budget_is_never_tied_to_an_exit() {
    let md = skill();
    assert!(!md.contains("予算超過とみなし"));
    let exitish = ["Step 4", "ループ終了", "早期脱出"];
    let bad: Vec<&str> = md
        .lines()
        .filter(|l| {
            (l.contains("budgetguard") || l.contains("予算"))
                && exitish.iter().any(|e| l.contains(e))
                && !l.contains("ではない")
                && !l.contains("ない")
        })
        .collect();
    assert!(
        bad.is_empty(),
        "budget tied to an exit:\n{}",
        bad.join("\n")
    );
}

// 3. --------------------- blocked / pivot / divert / conflict do not stop

#[test]
fn blocked_pivot_divert_conflict_unmeasurable_do_not_stop_the_loop() {
    let md = skill();
    let paras = paragraphs(&md);
    for (what, keys) in [
        ("worker blocked", &["blocked"][..]),
        ("pivot", &["pivot"][..]),
        ("spec-gap divert", &["spec-gap", "divert"][..]),
        ("merge conflict", &["conflict"][..]),
        ("unmeasurable decision", &["測れない", "未測定"][..]),
    ] {
        let ok = paras.iter().any(|p| {
            keys.iter().any(|k| p.contains(k))
                && (p.contains("止めない") || p.contains("止まらない"))
        });
        assert!(
            ok,
            "no paragraph says `{what}` does not stop the loop (止めない/止まらない)"
        );
    }
    // The failure path leaves a reason and the loop continues.
    assert!(
        md.lines().any(|l| l.contains("backlog fail")
            && l.contains("理由")
            && (l.contains("次へ") || l.contains("続け"))),
        "a line must say: backlog fail with a reason, then continue"
    );
}

// 4. ---------------------- argument task / drain argument keep looping

#[test]
fn argument_task_is_pursued_until_solved_and_verified() {
    let md = skill();
    let step0 = section(&md, |l| l.starts_with("## Step 0 "), 2);
    for w in ["解決", "検証"] {
        assert!(step0.contains(w), "Step 0 must mention {w:?}:\n{step0}");
    }
    assert!(
        md.lines()
            .any(|l| l.contains("failure_context") && l.contains("検証")),
        "a line must say: on verification failure, re-run with failure_context"
    );
}

#[test]
fn drain_the_queue_argument_loops_until_the_backlog_is_empty() {
    let md = skill();
    let step0 = section(&md, |l| l.starts_with("## Step 0 "), 2);
    assert!(
        step0.contains("backlog") && step0.contains("空"),
        "Step 0 must say a drain-the-queue argument loops until the backlog is empty:\n{step0}"
    );
    assert!(!md.contains("1件だけ実行して終了"));
    assert!(!md.contains("ループはせず"));
}

// 5. ------------------------------------------- closed list of stop exits

#[test]
fn stop_exits_are_a_closed_list_of_five() {
    let md = skill();
    let sec = section(&md, |l| l.starts_with("### 3-5"), 3);
    for (what, needle) in [
        ("fde report 0", "`fde report` が 0"),
        ("human ratify wait notice", "批准待ち"),
        ("explicit user stop", "明示的な停止"),
        ("circuit trip", "circuit"),
    ] {
        assert!(sec.contains(needle), "3-5 must list exit `{what}`:\n{sec}");
    }
    let bullets = sec.lines().filter(|l| l.starts_with("- ")).count();
    assert_eq!(
        bullets, 5,
        "the exit list must have exactly 5 items:\n{sec}"
    );
    // The fifth exit (fde-multiplex.md §10, human ruling 2026-12-22): every
    // remaining item is a parked open ask awaiting a human answer.
    let park_bullet = sec
        .lines()
        .find(|l| l.starts_with("- ") && l.contains("open ask"))
        .unwrap_or_else(|| panic!("3-5 must list the park exit (open ask):\n{sec}"));
    assert!(
        park_bullet.contains("fde-multiplex.md §10"),
        "the park exit must cite fde-multiplex.md §10:\n{park_bullet}"
    );
    assert!(
        sec.contains("だけ") || sec.contains("のみ"),
        "3-5 must say the list is exhaustive (だけ/のみ)"
    );
}

#[test]
fn budget_compaction_blocked_are_explicitly_not_exits() {
    let md = skill();
    let denial = |l: &&str| {
        l.contains("停止理由ではない")
            || l.contains("出口ではない")
            || l.contains("出口にしない")
            || l.contains("停止しない")
    };
    for (what, keys) in [
        ("budget", &["budgetguard", "予算"][..]),
        ("compaction", &["compaction"][..]),
        ("blocked", &["blocked"][..]),
    ] {
        assert!(
            md.lines()
                .filter(denial)
                .any(|l| keys.iter().any(|k| l.contains(k))),
            "a line must say `{what}` is not a stop reason / exit"
        );
    }
}

// 6. ------------------------------------------------- circuit check flags

#[test]
fn every_circuit_check_invocation_carries_run_session_and_no_compaction_axis() {
    let md = skill();
    let mut cmds: Vec<String> = fenced_logical_lines(&md)
        .into_iter()
        .filter(|l| l.contains("condukt circuit check"))
        .collect();
    cmds.extend(
        inline_spans(&md)
            .into_iter()
            .filter(|s| s.contains("condukt circuit check")),
    );
    assert!(
        !cmds.is_empty(),
        "SKILL.md documents no `condukt circuit check`"
    );
    for c in &cmds {
        assert!(
            c.contains("--run") && c.contains("flow-"),
            "missing --run flow-<id>: {c}"
        );
        assert!(c.contains("--session"), "missing --session: {c}");
        assert!(
            c.contains("--no-compaction-axis"),
            "missing --no-compaction-axis: {c}"
        );
    }
}

// 7. ------------------------------------------------ policy answer --resolve

#[test]
fn every_fenced_policy_answer_example_carries_resolve() {
    let md = skill();
    let cmds: Vec<String> = fenced_logical_lines(&md)
        .into_iter()
        .filter(|l| l.contains("condukt policy answer "))
        .collect();
    assert!(
        !cmds.is_empty(),
        "SKILL.md has no fenced `condukt policy answer`"
    );
    for c in &cmds {
        assert!(
            c.contains("--resolve"),
            "policy answer without --resolve: {c}"
        );
    }
}

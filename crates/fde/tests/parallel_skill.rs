//! R3 (fde-parallel): SKILL.md tells the orchestrator to run independent work in parallel.
//! Needle test: proves the sentences exist and sit in the right sections, not that an
//! orchestrator follows them.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

const RULE: &str = "並列に実行できる資源と作業があるときは、実行する";

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/fde/SKILL.md");
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display())),
    )
}

/// Text from the first occurrence of `from` up to (excluding) the first `to` after it.
fn section<'a>(s: &'a str, from: &str, to: &str) -> &'a str {
    let a = s
        .find(from)
        .unwrap_or_else(|| panic!("heading {from:?} not found in SKILL.md"));
    let rest = &s[a..];
    let b = rest[from.len()..]
        .find(to)
        .unwrap_or_else(|| panic!("heading {to:?} not found after {from:?}"));
    &rest[..from.len() + b]
}

fn must_contain(hay: &str, needles: &[&str], what: &str) {
    for n in needles {
        assert!(hay.contains(n), "{what} must contain needle {n:?}");
    }
}

#[test]
fn skill_contains_all_global_needles() {
    let s = skill();
    must_contain(
        &s,
        &[
            RULE,
            "parallel.red",
            "parallel.green",
            "同じメッセージ",
            "parallelguard",
            "condukt",
            "互いに素",
            "逐次",
            "fde run next",
            "バッチ",
            "tdd",
            "1 つずつ",
        ],
        "SKILL.md",
    );
    assert!(
        s.contains("別の worktree") || s.contains("それぞれの worktree"),
        "SKILL.md must contain `別の worktree` or `それぞれの worktree`"
    );
}

#[test]
fn rule_sits_before_step_a_heading() {
    let s = skill();
    let rule = s.find(RULE).expect("rule sentence missing");
    let head = s
        .find("## (a) 把握")
        .expect("`## (a) 把握` heading missing");
    assert!(rule < head, "rule must come before `## (a) 把握`");
}

#[test]
fn step_c_section_needles() {
    let s = skill();
    let c = section(&s, "## (c) RED", "## (d) fix");
    must_contain(
        c,
        &["parallel.red", "同じメッセージ", "全員が終わる"],
        "step (c) section",
    );
}

#[test]
fn step_d_section_needles() {
    let s = skill();
    let d = section(&s, "## (d) fix", "### 失敗したら");
    must_contain(
        d,
        &[
            "parallel.green",
            "同じメッセージ",
            "互いに素",
            "コミット",
            "全 CMD が戻る",
        ],
        "step (d) section",
    );
}

#[test]
fn batch_barrier_needles() {
    let s = skill();
    let d = section(&s, "## (d) fix", "### 失敗したら");
    assert!(
        d.contains("バッチの修正をすべて統合してコミットしてから"),
        "step (d) must contain the batch barrier sentence"
    );
    let cd = section(&s, "## (c) RED", "### 失敗したら");
    must_contain(
        cd,
        &[
            "commit・merge・checkout・reset・編集をしない",
            "誰も",
            "target root ではない",
            "exit 2",
        ],
        "(c)/(d) sections",
    );
    // The HEAD-change refusal sentence: one sentence naming both, cross-referencing 不変条件 6.
    let found = cd
        .split(['。', '\n'])
        .any(|sent| sent.contains("HEAD が変わる") && sent.contains("exit 2"));
    assert!(
        found,
        "a sentence must contain both `HEAD が変わる` and `exit 2`"
    );
    assert!(
        cd.contains("不変条件 6"),
        "must cross-reference `不変条件 6`"
    );
}

#[test]
fn existing_sentences_are_kept() {
    let s = skill();
    must_contain(
        &s,
        &[
            "テストを書く agent と実装する agent は別にする",
            "自分で `fde evidence red|green|pass` を実行してはならない",
            "agent を起動しない",
        ],
        "SKILL.md (existing sentences)",
    );
}

#[test]
fn serialization_reasons_sit_in_the_rule_paragraph() {
    let s = skill();
    let a = s.find(RULE).expect("rule sentence missing");
    let rest = &s[a..];
    let end = rest.find("\n\n").unwrap_or(rest.len());
    let para = &rest[..end];
    must_contain(
        para,
        &["parallelguard", "condukt", "他の要件の結果"],
        "the rule paragraph",
    );
}

#[test]
fn empty_parallel_is_not_deliverable() {
    let s = skill();
    let d = section(&s, "## (d) fix", "### 失敗したら");
    must_contain(
        d,
        &["dirty", "取り直", "parallel", "空"],
        "step (d) section",
    );
    // `dirty` and `取り直` must be near `parallel` and `空`.
    let i = d.find("取り直").expect("取り直 missing");
    let lo = d[..i].char_indices().rev().nth(400).map_or(0, |(k, _)| k);
    let hi = d[i..]
        .char_indices()
        .nth(400)
        .map_or(d.len(), |(k, _)| i + k);
    let win = &d[lo..hi];
    must_contain(win, &["dirty", "parallel", "空"], "window around `取り直`");
}

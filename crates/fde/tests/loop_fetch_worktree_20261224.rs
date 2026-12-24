#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-loop-fetch R1 / R3: `crates/fde/skills/loop/SKILL.md` の
//! 「## Step 2 — driver 登録」節と「## Step 4 — 解除と報告」節の記述を固定する。
//!
//! 証明すること: 節の中に、origin の fetch・ff-only merge・worktree の後始末の
//! 手順を表すコマンド文字列とキーワードがあり、順序が保たれ、禁止コマンドが
//! 書かれていないこと。
//!
//! 証明しないこと: LLM がこの手順を実行時に守ること、コマンドが実際の repo で
//! 期待どおり動くこと、キーワードを含む文の意味が正しいこと（文言の検査であって
//! 意味の検査ではない）。

use regex::Regex;

fn skill() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/skills/loop/SKILL.md");
    std::fs::read_to_string(path).expect("read loop SKILL.md")
}

/// `heading` で始まる見出し行から、次の `## ` 見出しの直前までを返す。
fn section(heading: &str) -> String {
    let md = skill();
    let mut lines = md.lines().skip_while(|l| !l.starts_with(heading));
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("見出し {heading} が無い"));
    let rest = lines.take_while(|l| !l.starts_with("## "));
    std::iter::once(first)
        .chain(rest)
        .collect::<Vec<_>>()
        .join("\n")
}

fn step2() -> String {
    section("## Step 2 —")
}

fn step4() -> String {
    section("## Step 4 —")
}

fn assert_has(sec: &str, name: &str, needles: &[&str]) {
    for n in needles {
        assert!(sec.contains(n), "{name}: `{n}` が無い:\n{sec}");
    }
}

/// 句点「。」で区切った 1 文が、すべての語を含むこと。
fn assert_sentence(sec: &str, name: &str, needles: &[&str]) {
    assert!(
        sec.split('。')
            .any(|s| needles.iter().all(|n| s.contains(n))),
        "{name}: {needles:?} をすべて含む文が無い:\n{sec}"
    );
}

fn assert_order(sec: &str, name: &str, before: &str, after: &str) {
    let b = sec
        .find(before)
        .unwrap_or_else(|| panic!("{name}: `{before}` が無い:\n{sec}"));
    let a = sec
        .find(after)
        .unwrap_or_else(|| panic!("{name}: `{after}` が無い:\n{sec}"));
    assert!(
        b < a,
        "{name}: `{before}` は `{after}` より前に書く:\n{sec}"
    );
}

fn assert_lacks(sec: &str, name: &str, forbidden: &[&str]) {
    for f in forbidden {
        assert!(!sec.contains(f), "{name}: `{f}` を書いてはならない:\n{sec}");
    }
}

#[test]
fn r1_step2_fetch_order() {
    assert_order(
        &step2(),
        "Step 2",
        "backlog driver register",
        "git fetch origin",
    );
}

#[test]
fn r1_step2_measures_ahead_behind() {
    assert_has(&step2(), "Step 2", &["main...origin/main"]);
}

#[test]
fn r1_step2_ff_only_when_behind() {
    let sec = step2();
    assert_has(&sec, "Step 2", &["--ff-only"]);
    assert_sentence(&sec, "Step 2", &["遅れ", "1 以上"]);
}

#[test]
fn r1_step2_diverged_reports_and_continues() {
    let sec = step2();
    assert_sentence(&sec, "Step 2", &["分岐", "merge せず"]);
    assert_has(&sec, "Step 2", &["報告", "続ける"]);
}

#[test]
fn r1_step2_fetch_failure_is_not_a_stop() {
    let sec = step2();
    assert_has(&sec, "Step 2", &["fetch", "停止理由ではない"]);
}

#[test]
fn r1_step2_rejected_register_does_not_fetch() {
    assert_sentence(&step2(), "Step 2", &["拒否", "fetch", "しない"]);
}

#[test]
fn r1_step2_every_git_merge_is_ff_only() {
    let sec = step2();
    let merge = Regex::new(r"git( -C \S+)? merge\b").expect("regex");
    let lines: Vec<&str> = sec.lines().filter(|l| merge.is_match(l)).collect();
    assert!(
        !lines.is_empty(),
        "Step 2: `git merge --ff-only` の行が無い:\n{sec}"
    );
    for l in lines {
        assert!(
            l.contains("--ff-only"),
            "Step 2: `--ff-only` の無い git merge の行: {l}"
        );
    }
    assert_lacks(&sec, "Step 2", &["git pull", "git rebase", "git reset"]);
}

#[test]
fn r3_step2_reports_removal_candidates_without_removing() {
    assert_has(
        &step2(),
        "Step 2",
        &["git worktree list", "削除候補", "削除しない"],
    );
}

#[test]
fn r3_step4_forget_before_worktree_remove() {
    assert_order(&step4(), "Step 4", "fde forget", "git worktree remove");
}

#[test]
fn r3_step4_verifies_and_reports() {
    assert_has(
        &step4(),
        "Step 4",
        &["git worktree list", "cwd", "残した", "迂回しない"],
    );
}

#[test]
fn r3_step4_has_no_forced_removal() {
    let sec = step4();
    // 削除手順が無い節は「禁止文字列が無い」を素通りするので、先に手順の存在を求める。
    assert_has(&sec, "Step 4", &["git worktree remove"]);
    assert_lacks(
        &sec,
        "Step 4",
        &["worktree remove --force", "rm -rf", "git branch -D"],
    );
}

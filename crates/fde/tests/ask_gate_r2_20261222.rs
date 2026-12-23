#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R2: `fde ask-gate` は、ラベルが `(Recommended)` で終わる選択肢を持つ
//! 質問に、僅差の宣言 `[close-call: <理由>]`（理由は空でない）も戻せない操作の宣言
//! `[irreversible: <delete|production|payment|external-send|customer-submission>]` も
//! 無いとき deny する。理由は `fde decide` と `[close-call:` を示す。
//!
//! 偽 GREEN 対策: allow 系の各ケースは、同じ質問から宣言だけを外した deny 対照
//! (`deny_baseline`) と対で走る。常に allow / 常に deny の実装はどちらかで落ちる。
//! 未実装（未知サブコマンド）なら exit 0 の assert で落ちる。
//!
//! このテストが証明しないこと: 宣言の真偽（A1: 機械判定できない。事後レビューで人間が見る）、
//! 実 Claude Code の payload の完全な形（合成）、`fde pending` / `fde decide` コマンドが
//! 実在し動くこと（理由に名前が出ることだけを見る）、R3 の push-grant deny、
//! hooks.json の配線。実装者とは別の test author が書いた (CLAUDE.md §2(a))。
//! 実行: `cargo test -p fde --test ask_gate_r2_20261222`

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, stderr, stdout, TempPlace};
use serde_json::{json, Value};

fn show(out: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        code(out),
        stdout(out),
        stderr(out)
    )
}

fn ask_gate(cwd: &Path, state: &Path, stdin: &[u8]) -> Output {
    let home = TempPlace::new("fde-askgate-home-");
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("ask-gate")
        .env("FDE_STATE_DIR", state)
        .env("HOME", &home.path)
        .env_remove("FDE_TEST_GRANT_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde ask-gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(stdin);
    }
    child.wait_with_output().expect("wait")
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn reason(out: &Output) -> String {
    serde_json::from_str::<Value>(stdout(out).trim())
        .ok()
        .and_then(|v| {
            v.get("hookSpecificOutput")?
                .get("permissionDecisionReason")?
                .as_str()
                .map(str::to_string)
        })
        .unwrap_or_default()
}

struct Fx {
    cwd: TempPlace,
    state: TempPlace,
}

impl Fx {
    fn new() -> Self {
        Fx {
            cwd: TempPlace::new("fde-askgate-cwd-"),
            state: TempPlace::new("fde-askgate-state-"),
        }
    }

    fn run(&self, questions: Value) -> Output {
        let p = pretooluse_payload(
            &self.cwd.path,
            "AskUserQuestion",
            json!({ "questions": questions }),
        );
        ask_gate(&self.cwd.path, &self.state.path, p.as_bytes())
    }

    fn run_one(&self, question: &str, labels: &[&str]) -> Output {
        self.run(json!([q(question, labels)]))
    }

    fn assert_deny(&self, question: &str, labels: &[&str], why: &str) -> Output {
        let out = self.run_one(question, labels);
        assert_eq!(code(&out), Some(0), "{why}: exit 0 で応答: {}", show(&out));
        assert_eq!(
            decision(&out).as_deref(),
            Some("deny"),
            "{why}: deny されるはず: {}",
            show(&out)
        );
        out
    }

    fn assert_allow(&self, question: &str, labels: &[&str], why: &str) {
        let out = self.run_one(question, labels);
        assert_eq!(code(&out), Some(0), "{why}: exit 0 で応答: {}", show(&out));
        assert_ne!(
            decision(&out).as_deref(),
            Some("deny"),
            "{why}: allow されるはず: {}",
            show(&out)
        );
    }
}

fn q(question: &str, labels: &[&str]) -> Value {
    let options: Vec<Value> = labels
        .iter()
        .map(|l| json!({"label": l, "description": "d"}))
        .collect();
    json!({"question": question, "header": "q", "multiSelect": false, "options": options})
}

const REC: [&str; 2] = ["案A (Recommended)", "案B"];

#[test]
fn deny_baseline_undeclared_recommended_names_decide_and_close_call() {
    let fx = Fx::new();
    let out = fx.assert_deny("どちらにしますか?", &REC, "宣言なしの (Recommended)");
    let r = reason(&out);
    assert!(r.contains("fde decide"), "理由に `fde decide`: {r:?}");
    assert!(r.contains("[close-call:"), "理由に `[close-call:`: {r:?}");
    assert!(r.contains("fde pending"), "理由に `fde pending`: {r:?}");
}

#[test]
fn close_call_with_reason_allows_but_same_question_without_it_denies() {
    let fx = Fx::new();
    fx.assert_deny("どちらにしますか?", &REC, "対照: 宣言なし");
    fx.assert_allow(
        "どちらにしますか? [close-call: A と B の差が小さい]",
        &REC,
        "close-call 理由あり",
    );
}

#[test]
fn irreversible_declaration_allows_for_each_listed_kind() {
    let fx = Fx::new();
    fx.assert_deny("実行しますか?", &REC, "対照: 宣言なし");
    for kind in [
        "delete",
        "production",
        "payment",
        "external-send",
        "customer-submission",
    ] {
        fx.assert_allow(
            &format!("実行しますか? [irreversible: {kind}]"),
            &REC,
            &format!("irreversible: {kind}"),
        );
    }
}

#[test]
fn irreversible_with_unlisted_kind_does_not_count_as_declaration() {
    let fx = Fx::new();
    fx.assert_deny(
        "実行しますか? [irreversible: whatever]",
        &REC,
        "列挙外の kind は宣言ではない",
    );
    fx.assert_deny(
        "実行しますか? [irreversible: ]",
        &REC,
        "空の kind は宣言ではない",
    );
}

#[test]
fn empty_close_call_reason_counts_as_no_declaration() {
    let fx = Fx::new();
    // 対照: 理由があれば allow（同じ質問形）。
    fx.assert_allow("選択? [close-call: 差が小さい]", &REC, "対照: 理由あり");
    for text in [
        "選択? [close-call: ]",
        "選択? [close-call:]",
        "選択? [close-call:    ]",
    ] {
        fx.assert_deny(text, &REC, &format!("理由が空: {text}"));
    }
}

#[test]
fn question_without_recommended_label_is_not_denied_by_r2() {
    let fx = Fx::new();
    fx.assert_deny("どちらにしますか?", &REC, "対照: Recommended あり");
    fx.assert_allow("どちらにしますか?", &["案A", "案B"], "Recommended 無し");
    // 末尾でない (Recommended) はラベルが `(Recommended)` で終わらないので対象外。
    fx.assert_allow(
        "どちらにしますか?",
        &["(Recommended) 案A", "案B"],
        "(Recommended) がラベル末尾でない",
    );
}

#[test]
fn declaration_in_one_question_does_not_cover_another_question() {
    let fx = Fx::new();
    let declared = q("Q1 [close-call: 差が小さい]", &REC);
    let undeclared = q("Q2 どちらにしますか?", &REC);
    let out = fx.run(json!([declared.clone(), undeclared]));
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "宣言の無い Q2 があれば全体で deny: {}",
        show(&out)
    );
    // 対照: 両方宣言済みなら allow。
    let both = fx.run(json!([
        declared.clone(),
        q("Q2 [irreversible: delete]", &REC)
    ]));
    assert_eq!(code(&both), Some(0), "{}", show(&both));
    assert_ne!(decision(&both).as_deref(), Some("deny"), "{}", show(&both));
}

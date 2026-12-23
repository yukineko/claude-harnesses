// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 拒否文: 既定（target.toml 無し=delegated-reversible）の target でも、未批准時の gate 拒否文が
//! 人間への AskUserQuestion → `fde ratify --by-ask` を案内している。
//! 期待（修正後）: ratify 設定が delegated（既定）なら `fde ratify --delegated --verdict` を案内し、
//! `ratify = "human"` のときは従来の Ask（`--by-ask`）を案内する。
//! Run: `cargo test -p fde --features test-grant-dir --test backlog_20261216_deny_text_delegated`

mod common;

use common::{code, parse_resolved, pretooluse_payload, run_gate, show, stdout, Engagement};
use serde_json::json;

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

/// 未批准の登録済み target への Edit を gate に通し、stdout を返す。
fn deny_text(human: bool) -> String {
    deny_text_with(if human {
        Some(Some("ratify = \"human\"\n"))
    } else {
        None
    })
}

/// `target`: None=target.toml 無し / Some(Some(text))=その内容で書く / Some(None)=target.toml を読めない形(ディレクトリ)にする。
fn deny_text_with(target: Option<Option<&str>>) -> String {
    let e = Engagement::new(REQS);
    e.begin();
    let res = e.fde(&["resolve"]);
    let (_root, key) = parse_resolved(&res);
    if let Some(content) = target {
        let dir = crate::common::target_dir_of(&e.state.path, &key);
        std::fs::create_dir_all(&dir).expect("mkdir target state");
        match content {
            Some(text) => std::fs::write(dir.join("target.toml"), text).expect("write target.toml"),
            None => std::fs::create_dir_all(dir.join("target.toml")).expect("mkdir target.toml"),
        }
    }
    let file = e.root().join("edited.txt");
    let p = pretooluse_payload(
        e.root(),
        "Edit",
        json!({"file_path": file.to_str().unwrap(), "old_string": "a", "new_string": "b"}),
    );
    let out = run_gate(e.root(), &e.state.path, p.as_bytes());
    assert_eq!(code(&out), Some(2), "gate exit: {}", show(&out));
    let s = stdout(&out);
    assert!(
        s.contains("is not ratified"),
        "fixture: gate must deny with the unratified message: {s}"
    );
    s
}

#[test]
fn default_target_deny_text_points_to_delegated_verdict() {
    let s = deny_text(false);
    assert!(
        s.contains("--delegated"),
        "既定(delegated)target の拒否文に `--delegated` が無い: {s}"
    );
    assert!(
        s.contains("--verdict"),
        "既定(delegated)target の拒否文に `--verdict` が無い: {s}"
    );
}

#[test]
fn human_target_deny_text_points_to_by_ask() {
    let s = deny_text(true);
    assert!(
        s.contains("--by-ask"),
        "ratify = \"human\" の拒否文に `--by-ask` が無い: {s}"
    );
}

#[test]
fn default_target_deny_text_does_not_point_to_by_ask() {
    let s = deny_text(false);
    assert!(
        !s.contains("--by-ask"),
        "既定(delegated)target の拒否文が `--by-ask` を案内している: {s}"
    );
}

#[test]
fn human_target_deny_text_points_to_ask_user_question_marker() {
    let s = deny_text(true);
    assert!(
        s.contains("AskUserQuestion"),
        "human の拒否文に AskUserQuestion が無い: {s}"
    );
    assert!(
        s.contains("[fde-ratify"),
        "human の拒否文に `[fde-ratify` マーカーが無い: {s}"
    );
}

#[test]
fn malformed_target_toml_deny_text_is_treated_as_human() {
    let s = deny_text_with(Some(Some("ratify = [[[ not toml\n")));
    assert!(
        s.contains("--by-ask"),
        "target.toml が壊れているときは human 扱い(従来の Ask 案内)でなければならない: {s}"
    );
}

#[test]
fn unreadable_target_toml_deny_text_is_treated_as_human() {
    let s = deny_text_with(Some(None));
    assert!(
        s.contains("--by-ask"),
        "target.toml が読めないときは human 扱い(従来の Ask 案内)でなければならない: {s}"
    );
}

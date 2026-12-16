// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 拒否文: 既定（target.toml 無し=delegated-reversible）の target でも、未批准時の gate 拒否文が
//! 人間への AskUserQuestion → `fde ratify --by-ask` を案内している。
//! 期待（修正後）: ratify 設定が delegated（既定）なら `fde ratify --delegated --verdict` を案内し、
//! `ratify = "human"` のときは従来の Ask（`--by-ask`）を案内する。
//! Run: `cargo test -p fde --test backlog_20261216_deny_text_delegated -- --ignored`

mod common;

use common::{code, parse_resolved, pretooluse_payload, run_gate, show, stdout, Engagement};
use serde_json::json;

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

/// 未批准の登録済み target への Edit を gate に通し、stdout を返す。
fn deny_text(human: bool) -> String {
    let e = Engagement::new(REQS);
    e.begin();
    let res = e.fde(&["resolve"]);
    let (_root, key) = parse_resolved(&res);
    if human {
        let dir = e.state.path.join("targets").join(&key);
        std::fs::create_dir_all(&dir).expect("mkdir target state");
        std::fs::write(dir.join("target.toml"), "ratify = \"human\"\n").expect("write target.toml");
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
#[ignore = "RED(backlog:deny-text): 既定 target の拒否文が --delegated --verdict ではなく --by-ask の Ask を案内している"]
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

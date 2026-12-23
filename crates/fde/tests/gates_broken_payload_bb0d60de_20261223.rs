#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog bb0d60de: `fde ask-gate` / `fde memory-gate` が読めない PreToolUse payload を
//! 無出力 exit 0 で allow する。CLAUDE.md §3: 判定不能（パース不能・型違い・空入力）は
//! clean ではなく block / ask に解決する。
//!
//! 制限側 = exit 0 かつ stdout が PreToolUse JSON で
//! `hookSpecificOutput.permissionDecision` が `deny` または `ask`
//! （両ゲートが実際に deny を返す形は ask_gate_r1 / memory_gate_r7 が固定済み）。
//! 無出力・空 stdout・`allow` は制限側ではない。clap の未知サブコマンド (exit 2) も
//! 制限側と数えない（各ゲートで先に control が allow を返すことを assert する）。
//!
//! 既存の `gate_failopen_red_20261222`（#[ignore]）と
//! `memory_gate_r7_20261222::unreadable_payload_is_allowed`（現行 fail-open を固定）は
//! この方針と矛盾する。後者は修正時に更新が要る。
//!
//! 証明しないこと: ゲート本体の panic、巨大/読めない stdin、実 Claude Code の payload 形。
//! 実ホーム・実 state は触らない（HOME / FDE_STATE_DIR / FDE_TEST_GRANT_HOME を temp に）。
//! 実行: `cargo test -p fde --test gates_broken_payload_bb0d60de_20261223`

mod common;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, stderr, stdout, TempPlace};
use serde_json::{json, Value};

fn run(sub: &str, stdin: &[u8]) -> Output {
    let cwd = TempPlace::new("fde-bp-cwd-");
    let state = TempPlace::new("fde-bp-state-");
    let home = TempPlace::new("fde-bp-home-");
    let mut child = Command::new(fde_bin())
        .current_dir(&cwd.path)
        .arg(sub)
        .env("FDE_STATE_DIR", &state.path)
        .env("HOME", &home.path)
        .env("FDE_TEST_GRANT_HOME", &home.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde");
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

fn show(out: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        code(out),
        stdout(out),
        stderr(out)
    )
}

fn assert_restrictive(sub: &str, label: &str, out: &Output) {
    println!("MEASURE {sub} [{label}]: {}", show(out));
    assert_eq!(code(out), Some(0), "{sub} [{label}] exit: {}", show(out));
    let d = decision(out);
    assert!(
        matches!(d.as_deref(), Some("deny") | Some("ask")),
        "{sub} [{label}]: 判定不能は deny/ask に解決する（得た decision={d:?}）: {}",
        show(out)
    );
}

fn assert_allow(sub: &str, out: &Output) {
    assert_eq!(code(out), Some(0), "{sub} control exit: {}", show(out));
    let d = decision(out);
    assert!(
        !matches!(d.as_deref(), Some("deny") | Some("ask")),
        "{sub} control: 正常な payload は allow のまま: {}",
        show(out)
    );
}

fn control_payload(sub: &str) -> String {
    let cwd = TempPlace::new("fde-bp-ctl-");
    if sub == "ask-gate" {
        // fde の人間経路 marker を含む質問は ask-gate の対象外で allow。
        pretooluse_payload(
            &cwd.path,
            "AskUserQuestion",
            json!({"questions": [{
                "question": "確認 [fde-ratify x]",
                "header": "q",
                "multiSelect": false,
                "options": [
                    {"label": "はい (Recommended)", "description": "d"},
                    {"label": "いいえ", "description": "d"}
                ],
            }]}),
        )
    } else {
        // memory dir の外への Write は allow。
        let f = cwd.path.join("note.md");
        pretooluse_payload(
            &cwd.path,
            "Write",
            json!({"file_path": f.to_string_lossy(), "content": "---\ntype: feedback\n---\nx\n"}),
        )
    }
}

fn check(sub: &str) {
    // control: サブコマンドが存在し、正常 payload は allow（空実装・常時 deny の双方を排除）。
    let ctl = control_payload(sub);
    assert_allow(sub, &run(sub, ctl.as_bytes()));

    let truncated = ctl[..ctl.len() / 2].to_string();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("broken-json", b"{not json".to_vec()),
        ("empty-stdin", Vec::new()),
        ("null", b"null".to_vec()),
        ("array", b"[]".to_vec()),
        ("wrong-type", br#"{"tool_name": 5}"#.to_vec()),
        ("truncated", truncated.into_bytes()),
    ];
    let mut failed = Vec::new();
    for (label, bytes) in &cases {
        let out = run(sub, bytes);
        let d = decision(&out);
        let ok = code(&out) == Some(0) && matches!(d.as_deref(), Some("deny") | Some("ask"));
        println!("MEASURE {sub} [{label}]: {}", show(&out));
        if !ok {
            failed.push(*label);
        }
    }
    assert!(
        failed.is_empty(),
        "{sub}: 次の payload が deny/ask に解決されず allow された: {failed:?}"
    );
}

macro_rules! per_case {
    ($name:ident, $sub:expr, $label:expr, $bytes:expr) => {
        #[test]
        fn $name() {
            let ctl = control_payload($sub);
            assert_allow($sub, &run($sub, ctl.as_bytes()));
            let out = run($sub, $bytes);
            assert_restrictive($sub, $label, &out);
        }
    };
}

per_case!(
    ask_gate_broken_json,
    "ask-gate",
    "broken-json",
    b"{not json"
);
per_case!(ask_gate_empty_stdin, "ask-gate", "empty-stdin", b"");
per_case!(ask_gate_null, "ask-gate", "null", b"null");
per_case!(ask_gate_array, "ask-gate", "array", b"[]");
per_case!(
    ask_gate_wrong_type,
    "ask-gate",
    "wrong-type",
    br#"{"tool_name": 5}"#
);
per_case!(
    memory_gate_broken_json,
    "memory-gate",
    "broken-json",
    b"{not json"
);
per_case!(memory_gate_empty_stdin, "memory-gate", "empty-stdin", b"");
per_case!(memory_gate_null, "memory-gate", "null", b"null");
per_case!(memory_gate_array, "memory-gate", "array", b"[]");
per_case!(
    memory_gate_wrong_type,
    "memory-gate",
    "wrong-type",
    br#"{"tool_name": 5}"#
);

#[test]
fn ask_gate_truncated_valid_payload() {
    let ctl = control_payload("ask-gate");
    assert_allow("ask-gate", &run("ask-gate", ctl.as_bytes()));
    let t = &ctl.as_bytes()[..ctl.len() / 2];
    assert_restrictive("ask-gate", "truncated", &run("ask-gate", t));
}

#[test]
fn memory_gate_truncated_valid_payload() {
    let ctl = control_payload("memory-gate");
    assert_allow("memory-gate", &run("memory-gate", ctl.as_bytes()));
    let t = &ctl.as_bytes()[..ctl.len() / 2];
    assert_restrictive("memory-gate", "truncated", &run("memory-gate", t));
}

#[test]
fn ask_gate_resolves_every_malformed_payload_restrictively() {
    check("ask-gate");
}

#[test]
fn memory_gate_resolves_every_malformed_payload_restrictively() {
    check("memory-gate");
}

#[test]
fn controls_stay_allow() {
    for sub in ["ask-gate", "memory-gate"] {
        let ctl = control_payload(sub);
        assert_allow(sub, &run(sub, ctl.as_bytes()));
    }
}

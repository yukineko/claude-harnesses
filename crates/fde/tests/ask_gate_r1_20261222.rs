#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R1: `fde ask-gate` — AskUserQuestion 専用の PreToolUse 入口。
//!
//! 契約: hooks.json に matcher `AskUserQuestion` の PreToolUse エントリがあり、既存の
//! `Bash|Edit|Write|MultiEdit|NotebookEdit` -> `fde gate` は変わらない。ask-gate は
//! 壊れた JSON・questions 無しは allow（出力なし exit 0）。fde の人間経路 marker
//! (`[fde-ratify ` `[fde-forget ` `[fde-handover `) を含む質問は R2 の対象外で allow。
//! 対照として、宣言なしの `(Recommended)` 質問は deny される（ask-gate が常に空出力で
//! 終わる空実装でないことの証明）。
//!
//! 偽 GREEN 対策: allow 系は「サブコマンドが存在し exit 0 で応答する」ことを
//! 先に assert する（未知サブコマンドは非 0 で落ちる）。
//!
//! このテストが証明しないこと: 実 Claude Code が渡す payload の完全な形（合成）、
//! ask-gate 自身の panic -> allow（panic を注入する手段が無い）、`ratify = "human"` の
//! 質問の判別（marker の有無だけを見る）、hooks.json が settings に配線され実際に
//! 発火すること、R2/R3 の deny 条件の網羅（別ファイル）。
//! 実装者とは別の test author が書いた (CLAUDE.md §2(a))。
//! 実行: `cargo test -p fde --test ask_gate_r1_20261222`

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, stderr, stdout, Engagement, TempPlace};
use serde_json::{json, Value};

fn show(out: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        code(out),
        stdout(out),
        stderr(out)
    )
}

/// `fde ask-gate` に stdin を渡す。state dir は一時ディレクトリ、実ホームは読ませない。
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

fn ask_payload(cwd: &Path, question: &str, labels: &[&str]) -> String {
    let options: Vec<Value> = labels
        .iter()
        .map(|l| json!({"label": l, "description": "d"}))
        .collect();
    pretooluse_payload(
        cwd,
        "AskUserQuestion",
        json!({"questions": [{
            "question": question,
            "header": "q",
            "multiSelect": false,
            "options": options,
        }]}),
    )
}

/// allow = exit 0 かつ deny 出力なし。
fn assert_allow(out: &Output, why: &str) {
    assert_eq!(
        code(out),
        Some(0),
        "{why}: exit 0 で応答する: {}",
        show(out)
    );
    assert_ne!(
        decision(out).as_deref(),
        Some("deny"),
        "{why}: deny してはならない: {}",
        show(out)
    );
    assert!(
        !stdout(out).contains("\"deny\""),
        "{why}: stdout に deny が無い: {}",
        show(out)
    );
}

fn hooks_json() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    serde_json::from_str(&fs::read_to_string(&p).expect("read hooks.json")).expect("parse")
}

fn pretooluse_entries() -> Vec<Value> {
    hooks_json()["hooks"]["PreToolUse"]
        .as_array()
        .expect("PreToolUse array")
        .clone()
}

fn commands_of(entry: &Value) -> Vec<String> {
    entry["hooks"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|h| h["command"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn hooks_json_has_askuserquestion_pretooluse_entry_for_ask_gate() {
    let entries = pretooluse_entries();
    let ask = entries
        .iter()
        .find(|e| e["matcher"].as_str() == Some("AskUserQuestion"))
        .unwrap_or_else(|| {
            panic!("matcher `AskUserQuestion` の PreToolUse entry が無い: {entries:?}")
        });
    let cmds = commands_of(ask);
    assert!(
        cmds.iter().any(|c| c.ends_with("/bin/fde ask-gate")),
        "AskUserQuestion entry は `fde ask-gate` を呼ぶ: {cmds:?}"
    );
    // matcher は AskUserQuestion だけ（他ツールを混ぜない）。
    assert_eq!(ask["matcher"].as_str(), Some("AskUserQuestion"));
}

#[test]
fn existing_fde_gate_entry_is_unchanged() {
    let entries = pretooluse_entries();
    let gate = entries
        .iter()
        .find(|e| e["matcher"].as_str() == Some("Bash|Edit|Write|MultiEdit|NotebookEdit"))
        .unwrap_or_else(|| panic!("既存の gate entry が消えた: {entries:?}"));
    let cmds = commands_of(gate);
    assert_eq!(cmds.len(), 1, "既存 entry の hook は 1 つのまま: {cmds:?}");
    assert!(cmds[0].ends_with("/bin/fde gate"), "{cmds:?}");
    // 既存 matcher に AskUserQuestion を足していない（足すと全 Ask が gate で deny される）。
    assert!(
        !gate["matcher"]
            .as_str()
            .unwrap()
            .contains("AskUserQuestion"),
        "fde gate の matcher に AskUserQuestion を混ぜない"
    );
}

#[test]
fn ask_gate_denies_broken_json_and_missing_questions() {
    let cwd = TempPlace::new("fde-askgate-cwd-");
    let state = TempPlace::new("fde-askgate-state-");
    let cases: [(&str, String); 5] = [
        ("壊れた JSON", "{not json".to_string()),
        ("空 stdin", String::new()),
        (
            "questions 無し",
            pretooluse_payload(&cwd.path, "AskUserQuestion", json!({})),
        ),
        (
            "questions が配列でない",
            pretooluse_payload(&cwd.path, "AskUserQuestion", json!({"questions": "x"})),
        ),
        ("JSON だが object でない", "[1,2,3]".to_string()),
    ];
    for (name, body) in cases {
        let out = ask_gate(&cwd.path, &state.path, body.as_bytes());
        assert_eq!(code(&out), Some(0), "{name}: exit 0: {}", show(&out));
        assert_eq!(
            decision(&out).as_deref(),
            Some("deny"),
            "{name}: cannot-determine must deny (CLAUDE.md 3, bb0d60de): {}",
            show(&out)
        );
    }
}

#[test]
fn ask_gate_allows_plain_question_without_recommended() {
    let cwd = TempPlace::new("fde-askgate-cwd-");
    let state = TempPlace::new("fde-askgate-state-");
    let p = ask_payload(&cwd.path, "どちらの実装にしますか?", &["A", "B"]);
    assert_allow(&ask_gate(&cwd.path, &state.path, p.as_bytes()), "plain Ask");
}

#[test]
fn ask_gate_allows_ratify_marker_in_state_with_unratified_target() {
    let e = Engagement::new(&[("R1", "does x")]);
    e.begin();
    let q = "この仕様を批准しますか? [fde-ratify somekey 0123abcd R1]";
    let p = ask_payload(e.root(), q, &["批准する", "批准しない"]);
    let out = ask_gate(e.root(), &e.state.path, p.as_bytes());
    assert_allow(&out, "登録済み・未批准 target での fde-ratify marker");
}

#[test]
fn ask_gate_exempts_human_path_markers_even_with_recommended_label() {
    // R2 の deny 条件（宣言なしの `(Recommended)`）を満たしていても、
    // 人間経路 marker があれば R2 の対象外で allow。
    let cwd = TempPlace::new("fde-askgate-cwd-");
    let state = TempPlace::new("fde-askgate-state-");
    for marker in ["[fde-ratify k fp R1]", "[fde-forget k]", "[fde-handover k]"] {
        let p = ask_payload(
            &cwd.path,
            &format!("確認 {marker}"),
            &["はい (Recommended)", "いいえ"],
        );
        assert_allow(
            &ask_gate(&cwd.path, &state.path, p.as_bytes()),
            &format!("marker {marker}"),
        );
    }
}

#[test]
fn control_ask_gate_is_not_a_noop_it_denies_undeclared_recommended() {
    // deny 側の対照: 常に allow を返す空実装はここで落ちる。
    let cwd = TempPlace::new("fde-askgate-cwd-");
    let state = TempPlace::new("fde-askgate-state-");
    let p = ask_payload(
        &cwd.path,
        "どちらにしますか?",
        &["案A (Recommended)", "案B"],
    );
    let out = ask_gate(&cwd.path, &state.path, p.as_bytes());
    assert_eq!(
        code(&out),
        Some(0),
        "hook は exit 0 で deny を JSON で返す: {}",
        show(&out)
    );
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "宣言なしの (Recommended) は deny: {}",
        show(&out)
    );
}

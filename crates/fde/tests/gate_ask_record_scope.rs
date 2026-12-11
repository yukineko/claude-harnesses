#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! gate の ask-record deny は「`fde ask-record` を起動するコマンド」だけに限る。
//!
//! 仕様: `fde` / `fde-<suffix>` / パス末尾が fde 系の語 の直後に空白を挟んで `ask-record`、
//! その後が 文字列末尾・空白・`<>|;&)` のいずれか、がコマンド文字列のどこか
//! (引用符内・heredoc 本文含む) にあれば deny。単なる文字列 `ask-record` では deny しない。
//! 登録 target の有無に関わらない。
//!
//! 証明しないこと: ask-record 自体の動作、他の Bash deny 規則、Write/Edit 経路、
//! 実 Claude Code の payload 完全形、登録 target がある state dir での allow 側。
//! 偽 GREEN 対策: allow 側は同じ harness で deny される例を対照として走らせる。

mod common;

use std::process::Output;

use common::{code, pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate_bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-scope-state-");
    let cwd = TempPlace::new("fde-scope-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

fn assert_denied(cmd: &str) {
    let out = gate_bash(cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "deny のはず: {cmd:?} / {out:?}"
    );
    assert_eq!(code(&out), Some(2), "deny は exit 2: {cmd:?}");
}

fn assert_allowed(cmd: &str) {
    let out = gate_bash(cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "allow のはず: {cmd:?} / {out:?}"
    );
}

#[test]
fn invoking_ask_record_is_still_denied() {
    for c in [
        "fde ask-record",
        "fde ask-record < /tmp/x.json",
        "echo x | fde ask-record",
        "fde status && fde ask-record",
        "fde ratify --by-ask && fde ask-record",
        "/home/u/.claude/plugins/cache/yukineko/fde/0.1.72/bin/fde ask-record",
        "fde-linux-x86_64 ask-record",
        "sh -c 'fde ask-record'",
        "(fde ask-record)",
    ] {
        assert_denied(c);
    }
}

#[test]
fn merely_mentioning_ask_record_is_allowed() {
    // 対照: 同じ harness で起動形は deny される (全部 allow する実装を弾く)
    assert_denied("fde ask-record");
    for c in [
        "grep -n ask-record src/ask.rs",
        "cat notes.md",
        "python3 - <<'EOF'\nprint(\"fde ask-record: nothing recorded\")\nEOF",
        "echo fde-ask-record-notes",
    ] {
        assert_allowed(c);
    }
}

// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 4e1e0dec: 未批准 target の中を cwd にした単独の `fde status` が fde gate に
//! deny されるという報告の再現テスト。SKILL.md「未批准 target 内の読み取り」節の
//! `fde status|report|run next|resolve|evidence verify` の単独呼び出しを確かめる。
//!
//! 証明すること: cwd が未批准 target の root のとき、`fde gate`(PreToolUse)は上の
//! 単独呼び出し(絶対 target 引数つきの status、インストール済み plugin bin の絶対パス
//! 綴りを含む)を allow し、`;` 連結とリダイレクトは deny する。
//!
//! 証明しないこと: 実機の hook 配線と、稼働中の(rollout 済みの)版の挙動、target の
//! サブディレクトリや worktree を cwd にした場合、複数 target 登録時、state dir が
//! 壊れている場合、許可した fde サブコマンドを実行したときの副作用、他のオプション。
//! 報告時点の版がどれだったかも分からない。
//! Run: `cargo test -p fde --test backlog_4e1e0dec_status_in_unratified_target`.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

/// begin だけして批准していない target。
fn unratified() -> Engagement {
    let e = Engagement::new(&[("R1", "the fixture does one thing")]);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "fixture: begun target is unratified: {}",
        show(&st)
    );
    e
}

/// cwd = target root で `fde gate` を走らせ、(permissionDecision, 全出力) を返す。
fn gate(e: &Engagement, home: &Path, cmd: &str) -> (Option<String>, Output) {
    let payload = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", home)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("wait fde gate");
    let decision = serde_json::from_slice::<Value>(&out.stdout)
        .ok()
        .and_then(|v| {
            v["hookSpecificOutput"]["permissionDecision"]
                .as_str()
                .map(str::to_owned)
        });
    (decision, out)
}

fn check(e: &Engagement, home: &Path, cmd: &str, expected: &str) {
    let (decision, out) = gate(e, home, cmd);
    assert_eq!(
        decision.as_deref(),
        Some(expected),
        "`{cmd}` must be {expected}:\n{}",
        show(&out)
    );
}

fn check_in_fresh_target(cmd: &str, expected: &str) {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    check(&e, &home.path, cmd, expected);
}

#[test]
fn allow_status() {
    check_in_fresh_target("fde status", "allow");
}

#[test]
fn allow_status_with_absolute_target() {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let cmd = format!("fde status {}", e.root().display());
    check(&e, &home.path, &cmd, "allow");
}

#[test]
fn allow_report() {
    check_in_fresh_target("fde report", "allow");
}

#[test]
fn allow_run_next() {
    check_in_fresh_target("fde run next", "allow");
}

#[test]
fn allow_resolve() {
    check_in_fresh_target("fde resolve", "allow");
}

#[test]
fn allow_evidence_verify() {
    check_in_fresh_target("fde evidence verify", "allow");
}

#[test]
#[ignore = "backlog 4e1e0dec: RED until fixed"]
fn allow_status_by_installed_plugin_bin_path() {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let bin_dir = home
        .path
        .join(".claude/plugins/cache/yukineko/fde/0.0.1/bin");
    std::fs::create_dir_all(&bin_dir).expect("plugin bin dir");
    let bin = bin_dir.join("fde");
    std::fs::write(&bin, "#!/bin/sh\nexit 0\n").expect("fake launcher");
    // 対照: gate はこのパスをインストール済み bin と認識している(fixture の不備ではない)。
    let version = format!("{} --version", bin.display());
    check(&e, &home.path, &version, "allow");
    let cmd = format!("{} status", bin.display());
    check(&e, &home.path, &cmd, "allow");
}

// --- 回帰ガード ---

#[test]
fn deny_status_chained() {
    check_in_fresh_target("fde status; touch x", "deny");
}

#[test]
fn deny_status_redirected() {
    check_in_fresh_target("fde status > out", "deny");
}

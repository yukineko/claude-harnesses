// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 連結した `cd /tmp; fde --version` を拒否すること自体は正しいが、理由が
//! 「subcommand word cannot be statically resolved」なのは誤り(`--version` はリテラル)。
//! 923b44e5 / spec fde-923b44e5 R1。
//! Run: `cargo test -p fde --test backlog_20261224_chained_version_deny_reason`.
//!
//! 証明しないこと: 正しい理由の具体的な文言(`standalone` か `単独` を含むことだけを見る)、
//! `-V`・`--help`・`-h` の連結形、パス指定(`/path/fde --version`)、heredoc 内の言及、
//! 複数の target のうち一部だけが批准済みの state。

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture requirement")];
const UNRESOLVED: &str = "cannot be statically resolved";

/// 登録済みで未批准の target を持つ fixture。
fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(code(&st), Some(1), "fixture: unratified: {}", show(&st));
    e
}

/// `fde gate` に cwd から `command` の Bash payload を渡す。HOME は隔離する。
fn gate(e: &Engagement, cwd: &Path, command: &str) -> Output {
    let home = TempPlace::new("fde-home-");
    let payload = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": command, "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", &home.path)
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
    child.wait_with_output().expect("wait fde gate")
}

fn hook_output(out: &Output) -> Value {
    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("gate stdout is not JSON ({e}): {}", show(out)));
    v["hookSpecificOutput"].clone()
}

/// `command` が deny されることを確かめ、その理由を返す。
fn deny_reason(e: &Engagement, cwd: &Path, command: &str) -> String {
    let out = gate(e, cwd, command);
    let hook = hook_output(&out);
    assert_eq!(
        hook["permissionDecision"].as_str(),
        Some("deny"),
        "`{command}` must be denied: {}",
        show(&out)
    );
    hook["permissionDecisionReason"]
        .as_str()
        .unwrap_or_else(|| panic!("no deny reason: {}", show(&out)))
        .to_string()
}

/// deny で、理由が「解決できない」ではなく「単独の呼び出しでだけ許される」旨であること。
fn assert_standalone_only_deny(e: &Engagement, cwd: &Path, command: &str) {
    let reason = deny_reason(e, cwd, command);
    assert!(
        !reason.contains(UNRESOLVED),
        "deny reason for `{command}` names the wrong cause: {reason}"
    );
    assert!(
        reason.contains("standalone") || reason.contains("単独"),
        "deny reason for `{command}` must say only the standalone call is allowed: {reason}"
    );
}

/// target の外の一時ディレクトリを cwd にして [`assert_standalone_only_deny`] する。
fn assert_standalone_only_deny_outside(e: &Engagement, command: &str) {
    let outside = TempPlace::new("fde-outside-");
    assert!(
        !outside.path.starts_with(e.root()),
        "fixture: cwd must be outside the target"
    );
    assert_standalone_only_deny(e, &outside.path, command);
}

#[test]
fn chained_fde_version_deny_reason_is_not_unresolved_subcommand() {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(code(&st), Some(1), "fixture: unratified: {}", show(&st));

    let home = TempPlace::new("fde-home-");
    let payload = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": "cd /tmp; fde --version", "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", &home.path)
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

    let v: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("gate stdout is not JSON ({e}): {}", show(&out)));
    let hook = &v["hookSpecificOutput"];
    assert_eq!(
        hook["permissionDecision"].as_str(),
        Some("deny"),
        "chained form stays denied: {}",
        show(&out)
    );
    let reason = hook["permissionDecisionReason"]
        .as_str()
        .unwrap_or_else(|| panic!("no deny reason: {}", show(&out)));
    assert!(
        !reason.contains("cannot be statically resolved"),
        "deny reason names the wrong cause: {reason}"
    );
}

// ---- 回帰 ----

#[test]
fn standalone_fde_version_stays_allowed() {
    let e = unratified();
    let out = gate(&e, e.root(), "fde --version");
    assert_eq!(
        hook_output(&out)["permissionDecision"].as_str(),
        Some("allow"),
        "standalone `fde --version` stays allowed: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "allow exits 0: {}", show(&out));
}

#[test]
fn expansion_subcommand_stays_denied_as_unresolved() {
    let e = unratified();
    let reason = deny_reason(&e, e.root(), "fde $x");
    assert!(
        reason.contains(UNRESOLVED),
        "`fde $x` must stay unresolved: {reason}"
    );
}

#[test]
fn unknown_option_without_verb_stays_denied() {
    let e = unratified();
    deny_reason(&e, e.root(), "fde --foo");
}

// ---- 未批准 target、cwd は target の外 ----

#[test]
fn unratified_outside_cwd_cd_chain_says_standalone_only() {
    assert_standalone_only_deny_outside(&unratified(), "cd /tmp; fde --version");
}

#[test]
fn unratified_outside_cwd_env_prefix_says_standalone_only() {
    assert_standalone_only_deny_outside(&unratified(), "FOO=1 fde --version");
}

#[test]
fn unratified_outside_cwd_redirect_says_standalone_only() {
    assert_standalone_only_deny_outside(&unratified(), "fde --version > f");
}

// ---- target を 1 つも登録していない state ----

#[test]
fn unregistered_cd_chain_says_standalone_only() {
    let e = Engagement::new(REQS);
    assert_standalone_only_deny_outside(&e, "cd /tmp; fde --version");
}

#[test]
fn unregistered_env_prefix_says_standalone_only() {
    let e = Engagement::new(REQS);
    assert_standalone_only_deny_outside(&e, "FOO=1 fde --version");
}

// ---- 全 target が批准済みの state ----

#[test]
fn all_ratified_cd_chain_says_standalone_only() {
    let e = Engagement::ratified(REQS);
    assert_standalone_only_deny_outside(&e, "cd /tmp; fde --version");
}

#[test]
fn all_ratified_env_prefix_says_standalone_only() {
    let e = Engagement::ratified(REQS);
    assert_standalone_only_deny_outside(&e, "FOO=1 fde --version");
}

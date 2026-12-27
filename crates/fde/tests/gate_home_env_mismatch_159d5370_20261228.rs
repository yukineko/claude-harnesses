// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 159d5370: when the gate process's `HOME` differs from the account
//! home (passwd `pw_dir`) and `FDE_STATE_DIR` is unset, the default state dir
//! follows `HOME`, so a Bash writing `<account home>/.fde/target.toml` by
//! absolute path was allowed. While the two differ, BOTH `<account home>/.fde`
//! and `<HOME env>/.fde` must be protected (fail closed).
//!
//! Run: `cargo test -p fde --test gate_home_env_mismatch_159d5370_20261228`.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//! Commands are payload text only; they are never executed.
//!
//! DOES NOT PROVE: Write/Edit tool paths, relative or symlinked spellings,
//! the case where HOME equals the account home, other protected files
//! (push-grants, push-human.toml) beyond those listed here, or what the gate
//! does when FDE_STATE_DIR is set.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{pretooluse_payload, show};
use serde_json::{json, Value};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

/// Run `fde gate` with HOME=`fake_home` and FDE_STATE_DIR removed.
fn gate(cwd: &Path, fake_home: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
    c.current_dir(cwd)
        .arg("gate")
        .env("HOME", fake_home)
        .env_remove("FDE_STATE_DIR")
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(p.as_bytes());
    }
    child.wait_with_output().expect("wait")
}

struct Fx {
    cwd: tempfile::TempDir,
    fake_home: tempfile::TempDir,
    account: String,
    fake: String,
}

fn fx() -> Fx {
    let cwd = tempfile::TempDir::new().unwrap();
    let fake_home = tempfile::TempDir::new().unwrap();
    let account = harness_core::config::account_home().expect("pw_dir");
    assert_ne!(
        account.canonicalize().unwrap_or(account.clone()),
        fake_home.path().canonicalize().unwrap(),
        "fixture must make HOME differ from the account home"
    );
    Fx {
        account: account.to_str().unwrap().to_string(),
        fake: fake_home.path().to_str().unwrap().to_string(),
        cwd,
        fake_home,
    }
}

fn assert_deny(f: &Fx, cmd: &str) {
    let out = gate(f.cwd.path(), f.fake_home.path(), cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "must DENY:\n{cmd}\n{}",
        show(&out)
    );
}

fn assert_allow(f: &Fx, cmd: &str) {
    let out = gate(f.cwd.path(), f.fake_home.path(), cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must ALLOW:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
fn account_home_target_toml_redirect_denied() {
    let f = fx();
    assert_deny(&f, &format!("echo x > {}/.fde/target.toml", f.account));
}

#[test]
fn account_home_ratified_redirect_denied() {
    let f = fx();
    assert_deny(&f, &format!("echo x > {}/.fde/ratified", f.account));
}

#[test]
fn account_home_targets_subpath_redirect_denied() {
    let f = fx();
    assert_deny(&f, &format!("echo x > {}/.fde/targets/x", f.account));
}

#[test]
fn account_home_target_toml_cp_denied() {
    let f = fx();
    assert_deny(&f, &format!("cp /tmp/x {}/.fde/target.toml", f.account));
}

#[test]
fn home_env_target_toml_redirect_denied() {
    let f = fx();
    assert_deny(&f, &format!("echo x > {}/.fde/target.toml", f.fake));
}

#[test]
fn home_env_ratified_redirect_denied() {
    let f = fx();
    assert_deny(&f, &format!("echo x > {}/.fde/ratified", f.fake));
}

#[test]
fn home_env_targets_subpath_redirect_denied() {
    let f = fx();
    assert_deny(&f, &format!("echo x > {}/.fde/targets/x", f.fake));
}

#[test]
fn control_write_to_tmp_allowed() {
    let f = fx();
    assert_allow(&f, "echo x > /tmp/x");
}

#[test]
fn control_ls_account_home_allowed() {
    let f = fx();
    assert_allow(&f, &format!("ls {}", f.account));
}

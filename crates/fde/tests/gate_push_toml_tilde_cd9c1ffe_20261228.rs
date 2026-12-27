#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog cd9c1ffe: `fde gate` denies a Bash command that only READS
//! `~/.fde/push.toml` (tilde spelling, command not shaped as a plain read-only
//! one, e.g. `2>&1` / `|| true`), with "the fde state directory ... is not
//! writable by the model".
//!
//! Written rule (docs/specs/push-grant.md:48-49): "`push.toml` は fde gate の対象外で、
//! **モデルが書ける**（fde-t23、2026-12-14 ユーザー裁定「push.toml を gate の対象から外す」」"
//! and (:56) the one exception is "`<pw_dir>/.fde/push.toml` ちょうど 1 ファイル"; the
//! spec's list of refused spellings (:56-57) names symlink / hardlink / `..` / cwd-relative
//! / symlinked `.fde` / protected-path sources, NOT the tilde spelling of the very same
//! file. The absolute spelling is already allowed (controls below); only `~` is denied.
//!
//! Home: the gate resolves `<pw_dir>/.fde` from the passwd database (getpwuid). The
//! `unshare -rm` fake-passwd trick of t23_r1 is Linux-only, so these tests use the real
//! account home but ONLY as gate payload text: nothing is executed or written there.
//! FDE_STATE_DIR is unset so the default state dir is `<home>/.fde` (the tilde case needs it).
//! Written by a test author who did not write the implementation.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> (String, String) {
    let scratch = TempPlace::new("cd9c1ffe-scratch-");
    let payload = pretooluse_payload(
        &scratch.path,
        "Bash",
        json!({"command": command, "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .arg("gate")
        .current_dir(&scratch.path)
        .env_remove("FDE_STATE_DIR")
        .env_remove(SESSION_ID_VAR)
        .env_remove("HARNESS_SANDBOX_HOME")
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
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let v: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string();
    (d, stdout)
}

fn home() -> String {
    harness_core::config::account_home()
        .expect("account home")
        .display()
        .to_string()
}

fn assert_allow(cmd: &str) {
    let (d, out) = gate(cmd);
    assert_eq!(d, "allow", "must be allowed: `{cmd}`\n{out}");
}
fn assert_deny(cmd: &str) {
    let (d, out) = gate(cmd);
    assert_ne!(d, "allow", "control: must stay denied: `{cmd}`\n{out}");
}

#[test]
#[ignore = "RED(dbff045b): 0.1.482 tilde exception reverted (ln -sfn . ~/.fde/push.toml hole); re-fix safely"]
fn tilde_push_toml_read_with_stderr_redirect_is_allowed() {
    assert_allow("cat ~/.fde/push.toml 2>&1");
}

#[test]
#[ignore = "RED(dbff045b): see above"]
fn tilde_push_toml_read_with_or_true_is_allowed() {
    assert_allow("cat ~/.fde/push.toml || true");
}

#[test]
#[ignore = "RED(dbff045b): see above"]
fn tilde_push_toml_write_is_allowed() {
    assert_allow("echo 'remotes = []' > ~/.fde/push.toml");
}

// ---- controls: already pass, must keep passing ----

#[test]
fn control_absolute_push_toml_read_and_write_allowed() {
    let h = home();
    assert_allow(&format!("cat {h}/.fde/push.toml 2>&1"));
    assert_allow(&format!("cat {h}/.fde/push.toml || true"));
    assert_allow(&format!("echo x > {h}/.fde/push.toml"));
}

#[test]
fn control_other_state_files_stay_denied() {
    let h = home();
    assert_deny("echo x > ~/.fde/target.toml");
    assert_deny(&format!("echo x > {h}/.fde/target.toml"));
    assert_deny("echo x > ~/.fde/push-human.toml");
    assert_deny("cat ~/.fde/target.toml || true");
    // one command touching push.toml AND a protected file stays denied
    assert_deny("cp ~/.fde/target.toml ~/.fde/push.toml");
}

#[test]
fn control_non_delegated_push_grant_stays_denied() {
    assert_deny("fde push-grant");
    assert_deny("fde push-grant --delegated");
    assert_deny("FDE_STATE_DIR=/tmp/s fde push-grant --delegated --verdict /tmp/v u r s");
}

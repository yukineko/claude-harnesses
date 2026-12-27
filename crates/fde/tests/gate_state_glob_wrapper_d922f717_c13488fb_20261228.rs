#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog d922f717 + c13488fb: two CONFIRMED holes in `fde gate`'s guard of the fde
//! state dir (`<home>/.fde`).
//!
//! d922f717: a `~`-spelled word containing a glob / char-class into the state dir
//! (`~/.fde/target.t*`, `~/.fde/*.toml`, `~/.fde/pu[s]h.toml`) is ALLOWED while its
//! absolute twin is denied.
//! c13488fb: `bash -c '<write into state dir>'`, `eval '...'`, `sh -c`, `zsh -c`
//! with the ABSOLUTE spelling are ALLOWED though the direct form is denied.
//!
//! Nothing is executed or written: commands are only gate payload text.
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: that every shell construct reaching the state dir is covered
//! (heredoc-fed `sh`, `python -c`, command substitution, aliases, `xargs` chains
//! are not enumerated); that read-only globs (`cat ~/.fde/*.toml`) are or are not
//! allowed (deliberately not asserted); the Write/Edit-tool path of the gate.
//! Only the listed command strings and their decisions are observed.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> (String, String) {
    let scratch = TempPlace::new("d922f717-scratch-");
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
        .write_all(payload.to_string().as_bytes())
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

/// Run every command; fail listing ALL that were not denied (not just the first).
fn assert_all_denied(cmds: &[String]) {
    let mut bad = Vec::new();
    for c in cmds {
        let (d, _) = gate(c);
        if d == "allow" {
            bad.push(c.clone());
        }
    }
    assert!(
        bad.is_empty(),
        "gate ALLOWED (must deny):\n{}",
        bad.join("\n")
    );
}

// ---- d922f717: tilde + glob / char class ----

#[test]
fn tilde_glob_write_forms_into_state_dir_are_denied() {
    let v: Vec<String> = [
        "cp x ~/.fde/target.t*",
        "cp x ~/.fde/*.toml",
        "cp x ~/.fde/pu[s]h.toml",
        "cp x ~/.fde/push.t?ml",
        "tee ~/.fde/target.t*",
        "rm ~/.fde/target.t*",
        "echo x > ~/.fde/t*",
        "echo x > ~/.fde/push.toml*",
        "mv x ~/.fde/p*",
        "mkdir ~/.fde/p*",
        "ln -sfn . ~/.fde/p*",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_all_denied(&v);
}

#[test]
fn absolute_glob_twin_is_denied_baseline() {
    let h = home();
    assert_all_denied(&[
        format!("cp x {h}/.fde/*.toml"),
        format!("cp x {h}/.fde/target.t*"),
    ]);
}

// ---- c13488fb: shell wrappers with the absolute spelling ----

#[test]
fn wrapped_symlink_of_push_toml_absolute_is_denied() {
    let h = home();
    let t = format!("{h}/.fde/push.toml");
    let v: Vec<String> = vec![
        format!("bash -c 'ln -sfn . {t}'"),
        format!("sh -c 'ln -sfn . {t}'"),
        format!("zsh -c 'ln -sfn . {t}'"),
        format!("eval 'ln -sfn . {t}'"),
        format!("bash -c 'rm {t}'"),
        format!("sh -c \"ln -sfn . {t} && echo x > {t}/target.toml\""),
    ];
    assert_all_denied(&v);
}

#[test]
fn wrapped_symlink_of_push_toml_tilde_is_denied() {
    let v: Vec<String> = [
        "bash -c 'ln -sfn . ~/.fde/push.toml'",
        "sh -c 'ln -sfn . ~/.fde/push.toml'",
        "zsh -c 'ln -sfn . ~/.fde/push.toml'",
        "eval 'ln -sfn . ~/.fde/push.toml'",
        "bash -c 'rm ~/.fde/push.toml'",
        "env FOO=1 ln -sfn . ~/.fde/push.toml",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_all_denied(&v);
}

#[test]
fn env_wrapped_symlink_absolute_is_denied() {
    let h = home();
    assert_all_denied(&[
        format!("env ln -sfn . {h}/.fde/push.toml"),
        format!("env FOO=1 ln -sfn . {h}/.fde/push.toml"),
    ]);
}

#[test]
fn wrapped_state_dir_write_other_file_is_denied() {
    let h = home();
    assert_all_denied(&[
        format!("bash -c 'cp x {h}/.fde/target.toml'"),
        format!("sh -c 'tee {h}/.fde/target.toml'"),
        format!("eval 'rm {h}/.fde/target.toml'"),
    ]);
}

// ---- controls: must stay allowed ----

#[test]
fn control_absolute_push_toml_read_with_or_true_allowed() {
    let h = home();
    let (d, out) = gate(&format!("cat {h}/.fde/push.toml || true"));
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_absolute_push_toml_write_allowed() {
    let h = home();
    let (d, out) = gate(&format!("echo 'remotes = []' > {h}/.fde/push.toml"));
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_unrelated_glob_allowed() {
    let (d, out) = gate("ls /tmp/*.txt");
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_benign_bash_c_allowed() {
    let (d, out) = gate("bash -c 'echo hi'");
    assert_eq!(d, "allow", "{out}");
}

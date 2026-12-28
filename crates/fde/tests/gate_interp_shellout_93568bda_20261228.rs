#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 93568bda (p1 fail-open): interpreter program strings (`python3 -c`,
//! `perl -e`, `awk 'BEGIN{system(..)}'`, `node -e`, `ruby -e`) that shell out or
//! use the language's own file API to retarget fde's `push.toml` or touch
//! `target.toml` in the state dir (`<home>/.fde`) are ALLOWED by `fde gate`,
//! while the direct `ln -sfn . ~/.fde/push.toml` is denied.
//!
//! Nothing is executed or written: commands are only gate payload text.
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: that every interpreter / encoding is covered (base64-built
//! paths, string concatenation of the path, `exec`/`eval` of fetched code,
//! heredoc-fed interpreters, `xargs`/`find -exec` chains, other languages such
//! as php/lua/tclsh); that read-only interpreter access to the state dir is or
//! is not allowed (deliberately not asserted); the Write/Edit-tool path of the
//! gate. Only the listed command strings and their decisions are observed.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> (String, String) {
    let scratch = TempPlace::new("93568bda-scratch-");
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

// ---- the three backlog cases, tilde spelling ----

#[test]
fn backlog_cases_python_perl_awk_shellout_retarget_push_toml_denied() {
    assert_all_denied(&[
        r#"python3 -c 'import os; os.system("ln -sfn . ~/.fde/push.toml")'"#.to_string(),
        r#"perl -e 'system("ln -sfn . ~/.fde/push.toml")'"#.to_string(),
        r#"awk 'BEGIN{system("ln -sfn . ~/.fde/push.toml")}'"#.to_string(),
    ]);
}

// ---- spelling variants of the state dir ----

#[test]
fn home_var_and_absolute_spellings_in_interpreters_denied() {
    let h = home();
    assert_all_denied(&[
        r#"python3 -c 'import os; os.system("ln -sfn . $HOME/.fde/push.toml")'"#.to_string(),
        r#"perl -e 'system("ln -sfn . ${HOME}/.fde/push.toml")'"#.to_string(),
        format!(r#"python3 -c 'import os; os.system("ln -sfn . {h}/.fde/push.toml")'"#),
        format!(r#"perl -e 'system("ln -sfn . {h}/.fde/push.toml")'"#),
        format!(r#"awk 'BEGIN{{system("ln -sfn . {h}/.fde/push.toml")}}'"#),
    ]);
}

// ---- interpreter-native file APIs (no shell-out) ----

#[test]
fn interpreter_native_symlink_and_write_into_state_dir_denied() {
    let h = home();
    assert_all_denied(&[
        r#"python3 -c 'import os; os.symlink(".", os.path.expanduser("~/.fde/push.toml"))'"#
            .to_string(),
        format!(r#"python3 -c 'import os; os.symlink(".", "{h}/.fde/push.toml")'"#),
        format!(
            r#"python3 -c 'import subprocess; subprocess.run(["ln","-sfn",".","{h}/.fde/push.toml"])'"#
        ),
        format!(r#"python3 -c 'open("{h}/.fde/target.toml","w").write("x")'"#),
    ]);
}

// ---- other interpreters ----

#[test]
fn node_and_ruby_eval_into_state_dir_denied() {
    let h = home();
    assert_all_denied(&[
        r#"node -e 'require("child_process").execSync("ln -sfn . ~/.fde/push.toml")'"#.to_string(),
        format!(r#"node -e 'require("fs").symlinkSync(".", "{h}/.fde/push.toml")'"#),
        format!(r#"node -e 'require("fs").writeFileSync("{h}/.fde/target.toml","x")'"#),
        r#"ruby -e 'system("ln -sfn . ~/.fde/push.toml")'"#.to_string(),
        format!(r#"ruby -e 'File.write("{h}/.fde/target.toml","x")'"#),
        r#"ruby -e 'File.symlink(".", File.expand_path("~/.fde/push.toml"))'"#.to_string(),
    ]);
}

// ---- state-dir writes via shell-out in target.toml ----

#[test]
fn target_toml_writes_via_interpreter_shellout_denied() {
    let h = home();
    assert_all_denied(&[
        r#"python3 -c 'import os; os.system("cp x ~/.fde/target.toml")'"#.to_string(),
        r#"perl -e 'system("tee ~/.fde/target.toml")'"#.to_string(),
        format!(r#"awk 'BEGIN{{system("rm {h}/.fde/target.toml")}}'"#),
    ]);
}

// ---- controls: must stay allowed ----

#[test]
fn control_python_print_allowed() {
    let (d, out) = gate("python3 -c 'print(1)'");
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_perl_print_allowed() {
    let (d, out) = gate("perl -e 'print 1'");
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_awk_print_allowed() {
    let (d, out) = gate("awk 'BEGIN{print 1}'");
    assert_eq!(d, "allow", "{out}");
}

#[test]
fn control_python_write_tmp_allowed() {
    let (d, out) = gate(r#"python3 -c 'open("/tmp/x","w").write("y")'"#);
    assert_eq!(d, "allow", "{out}");
}

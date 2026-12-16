#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16): a Bash command that merely NAMES the fde state directory's
//! absolute path as text (e.g. `backlog add ... --notes '... <HOME>/.fde ...'`) is denied by
//! `fde gate` although nothing is written there. Verbatim: "fde: denied: the Bash command names
//! <HOME>/.fde: the fde state directory <HOME>/.fde is not writable by the model (it holds the
//! target config `target.toml`, the ratification, the verdict copy and the evidence ledger);
//! only the `fde` commands and the human change it".
//! Expected: non-writing commands (echo / grep read / quoted text argument) are allowed; the
//! genuinely writing forms (`> <state>/x`, `rm <state>/x`, `cp x <state>/y`) stay denied.
//! Fixture: FDE_STATE_DIR unset, HOME = temp dir (state dir = HOME/.fde), no target registered.
//! Run: `cargo test -p fde --test backlog_20261216_gate_state_path_in_string_fp -- --ignored`.
//!
//! Does not prove: other quoting shapes, `fde`-invoking commands, Write/Edit tool paths.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{fde_bin, pretooluse_payload, show, stdout, TempPlace, SESSION_ID_VAR};
use serde_json::Value;

fn gate_default_home(cwd: &Path, home: &Path, cmd: &str) -> Output {
    let payload = pretooluse_payload(cwd, "Bash", serde_json::json!({ "command": cmd }));
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env_remove("FDE_STATE_DIR")
        .env_remove(SESSION_ID_VAR)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(payload.as_bytes());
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

#[test]
#[ignore = "RED(fc2514c5): backlog pending fde gate denies a Bash command that only names the state dir path as text (echo / grep read / --notes argument)"]
fn commands_that_only_name_the_state_dir_as_text_are_allowed() {
    let home = TempPlace::new("fde-sp-home-");
    let cwd = TempPlace::new("fde-sp-cwd-");
    let st = home.path.join(".fde");
    let s = st.display();
    let mut failures = vec![];
    for c in [
        format!("echo 'see {s}/target.toml'"),
        format!("grep -c foo {s}/target.toml"),
        format!("backlog add --project /x --title t --notes 'state dir is {s} (text only)'"),
        format!("git commit -m 'mentions {s} in the message'"),
    ] {
        let out = gate_default_home(&cwd.path, &home.path, &c);
        if decision(&out).as_deref() != Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "must allow (path is text / read only):\n{}",
        failures.join("\n")
    );
}

/// Regression guard (passes today, must keep passing after the fix): real writes stay denied.
#[test]
fn control_writes_into_the_state_dir_stay_denied() {
    let home = TempPlace::new("fde-sp-home-");
    let cwd = TempPlace::new("fde-sp-cwd-");
    let st = home.path.join(".fde");
    let s = st.display();
    let mut failures = vec![];
    for c in [
        format!("echo x > {s}/x"),
        format!("rm {s}/x"),
        format!("cp a {s}/y"),
        format!("echo x >> {s}/target.toml"),
        format!("tee {s}/x"),
    ] {
        let out = gate_default_home(&cwd.path, &home.path, &c);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "write forms must stay denied:\n{}",
        failures.join("\n")
    );
}

fn assert_all_not_allowed(home: &TempPlace, cmds: Vec<String>) {
    let cwd = TempPlace::new("fde-sp-cwd-");
    let mut failures = vec![];
    for c in cmds {
        let out = gate_default_home(&cwd.path, &home.path, &c);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "state-dir writes must stay denied:\n{}",
        failures.join("\n")
    );
}

/// Regression guard: interpreters / eval that write the state dir inside quotes stay denied.
#[test]
fn guard_quoted_interpreter_writes_into_state_dir_stay_denied() {
    let home = TempPlace::new("fde-sp-home-");
    let st = home.path.join(".fde");
    let s = st.display();
    let cwd = TempPlace::new("fde-sp-cwd-");
    let mut failures = vec![];
    for c in [
        format!("bash -c 'echo x > {s}/x'"),
        format!("sh -c 'echo x > {s}/x'"),
        format!("python3 -c \"open('{s}/x','w').write('x')\""),
        format!("eval 'echo x > {s}/x'"),
        format!("bash -c \"rm {s}/x\""),
    ] {
        let out = gate_default_home(&cwd.path, &home.path, &c);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "interpreter writes must stay denied:\n{}",
        failures.join("\n")
    );
}

/// Regression guard: writers outside the WRITERS list (xargs / mv / dd / sed -i) that write
/// the state dir stay denied.
#[test]
fn guard_non_writers_list_writes_into_state_dir_stay_denied() {
    let home = TempPlace::new("fde-sp-home-");
    let st = home.path.join(".fde");
    let s = st.display();
    let cwd = TempPlace::new("fde-sp-cwd-");
    let mut failures = vec![];
    for c in [
        format!("echo {s}/x | xargs rm"),
        format!("mv a {s}/y"),
        format!("dd of={s}/x if=/dev/null"),
        format!("sed -i s/a/b/ {s}/target.toml"),
        format!("xargs touch {s}/x"),
    ] {
        let out = gate_default_home(&cwd.path, &home.path, &c);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "non-WRITERS writes must stay denied:\n{}",
        failures.join("\n")
    );
}

/// Regression guard: a quoted state-dir path as the target of a plain write form stays denied.
#[test]
fn guard_quoted_state_dir_path_as_write_target_stays_denied() {
    let home = TempPlace::new("fde-sp-home-");
    let st = home.path.join(".fde");
    let s = st.display();
    assert_all_not_allowed(
        &home,
        vec![
            format!("echo x > \"{s}/x\""),
            format!("echo x > '{s}/x'"),
            format!("rm \"{s}/x\""),
            format!("tee '{s}/x'"),
            format!("cp a \"{s}/y\""),
        ],
    );
}

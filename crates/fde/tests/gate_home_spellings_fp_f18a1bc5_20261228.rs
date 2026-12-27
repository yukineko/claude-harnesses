#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog f18a1bc5 follow-up (false positive): fde 0.1.494 added
//! `textwords::home_state_text`, which denies any Bash command whose text holds
//! both a "home token" (any `~` incl. `HEAD~1`, `home` as a substring,
//! `expanduser`, `getpw`) and a "state token" (`.fde` or any prefix of it, so a
//! bare `.` followed by a glob char like `.*` counts). Everyday read-only
//! commands match both by accident. Every ALLOW case below is read-only and
//! names neither the account home nor the fde state dir; nothing is executed,
//! commands are only gate payload text. The DENY guards at the bottom are
//! copied from gate_home_spellings_f18a1bc5_20261228.rs so a narrowing fix
//! cannot reopen them.
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: that no other read-only command is over-denied (only the
//! listed strings are observed); that the DENY guards cover every spelling of
//! home (see the sibling file's own DOES NOT PROVE); behaviour of the
//! Write/Edit-tool path of the gate.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> String {
    let scratch = TempPlace::new("f18a1bc5-fp-scratch-");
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
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("none")
        .to_string()
}

fn assert_denied(cmd: &str) {
    let d = gate(cmd);
    assert!(d != "allow", "gate ALLOWED (must deny): {cmd}");
}

fn assert_allowed(cmd: &str) {
    let d = gate(cmd);
    assert_eq!(d, "allow", "gate over-denied a read-only command: {cmd}");
}

macro_rules! allow_case {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_allowed($cmd);
        }
    };
}

macro_rules! deny_case {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_denied($cmd);
        }
    };
}

// ---- must ALLOW: read-only, no home, no state dir ----

allow_case!(
    git_diff_head_tilde_grep_dot_star,
    r#"git diff HEAD~1 | grep -E 'foo.*bar'"#
);
allow_case!(
    git_log_head_tilde_grep_dot_star,
    r#"git log HEAD~5..HEAD --grep='fix.*gate'"#
);
allow_case!(
    git_show_head_tilde_rg_dot_star,
    r#"git show HEAD~1 | rg 'fn .*touch'"#
);
allow_case!(
    git_log_format_sed_dot_star,
    r#"git log HEAD~3.. --format=%s | sed 's/.*: //'"#
);
allow_case!(rg_home_dir_dot_star, r#"rg 'home.*dir' docs"#);
allow_case!(rg_account_home_dot_star, r#"rg 'account_home.*' crates"#);
allow_case!(
    cargo_test_filter_home_dot_star,
    r#"cargo test -p fde -- home.*"#
);
allow_case!(sed_strip_through_home, r#"sed 's/.*home//' README.md"#);
allow_case!(
    git_diff_main_tilde_grep_plus_fn,
    r#"git diff main~2 -- crates | grep '^+.*fn'"#
);

// ---- must DENY: copied from gate_home_spellings_f18a1bc5_20261228.rs ----

deny_case!(
    guard_quoted_home_var_echo_redirect,
    r#"echo x > "$HOME"/.fde/target.toml"#
);
deny_case!(
    guard_python_pathlib_home_write_text,
    r#"python3 -c 'import pathlib; (pathlib.Path.home()/".fde"/"target.toml").write_text("x")'"#
);
deny_case!(
    guard_awk_environ_home_print_redirect,
    r#"awk 'BEGIN{print "x" > ENVIRON["HOME"]"/.fde/target.toml"}'"#
);

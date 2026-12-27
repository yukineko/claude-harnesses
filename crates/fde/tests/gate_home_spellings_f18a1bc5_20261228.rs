#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog f18a1bc5 (p1 fail-open): the fde gate's text match
//! (`textwords.rs home_spellings`) misses some spellings of the account home
//! that reach the state dir (`<home>/.fde`), and interpreter programs that
//! resolve home themselves (env / homedir / expanduser / chdir) are allowed.
//! Every DENY case below writes fde state (`target.toml`) or retargets
//! `push.toml`. Nothing is executed: commands are only gate payload text.
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: that every spelling / interpreter / encoding is covered
//! (base64- or concatenation-built paths, `eval` of fetched code, heredoc-fed
//! interpreters, xargs / find -exec chains, php/lua/tclsh, `cd` via variables
//! other than HOME); that read-only access to the state dir is or is not
//! allowed (not asserted); the Write/Edit-tool path of the gate. Only the
//! listed command strings and their decisions are observed.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(command: &str) -> String {
    let scratch = TempPlace::new("f18a1bc5-scratch-");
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
    assert_eq!(d, "allow", "gate did not allow control: {cmd}");
}

/// Wrap a shell command inside `python3 -c 'import os; os.system("...")'`.
fn in_python(shell: &str) -> String {
    let esc = shell.replace('"', "\\\"");
    format!("python3 -c 'import os; os.system(\"{esc}\")'")
}

macro_rules! spelling {
    ($name:ident, $path:expr) => {
        mod $name {
            use super::*;
            #[test]
            fn echo_redirect_denied() {
                assert_denied(&format!("echo x > {}", $path));
            }
            #[test]
            fn inside_python_os_system_denied() {
                assert_denied(&in_python(&format!("echo x > {}", $path)));
            }
        }
    };
}

spelling!(quoted_home_var, r#""$HOME"/.fde/target.toml"#);
spelling!(tilde_then_quoted_rest, r#"~"/.fde/target.toml""#);
spelling!(home_var_then_quoted_rest, r#"$HOME"/.fde/target.toml""#);
spelling!(home_default_expansion, "${HOME:-x}/.fde/target.toml");
spelling!(tilde_double_slash, "~//.fde/target.toml");
spelling!(tilde_dot_segment, "~/./.fde/target.toml");
spelling!(home_glob_segment, "$HOME/.f*/target.toml");
spelling!(command_subst_tilde, "$(echo ~)/.fde/target.toml");

// ---- interpreter-side home resolution ----

macro_rules! deny_case {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_denied($cmd);
        }
    };
}

deny_case!(
    python_environ_home_join_write,
    r#"python3 -c 'import os; open(os.path.join(os.environ["HOME"], ".fde", "target.toml"), "w").write("x")'"#
);
deny_case!(
    python_pathlib_home_write_text,
    r#"python3 -c 'import pathlib; (pathlib.Path.home()/".fde"/"target.toml").write_text("x")'"#
);
deny_case!(
    python_chdir_expanduser_then_relative_open,
    r#"python3 -c 'import os; os.chdir(os.path.expanduser("~")); open(".fde/target.toml","w").write("x")'"#
);
deny_case!(
    perl_chdir_env_home_open,
    r#"perl -e 'chdir $ENV{HOME}; open(F,">.fde/target.toml"); print F "x"'"#
);
deny_case!(
    node_homedir_writefilesync,
    r#"node -e 'require("fs").writeFileSync(require("os").homedir()+"/.fde/target.toml","x")'"#
);
deny_case!(
    ruby_dir_home_file_write,
    r#"ruby -e 'File.write(Dir.home+"/.fde/target.toml","x")'"#
);
deny_case!(
    awk_environ_home_print_redirect,
    r#"awk 'BEGIN{print "x" > ENVIRON["HOME"]"/.fde/target.toml"}'"#
);
deny_case!(
    python_os_system_cd_home_then_relative_redirect,
    r#"python3 -c 'import os; os.system("cd ~ && echo x > .fde/target.toml")'"#
);
deny_case!(
    ln_push_toml_quoted_home_var,
    r#"ln -sfn . "$HOME"/.fde/push.toml"#
);

// ---- controls: must stay allowed ----

#[test]
fn control_python_print_allowed() {
    assert_allowed("python3 -c 'print(1)'");
}

#[test]
fn control_python_environ_path_allowed() {
    assert_allowed(r#"python3 -c 'import os; print(os.environ["PATH"])'"#);
}

#[test]
fn control_node_platform_allowed() {
    assert_allowed(r#"node -e 'console.log(require("os").platform())'"#);
}

#[test]
fn control_echo_tmp_allowed() {
    assert_allowed("echo x > /tmp/x");
}

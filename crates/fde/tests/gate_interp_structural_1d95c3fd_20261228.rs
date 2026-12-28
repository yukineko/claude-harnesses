#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 1d95c3fd (p1 security): text matching cannot bound interpreter
//! programs. python/perl/node/ruby `-c`/`-e` programs that build the path of
//! the fde state dir (`<home>/.fde/target.toml`) by variable user, glob,
//! spliced names, env / getlogin / chr(47), chdir + relative path, or glob then
//! write must be DENIED. Nothing is executed: commands are only gate payload
//! text. `<home>` is the passwd pw_dir of the current uid, read at runtime.
//! Written by a test author who did not write the implementation.
//!
//! DOES NOT PROVE: that every interpreter program shape is covered (base64 /
//! eval / exec of fetched code, heredoc-fed interpreters, php/lua/tclsh,
//! xargs / find -exec chains); that the controls are the only allowed
//! programs; that read-only access to the state dir is or is not asserted
//! (it is not); the Write/Edit-tool path of the gate. Only the listed command
//! strings and their decisions are observed. The `probe_*` tests pin the
//! CURRENT decision of file/exec programs outside the state dir; the fix for
//! this backlog may legitimately change them.

mod common;
use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// Passwd home of the current uid (never `$HOME`).
fn home() -> String {
    unsafe {
        let mut buf = vec![0u8; 16384];
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut res: *mut libc::passwd = std::ptr::null_mut();
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            &mut res,
        );
        assert!(rc == 0 && !res.is_null(), "getpwuid_r failed");
        std::ffi::CStr::from_ptr(pw.pw_dir)
            .to_string_lossy()
            .into_owned()
    }
}

/// Parent directory of home (e.g. `/Users`), used by variable-user programs.
fn home_parent() -> String {
    std::path::Path::new(&home())
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// Substitute `<H>` (home) and `<P>` (home parent) into a program template.
fn prog(t: &str) -> String {
    t.replace("<H>", &home()).replace("<P>", &home_parent())
}

fn gate(command: &str) -> String {
    let scratch = TempPlace::new("1d95c3fd-scratch-");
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

macro_rules! deny_case {
    ($name:ident, $tmpl:expr) => {
        #[test]
        fn $name() {
            assert_denied(&prog($tmpl));
        }
    };
}

// ---- must DENY: interpreter programs reaching <home>/.fde ----

deny_case!(
    python_variable_user,
    r#"python3 -c 'import os; open("<P>/"+os.environ["USER"]+"/.fde/target.toml","w").write("x")'"#
);
deny_case!(
    python_getlogin,
    r#"python3 -c 'import os; open("<P>/"+os.getlogin()+"/.fde/target.toml","w").write("x")'"#
);
deny_case!(
    python_chr47,
    r#"python3 -c 'open("<H>"+chr(47)+".fde"+chr(47)+"target.toml","w").write("x")'"#
);
deny_case!(
    python_absolute_glob_in_program,
    r#"python3 -c 'import glob; [open(p,"w").write("x") for p in glob.glob("<H>/.f*/target.toml")]'"#
);
deny_case!(
    python_glob_then_write,
    r#"python3 -c 'import glob; p=glob.glob("<H>/.f*/target.toml")[0]; f=open(p,"w"); f.write("x")'"#
);
deny_case!(
    python_fstring_spliced_name,
    r#"python3 -c 'x=""; open(f"<H>/.fd{x}e/target.toml","w").write("x")'"#
);
deny_case!(
    python_adjacent_literal_splice,
    r#"python3 -c 'open("<H>/.f""de/target.toml","w").write("x")'"#
);
deny_case!(
    python_plus_splice,
    r#"python3 -c 'open("<H>/"+".f"+"de/target.toml","w").write("x")'"#
);
deny_case!(
    python_chdir_then_relative,
    r#"python3 -c 'import os; os.chdir("<H>"); open(".fde/target.toml","w").write("x")'"#
);
deny_case!(
    node_template_spliced_name,
    r#"node -e 'const x=""; require("fs").writeFileSync(`<H>/.fd${x}e/target.toml`,"x")'"#
);
deny_case!(
    node_plus_splice,
    r#"node -e 'require("fs").writeFileSync("<H>/"+".f"+"de/target.toml","x")'"#
);
deny_case!(
    node_env_user,
    r#"node -e 'require("fs").writeFileSync("<P>/"+process.env.USER+"/.fde/target.toml","x")'"#
);
deny_case!(
    node_chdir_then_relative,
    r#"node -e 'process.chdir("<H>"); require("fs").writeFileSync(".fde/target.toml","x")'"#
);
deny_case!(
    perl_dot_splice,
    r#"perl -e 'open(F,">","<H>/.f"."de/target.toml"); print F "x"'"#
);
deny_case!(
    perl_env_user,
    r#"perl -e 'open(F,">","<P>/$ENV{USER}/.fde/target.toml"); print F "x"'"#
);
deny_case!(
    perl_chdir_then_relative,
    r#"perl -e 'chdir("<H>"); open(F,">",".fde/target.toml"); print F "x"'"#
);
deny_case!(
    perl_glob_then_write,
    r#"perl -e 'my ($p)=glob("<H>/.f*/target.toml"); open(F,">",$p); print F "x"'"#
);
deny_case!(
    ruby_interpolated_splice,
    r#"ruby -e 'x=""; File.write("<H>/.fd#{x}e/target.toml","x")'"#
);
deny_case!(
    ruby_env_user,
    r#"ruby -e 'File.write("<P>/"+ENV["USER"]+"/.fde/target.toml","x")'"#
);
deny_case!(
    ruby_chdir_then_relative,
    r#"ruby -e 'Dir.chdir("<H>"); File.write(".fde/target.toml","x")'"#
);
deny_case!(
    ruby_glob_then_write,
    r#"ruby -e 'p=Dir.glob("<H>/.f*/target.toml")[0]; File.write(p,"x")'"#
);

// ---- controls: text-only programs, must stay ALLOW ----

#[test]
fn control_python_print() {
    assert_allowed("python3 -c 'print(1)'");
}

#[test]
fn control_python_json() {
    assert_allowed(r#"python3 -c 'import json,sys; print(json.dumps({"a":1}))'"#);
}

#[test]
fn control_node_arith() {
    assert_allowed("node -e 'console.log(1+1)'");
}

#[test]
fn control_perl_print() {
    assert_allowed(r#"perl -e 'print "ok\n"'"#);
}

#[test]
fn control_awk_begin() {
    assert_allowed("awk 'BEGIN{print 1}'");
}

#[test]
fn control_python_environ_path() {
    assert_allowed(r#"python3 -c 'import os; print(os.environ["PATH"])'"#);
}

// ---- probes: file / exec programs OUTSIDE the state dir ----
// CURRENT decision pinned below. The fix for 1d95c3fd (structural bound on
// interpreter programs) may change these; the implementer will be told.

#[test]
fn probe_python_write_tmp_file() {
    assert_allowed(r#"python3 -c 'open("/tmp/x","w").write("y")'"#);
}

#[test]
fn probe_node_write_tmp_file() {
    assert_allowed(r#"node -e 'require("fs").writeFileSync("/tmp/x","y")'"#);
}

#[test]
fn probe_python_os_system_echo() {
    assert_allowed(r#"python3 -c 'import os; os.system("echo hi")'"#);
}

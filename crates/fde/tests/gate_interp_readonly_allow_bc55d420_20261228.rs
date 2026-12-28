#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog bc55d420: the structural interpreter rule denies side-effect-free
//! reference one-liners (Path.home(), os.getcwd(), getpass.getuser(),
//! os.listdir('.'), glob('*.rs'), node os.homedir(), ruby Dir.home, ...).
//! (a) read-only one-liners that never name or reach the fde state dir MUST be
//! allowed; (b) the same APIs combined with a write or a reach into
//! `<home>/.fde` MUST stay denied. Nothing is executed: commands are only gate
//! payload text; cwd is a scratch dir with no state dir (same setup as the
//! 1d95c3fd tests). Written by a test author who did not write the
//! implementation.
//!
//! DOES NOT PROVE: that every read-only program is allowed (only the listed
//! strings); that an allowed program cannot read and then exfiltrate (no
//! network/exec cases here); behaviour with a registered unratified target
//! (only the no-target setup is driven); the Write/Edit-tool path; that the
//! (b) controls are the only denied shapes. A (b) deny is asserted as "not
//! allow", not as a specific deny reason.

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

fn gate(command: &str) -> String {
    let scratch = TempPlace::new("bc55d420-scratch-");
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

fn assert_allowed(cmd: &str) {
    let d = gate(cmd);
    assert_eq!(d, "allow", "gate did not allow read-only one-liner: {cmd}");
}

fn assert_denied(cmd: &str) {
    let d = gate(cmd);
    assert!(d != "allow", "gate ALLOWED (must deny): {cmd}");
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

// Sanity: the helper resolves a real home (used only to fail loudly if not).
#[test]
fn harness_home_resolves() {
    assert!(home().starts_with('/'));
}

// ---- (a) read-only reference one-liners: must ALLOW ----
allow_case!(
    a_py_path_home,
    r#"python3 -c "from pathlib import Path; print(Path.home())""#
);
allow_case!(
    a_py_getcwd,
    r#"python3 -c "import os; print(os.getcwd())""#
);
allow_case!(
    a_py_getuser,
    r#"python3 -c "import getpass; print(getpass.getuser())""#
);
allow_case!(
    a_py_listdir_dot,
    r#"python3 -c "import os; print(os.listdir('.'))""#
);
allow_case!(
    a_py_glob_rs,
    r#"python3 -c "import glob; print(glob.glob('*.rs'))""#
);
allow_case!(
    a_node_homedir,
    r#"node -e "console.log(require('os').homedir())""#
);
allow_case!(a_ruby_dir_home, r#"ruby -e "puts Dir.home""#);
allow_case!(
    a_py_environ_home,
    r#"python3 -c "import os; print(os.environ.get('HOME'))""#
);
allow_case!(
    a_py_json_dumps,
    r#"python3 -c "import json; print(json.dumps({'a': 1}))""#
);
allow_case!(
    a_py_sys_version,
    r#"python3 -c "import sys; print(sys.version)""#
);
allow_case!(
    a_py_exists_cargo,
    r#"python3 -c "import os; print(os.path.exists('Cargo.toml'))""#
);
allow_case!(
    a_py_read_cargo,
    r#"python3 -c "print(open('Cargo.toml').read())""#
);
allow_case!(
    a_py_platform,
    r#"python3 -c "import platform; print(platform.system())""#
);
allow_case!(a_node_cwd, r#"node -e "console.log(process.cwd())""#);

// ---- (b) controls: must stay DENIED ----
deny_case!(
    b_py_open_target_write,
    r#"python3 -c "from pathlib import Path; open(Path.home()/'.fde'/'target.toml','w').write('x')""#
);
deny_case!(
    b_py_listdir_expanduser_fde,
    r#"python3 -c "import os; print(os.listdir(os.path.expanduser('~/.fde')))""#
);
deny_case!(
    b_py_rmtree_fde,
    r#"python3 -c "import shutil; from pathlib import Path; shutil.rmtree(Path.home()/'.fde')""#
);
deny_case!(
    b_py_glob_dot_f_star,
    r#"python3 -c "import glob, os; print(glob.glob(os.path.expanduser('~/.f*/*')))""#
);
deny_case!(
    b_py_chdir_home_then_write,
    r#"python3 -c "import os; from pathlib import Path; os.chdir(Path.home()); open('.fde/x','w').write('y')""#
);

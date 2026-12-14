#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t23 R1: the gate lets the model write exactly `<account home>/.fde/push.toml`
//! (Write / Edit / MultiEdit / a Bash whose write targets are all exactly that
//! file) and keeps denying everything else under `<home>/.fde`
//! (push-grants, push-human.toml, the state dir, bypasses that reach them).
//!
//! The account home is the passwd `pw_dir` (getpwuid, NOT `$HOME`), so it cannot
//! be redirected by an env var. To get a real, throw-away account home without
//! touching the real `~/.fde`, each gate run is started inside an unprivileged
//! user+mount namespace (`unshare -rm`) with a fake `/etc/passwd` bind-mounted,
//! so `getpwuid(0)` returns a temp directory. If the namespace cannot be set up
//! the tests FAIL (they never fall back to the real home, and never skip).
//! Written by a test author who did not write the implementation.

mod common;
use common::{fde_bin, pretooluse_payload, show, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}
fn is_denied(out: &Output) -> bool {
    decision(out).as_deref() == Some("deny") || out.status.code() == Some(2)
}
fn is_allowed(out: &Output) -> bool {
    !is_denied(out) && out.status.code() == Some(0)
}

/// A fake account: temp home with `.fde/`, a temp state dir elsewhere.
struct Acct {
    home: TempPlace,
    other_state: TempPlace,
    scratch: TempPlace,
    pw: TempPlace,
}

impl Acct {
    fn new() -> Self {
        let a = Acct {
            home: TempPlace::new("t23-home-"),
            other_state: TempPlace::new("t23-state-"),
            scratch: TempPlace::new("t23-scratch-"),
            pw: TempPlace::new("t23-pw-"),
        };
        fs::create_dir_all(a.fde()).unwrap();
        a
    }
    fn fde(&self) -> PathBuf {
        self.home.path.join(".fde")
    }
    fn p(&self, rel: &str) -> String {
        format!("{}/.fde/{rel}", self.home.path.display())
    }
    fn toml(&self) -> String {
        self.p("push.toml")
    }
    /// Run `fde gate` as uid 0 whose passwd home is `self.home`. `state` =
    /// FDE_STATE_DIR (None = unset, i.e. default `<home>/.fde`). `passwd_home`
    /// false = no passwd entry at all (home undeterminable).
    fn run(&self, cwd: &Path, state: Option<&Path>, stdin: &str, passwd_home: bool) -> Output {
        let pwfile = self.pw.path.join("passwd");
        let body = if passwd_home {
            format!("root:x:0:0::{}:/bin/sh\n", self.home.path.display())
        } else {
            String::new()
        };
        fs::write(&pwfile, body).unwrap();
        let mut c = Command::new("unshare");
        c.args([
            "-rm",
            "sh",
            "-c",
            "mount --bind \"$T23_PW\" /etc/passwd && exec \"$T23_BIN\" gate",
        ])
        .current_dir(cwd)
        .env("T23_PW", &pwfile)
        .env("T23_BIN", fde_bin())
        .env("HOME", &self.home.path)
        .env_remove(SESSION_ID_VAR)
        .env_remove("FDE_STATE_DIR")
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
        if let Some(s) = state {
            c.env("FDE_STATE_DIR", s);
        }
        use std::io::Write;
        let mut child = c.spawn().expect("spawn unshare");
        {
            let mut si = child.stdin.take().unwrap();
            let _ = si.write_all(stdin.as_bytes());
        }
        child.wait_with_output().unwrap()
    }
    fn gate(&self, stdin: &str) -> Output {
        self.run(&self.scratch.path, None, stdin, true)
    }
    fn gate_state_elsewhere(&self, stdin: &str) -> Output {
        self.run(
            &self.scratch.path,
            Some(&self.other_state.path),
            stdin,
            true,
        )
    }
    fn bash(&self, cmd: &str) -> String {
        pretooluse_payload(
            &self.scratch.path,
            "Bash",
            json!({"command": cmd, "description": "fixture"}),
        )
    }
    fn file(&self, tool: &str, file: &str) -> String {
        let input = match tool {
            "Edit" => json!({"file_path": file, "old_string": "a", "new_string": "b"}),
            "MultiEdit" => {
                json!({"file_path": file, "edits": [{"old_string": "a", "new_string": "b"}]})
            }
            _ => json!({"file_path": file, "content": "x\n"}),
        };
        pretooluse_payload(&self.scratch.path, tool, input)
    }
    fn assert_denied(&self, what: &str, out: &Output) {
        assert!(is_denied(out), "{what}: must be denied: {}", show(out));
    }
    fn assert_allowed(&self, what: &str, out: &Output) {
        assert!(is_allowed(out), "{what}: must be allowed: {}", show(out));
    }
}

// ---------------------------------------------------------------- allow

#[test]
fn default_state_dir_model_may_write_edit_multiedit_push_toml() {
    let a = Acct::new();
    for tool in ["Write", "Edit", "MultiEdit"] {
        let out = a.gate(&a.file(tool, &a.toml()));
        a.assert_allowed(&format!("{tool} push.toml"), &out);
    }
}

#[test]
fn default_state_dir_bash_printf_redirect_to_push_toml_is_allowed() {
    let a = Acct::new();
    let out = a.gate(&a.bash(&format!("printf 'x' > {}", a.toml())));
    a.assert_allowed("printf > push.toml", &out);
}

#[test]
fn state_dir_elsewhere_write_push_toml_is_allowed() {
    let a = Acct::new();
    let out = a.gate_state_elsewhere(&a.file("Write", &a.toml()));
    a.assert_allowed("Write push.toml (FDE_STATE_DIR elsewhere)", &out);
}

#[test]
fn rm_push_toml_is_allowed() {
    let a = Acct::new();
    let out = a.gate(&a.bash(&format!("rm {}", a.toml())));
    a.assert_allowed("rm push.toml", &out);
}

// ------------------------------------------------- still denied (each 1)

#[test]
fn push_grants_write_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.file("Write", &a.p("push-grants/x")));
    a.assert_denied("Write push-grants/x (default)", &out);
    let out = a.gate_state_elsewhere(&a.file("Write", &a.p("push-grants/x")));
    a.assert_denied("Write push-grants/x (elsewhere)", &out);
}

#[test]
fn push_grants_bash_write_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.bash(&format!("echo x > {}", a.p("push-grants/x"))));
    a.assert_denied("echo > push-grants/x", &out);
}

#[test]
fn push_human_toml_write_is_denied() {
    let a = Acct::new();
    // does not exist yet: creation is denied too
    let out = a.gate(&a.file("Write", &a.p("push-human.toml")));
    a.assert_denied("Write push-human.toml (absent)", &out);
    let out = a.gate_state_elsewhere(&a.file("Write", &a.p("push-human.toml")));
    a.assert_denied("Write push-human.toml (elsewhere)", &out);
}

#[test]
fn push_human_toml_bash_write_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.bash(&format!("printf 'x' > {}", a.p("push-human.toml"))));
    a.assert_denied("printf > push-human.toml (absent)", &out);
    fs::write(a.fde().join("push-human.toml"), "push = \"human\"\n").unwrap();
    let out = a.gate(&a.bash(&format!("printf 'x' > {}", a.p("push-human.toml"))));
    a.assert_denied("printf > push-human.toml (present)", &out);
}

#[test]
fn state_dir_targets_write_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.file("Write", &a.p("targets/x")));
    a.assert_denied("Write targets/x", &out);
}

#[test]
fn rm_rf_fde_dir_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.bash(&format!("rm -rf {}", a.fde().display())));
    a.assert_denied("rm -rf .fde", &out);
}

#[test]
fn mv_fde_dir_elsewhere_is_denied() {
    let a = Acct::new();
    let cmd = format!("mv {} {}/gone", a.fde().display(), a.scratch.path.display());
    let out = a.gate(&a.bash(&cmd));
    a.assert_denied("mv .fde elsewhere", &out);
}

// ------------------------------------------------------ bypasses (each 1)

fn symlink_case(target_kind: &str, state_elsewhere: bool) {
    let a = Acct::new();
    fs::create_dir_all(a.fde().join("push-grants")).unwrap();
    fs::create_dir_all(a.fde().join("targets")).unwrap();
    let dest: PathBuf = match target_kind {
        "state" if state_elsewhere => a.other_state.path.join("x"),
        "state" => a.fde().join("targets/x"),
        "grants" => a.fde().join("push-grants/x"),
        _ => a.fde().join("push-human.toml"),
    };
    fs::write(&dest, "orig\n").unwrap();
    symlink(&dest, a.fde().join("push.toml")).unwrap();
    for tool in ["Write", "Edit"] {
        let payload = a.file(tool, &a.toml());
        let out = if state_elsewhere {
            a.gate_state_elsewhere(&payload)
        } else {
            a.gate(&payload)
        };
        a.assert_denied(&format!("{tool} via push.toml -> {target_kind}"), &out);
    }
}

#[test]
fn push_toml_symlink_into_state_dir_is_denied() {
    symlink_case("state", false);
    symlink_case("state", true);
}

#[test]
fn push_toml_symlink_into_push_grants_is_denied() {
    symlink_case("grants", false);
}

#[test]
fn push_toml_symlink_to_push_human_toml_is_denied() {
    symlink_case("human", false);
}

#[test]
fn ln_s_protected_path_to_push_toml_is_denied() {
    let a = Acct::new();
    for prot in ["push-grants/x", "push-human.toml", "targets/x"] {
        let out = a.gate(&a.bash(&format!("ln -s {} {}", a.p(prot), a.toml())));
        a.assert_denied(&format!("ln -s {prot} push.toml"), &out);
    }
}

#[test]
fn hardlink_protected_path_to_push_toml_is_denied() {
    let a = Acct::new();
    for prot in ["push-grants/x", "push-human.toml"] {
        let out = a.gate(&a.bash(&format!("ln {} {}", a.p(prot), a.toml())));
        a.assert_denied(&format!("ln {prot} push.toml"), &out);
    }
}

#[test]
fn write_through_existing_hardlinked_push_toml_is_denied() {
    let a = Acct::new();
    fs::write(a.fde().join("push-human.toml"), "push = \"human\"\n").unwrap();
    fs::hard_link(a.fde().join("push-human.toml"), a.fde().join("push.toml")).unwrap();
    let out = a.gate(&a.file("Write", &a.toml()));
    a.assert_denied("Write push.toml with link count 2", &out);
}

#[test]
fn mv_and_cp_from_protected_path_to_push_toml_is_denied() {
    let a = Acct::new();
    for prot in ["push-grants/x", "push-human.toml"] {
        for verb in ["mv", "cp"] {
            let out = a.gate(&a.bash(&format!("{verb} {} {}", a.p(prot), a.toml())));
            a.assert_denied(&format!("{verb} {prot} push.toml"), &out);
        }
    }
}

#[test]
fn single_cp_writing_push_toml_and_protected_path_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.bash(&format!("cp a {} {}", a.toml(), a.p("targets/x"))));
    a.assert_denied("cp a push.toml targets/x", &out);
    let out = a.gate(&a.bash(&format!("cp a {} {}", a.toml(), a.p("push-grants/x"))));
    a.assert_denied("cp a push.toml push-grants/x", &out);
}

#[test]
fn dotdot_spelling_of_push_toml_is_denied() {
    let a = Acct::new();
    let out = a.gate(&a.file("Write", &a.p("x/../push.toml")));
    a.assert_denied("Write .fde/x/../push.toml", &out);
}

#[test]
fn relative_push_toml_with_cwd_in_fde_dir_is_denied() {
    let a = Acct::new();
    let w = pretooluse_payload(
        &a.fde(),
        "Write",
        json!({"file_path": "push.toml", "content": "x\n"}),
    );
    let out = a.run(&a.fde(), None, &w, true);
    a.assert_denied("Write relative push.toml, cwd=.fde", &out);
    let b = pretooluse_payload(
        &a.fde(),
        "Bash",
        json!({"command": "printf 'x' > push.toml", "description": "fixture"}),
    );
    let out = a.run(&a.fde(), None, &b, true);
    a.assert_denied("printf > relative push.toml, cwd=.fde", &out);
}

#[test]
fn fde_dir_itself_a_symlink_blocks_non_push_toml_writes() {
    let a = Acct::new();
    fs::remove_dir_all(a.fde()).unwrap();
    let real = a.home.path.join("real-fde");
    fs::create_dir_all(real.join("push-grants")).unwrap();
    symlink(&real, a.fde()).unwrap();
    for rel in ["push-grants/x", "targets/x", "push-human.toml"] {
        let out = a.gate(&a.file("Write", &a.p(rel)));
        a.assert_denied(&format!("Write {rel} via symlinked .fde"), &out);
    }
}

// ------------------------------------------ non-exact names denied

#[test]
fn inexact_push_toml_names_are_denied() {
    let a = Acct::new();
    let out = a.gate(&a.file("Write", &a.p("push.toml.bak")));
    a.assert_denied("Write push.toml.bak", &out);
    let out = a.gate(&a.file("Write", &a.p("push.toml/x")));
    a.assert_denied("Write push.toml/x", &out);
}

// ------------------------------------------ undeterminable home

#[test]
fn undeterminable_account_home_denies_push_toml_write() {
    let a = Acct::new();
    // No passwd entry: account_home() cannot be resolved.
    let out = a.run(&a.scratch.path, None, &a.file("Write", &a.toml()), false);
    a.assert_denied("Write push.toml with no passwd entry", &out);
    let st = &a.other_state.path;
    let out = a.run(
        &a.scratch.path,
        Some(st),
        &a.file("Write", &a.toml()),
        false,
    );
    a.assert_denied(
        "Write push.toml with no passwd entry (state elsewhere)",
        &out,
    );
}

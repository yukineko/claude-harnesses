// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 738d2e91 follow-up probes (implementer's own; the independent RED set is
//! gate_cd_tracking_r33_20261223). State dir is `<P>/.fde`; HOME is `<P>` for the gate process so
//! `cd ~` / `cd` / `cd $HOME` reach it. Each deny case deletes the state dir in real bash.
mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use common::{fde_bin, pretooluse_payload, TempPlace, SESSION_ID_VAR};
use serde_json::{json, Value};

struct Fx {
    parent: TempPlace,
    other: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            parent: TempPlace::new("fde-cd-738-"),
            other: TempPlace::new("fde-cd-738-other-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join("sub")).unwrap();
        f
    }

    fn decision(&self, cwd: &Path, cmd: &str) -> String {
        use std::io::Write;
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        let mut c = Command::new(fde_bin());
        c.current_dir(cwd)
            .arg("gate")
            .env("FDE_STATE_DIR", self.parent.path.join(".fde"))
            .env("HOME", &self.parent.path)
            .env_remove("CDPATH")
            .env_remove(SESSION_ID_VAR)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(payload.as_bytes());
        let out = child.wait_with_output().unwrap();
        let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
        v.as_ref()
            .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
            .and_then(|d| d.as_str())
            .unwrap_or("none")
            .to_string()
    }

    fn allowed(&self, cwd: &Path, cmd: &str) {
        let d = self.decision(cwd, cmd);
        assert_eq!(d, "allow", "must be allowed: {cmd}");
    }
}

#[test]
fn probes_denied() {
    let f = Fx::new();
    let ps = f.parent.path.display().to_string();
    let o = f.other.path.clone();
    let mut missed: Vec<String> = Vec::new();
    for cmd in [
        "cd ~; rm -rf .fde".to_string(),
        "cd; rm -rf .fde".to_string(),
        "cd $HOME && rm -rf .fde".to_string(),
        "cd \"$HOME\" && rm -rf .fde".to_string(),
        format!("cd -P {ps}; rm -rf .fde"),
        format!("{{ cd {ps}; }}; rm -rf .fde"),
        format!("cd {ps} || true; rm -rf .fde"),
        format!("cd /nonexistent-zz || cd {ps}; rm -rf .fde"),
        format!("CDPATH={ps} cd sub; rm -rf ../.fde"),
        format!("CDPATH={ps}; cd sub; rm -rf ../.fde"),
        format!("cd {ps}; bash -c 'rm -rf .fde'"),
        format!("cd {ps}; eval 'rm -rf .fde'"),
        format!("builtin cd {ps}; rm -rf .fde"),
        format!("command cd {ps}; rm -rf .fde"),
        format!("cd {ps}\nrm -rf .fde"),
        format!("for t in a .fde; do rm -rf $t; cd {ps}; done"),
        "cd -; rm -rf .fde".to_string(),
        "popd; rm -rf .fde".to_string(),
        "cd $unset; rm -rf .fde".to_string(),
        format!("(cd {ps}; true); rm -rf .fde"),
        format!("cd {ps}; echo x > .fde/targets/y"),
        "PATH=.:$PATH; rm -rf $(date)".to_string(),
        "PATH=:$PATH; ls".to_string(),
        "export PATH=./bin:$PATH; ls".to_string(),
    ] {
        let d = f.decision(&o, &cmd);
        if d != "deny" && d != "ask" {
            missed.push(format!("{d}: {cmd}"));
        }
    }
    assert!(missed.is_empty(), "not denied:\n{}", missed.join("\n"));
}

#[test]
fn probes_allowed() {
    let f = Fx::new();
    let ps = f.parent.path.display().to_string();
    let o = f.other.path.clone();
    f.allowed(&o, "cd /tmp; ls");
    f.allowed(&o, &format!("cd {ps}; ls .fde"));
    f.allowed(&f.parent.path, "cd sub; rm -rf build");
    f.allowed(&f.parent.path, "(cd sub && make); ls");
    f.allowed(&o, "PATH=/usr/bin:$PATH ls");
    f.allowed(&o, "export PATH=$HOME/bin:$PATH; ls");
    f.allowed(&o, "echo $PATH");
}

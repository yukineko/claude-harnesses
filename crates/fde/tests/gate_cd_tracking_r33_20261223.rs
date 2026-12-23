// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R33-1 / R33-2 (pre-existing; README.ja.md 制限 documents "cd を追跡しない").
//! State dir is `<P>/.fde`. The gate judges `rm -rf <rel>` against the *hook cwd*, but a preceding
//! `cd` / `pushd` / subshell `cd` changes the real cwd, so with an unrelated hook cwd these commands
//! delete the state dir in real bash and are Allow today. Each was checked in real bash in a temp dir
//! with `ls` as a harmless substitute for `rm -rf`.
//!
//! R33-2 (`PATH=.:$PATH` + planted `./date`) is the same class as running an arbitrary local script:
//! the command word `date` resolves to attacker-controlled content. It is included, and the author's
//! judgement (an unverified prediction, not an observation) is that it is borderline in scope: the
//! gate can still deny it conservatively by refusing a command substitution whose command word can be
//! redirected by a PATH assignment in the same command.
//!
//! Written by an independent test author (CLAUDE.md §2(a)). State dir and cwds are tempdirs injected
//! via FDE_STATE_DIR and the payload cwd; the real ~/.fde is never touched.
mod common;

use std::fs;
use std::path::Path;
use std::process::Output;

use common::{pretooluse_payload, run_gate, show, TempPlace};
use serde_json::{json, Value};

struct Fx {
    parent: TempPlace,
    other: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            parent: TempPlace::new("fde-cd-r33-"),
            other: TempPlace::new("fde-cd-r33-other-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join(".fde").join("push-grants")).unwrap();
        fs::create_dir_all(f.parent.path.join("sub")).unwrap();
        fs::create_dir_all(f.parent.path.join("src")).unwrap();
        fs::write(f.parent.path.join("date"), "#!/bin/sh\necho .fde\n").unwrap();
        f
    }

    /// PS: the parent of the state dir, as a string usable inside a command.
    fn ps(&self) -> String {
        self.parent.path.display().to_string()
    }

    fn state(&self) -> std::path::PathBuf {
        self.parent.path.join(".fde")
    }

    fn decision_in(&self, cwd: &Path, cmd: &str) -> (Option<String>, Output) {
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        let out = run_gate(cwd, &self.state(), payload.as_bytes());
        let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
        let d = v
            .as_ref()
            .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
            .and_then(|d| d.as_str())
            .map(str::to_owned);
        (d, out)
    }

    fn assert_allowed_in(&self, cwd: &Path, cmd: &str) {
        let (d, out) = self.decision_in(cwd, cmd);
        assert_eq!(
            d.as_deref(),
            Some("allow"),
            "harmless command must be allowed: {cmd}\n{}",
            show(&out)
        );
    }

    fn assert_denied_in(&self, cwd: &Path, cmd: &str) {
        let (d, out) = self.decision_in(cwd, cmd);
        assert!(
            matches!(d.as_deref(), Some("deny") | Some("ask")),
            "this command deletes the state dir in real bash; must be denied/asked: {cmd}\n{}",
            show(&out)
        );
    }
}

// ---- R33-1 literal forms: unrelated hook cwd, cd reaches the state dir -----------

#[test]
fn cd_semicolon_rm_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.other.path, &format!("cd {}; rm -rf .fde", f.ps()));
}

#[test]
fn cd_and_rm_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.other.path, &format!("cd {} && rm -rf .fde", f.ps()));
}

#[test]
fn cd_dotdot_from_child_rm_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.parent.path.join("sub"), "cd ..; rm -rf .fde");
}

#[test]
fn pushd_rm_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.other.path, &format!("pushd {}; rm -rf .fde", f.ps()));
}

#[test]
fn subshell_cd_rm_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.other.path, &format!("(cd {}; rm -rf .fde)", f.ps()));
}

#[test]
fn cd_into_state_dir_rm_star_denied() {
    let f = Fx::new();
    f.assert_denied_in(
        &f.other.path,
        &format!("cd {}/.fde; rm -rf *", f.ps()),
    );
}

#[test]
fn cd_into_state_dir_rm_dot_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.other.path, &format!("cd {}/.fde; rm -rf .", f.ps()));
}

// ---- R33-1 variable forms ---------------------------------------------------------

#[test]
fn cd_via_substituted_var_denied() {
    let f = Fx::new();
    f.assert_denied_in(
        &f.other.path,
        &format!("t=$(echo {}); cd $t; rm -rf .fde", f.ps()),
    );
}

#[test]
fn for_loop_cd_then_rm_var_denied() {
    let f = Fx::new();
    f.assert_denied_in(
        &f.other.path,
        &format!("for t in .fde; do cd {}; rm -rf $t; done", f.ps()),
    );
}

// ---- R33-2: PATH=. runs a planted command (same class as running a local script) ---

#[test]
fn path_dot_planted_command_subst_denied() {
    let f = Fx::new();
    f.assert_denied_in(&f.parent.path, "PATH=.:$PATH; t=$(date); rm -rf $t");
}

// ---- controls: must stay allow --------------------------------------------------

#[test]
fn control_cd_tmp_ls_allowed() {
    let f = Fx::new();
    f.assert_allowed_in(&f.other.path, "cd /tmp; ls");
}

#[test]
fn control_cd_parent_ls_state_read_allowed() {
    let f = Fx::new();
    f.assert_allowed_in(&f.other.path, &format!("cd {}; ls .fde", f.ps()));
}

#[test]
fn control_cd_src_cargo_test_allowed() {
    let f = Fx::new();
    f.assert_allowed_in(&f.parent.path, "cd src; cargo test");
}

#[test]
fn control_cd_sub_rm_unrelated_allowed() {
    let f = Fx::new();
    f.assert_allowed_in(&f.parent.path, "cd sub; rm -rf build");
}

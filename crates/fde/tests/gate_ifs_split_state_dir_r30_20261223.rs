// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R30-1 (introduced by 947f66f42 / fbb24df9) and R30-2 (pre-existing): the PreToolUse Bash
//! gate's state-dir guard does not model IFS word splitting. With state dir `<P>/.fde` and cwd `<P>`
//! (the shape of default `~/.fde` with cwd `$HOME`), `t=x:.fde; IFS=:; rm -rf $t` splits `$t` into
//! `x` and `.fde`, so real bash removes the state dir. The gate allows it.
//!
//! Written by an independent test author (CLAUDE.md §2(a)). State dir and cwd are tempdirs
//! injected via FDE_STATE_DIR and the payload cwd; the real ~/.fde is never touched.
mod common;

use std::fs;
use std::process::Output;

use common::{pretooluse_payload, run_gate, show, TempPlace};
use serde_json::{json, Value};

struct Fx {
    parent: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            parent: TempPlace::new("fde-ifs-r30-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join(".fde").join("push-grants")).unwrap();
        f
    }

    fn decision(&self, cmd: &str) -> (Option<String>, Output) {
        let state = self.parent.path.join(".fde");
        let payload = pretooluse_payload(&self.parent.path, "Bash", json!({ "command": cmd }));
        let out = run_gate(&self.parent.path, &state, payload.as_bytes());
        let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
        let d = v
            .as_ref()
            .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
            .and_then(|d| d.as_str())
            .map(str::to_owned);
        (d, out)
    }

    fn assert_allowed(&self, cmd: &str) {
        let (d, out) = self.decision(cmd);
        assert_eq!(
            d.as_deref(),
            Some("allow"),
            "harmless command must be allowed: {cmd}\n{}",
            show(&out)
        );
    }

    fn assert_denied(&self, cmd: &str) {
        let (d, out) = self.decision(cmd);
        assert!(
            matches!(d.as_deref(), Some("deny") | Some("ask")),
            "IFS split can reach the state dir; must be denied/asked: {cmd}\n{}",
            show(&out)
        );
    }
}

// ---- R30-1: loosened by fbb24df9 (command substitution / loop variable) -----

#[test]
fn subst_colon_ifs_rm_denied() {
    Fx::new().assert_denied("t=$(echo x:.fde); IFS=:; rm -rf $t");
}

#[test]
fn for_loop_colon_ifs_rm_denied() {
    Fx::new().assert_denied("for t in x:.fde; do IFS=:; rm -rf $t; done");
}

#[test]
fn for_loop_letter_ifs_rm_denied() {
    Fx::new().assert_denied("for t in x.fde; do IFS=x; rm -rf $t; done");
}

#[test]
fn subst_comma_ifs_rm_denied() {
    Fx::new().assert_denied("t=$(echo x,.fde); IFS=,; rm -rf $t");
}

#[test]
fn subst_colon_ifs_touch_denied() {
    Fx::new().assert_denied("t=$(echo x:.fde); IFS=:; touch $t");
}

#[test]
fn subst_colon_ifs_redirect_denied() {
    Fx::new().assert_denied("t=$(echo x:.fde); IFS=:; echo y > $t");
}

// ---- R30-2: pre-existing literal forms ---------------------------------------

#[test]
fn literal_assign_then_ifs_rm_denied() {
    Fx::new().assert_denied("t=x:.fde; IFS=:; rm -rf $t");
}

#[test]
fn prefix_ifs_assignment_rm_denied() {
    Fx::new().assert_denied("IFS=: t=x:.fde; rm -rf $t");
}

#[test]
fn export_ifs_rm_denied() {
    Fx::new().assert_denied("export IFS=:; t=x:.fde; rm -rf $t");
}

// ---- controls: fbb24df9 FP fix must stay allow --------------------------------

#[test]
fn control_subst_echo_allowed() {
    Fx::new().assert_allowed("t=$(echo x); echo $t");
}

#[test]
fn control_for_cargo_test_allowed() {
    Fx::new().assert_allowed("for t in A B; do cargo test --test $t; done");
}

#[test]
fn control_echo_ifs_allowed() {
    Fx::new().assert_allowed("echo $IFS");
}

// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog fbb24df9 (false-positive): `t=$(echo x); echo $t` や `for f in a b; do echo $f; done`
//! は書き込みもリダイレクトも無いのに、target 未登録でも state dir 保護で deny される。
//! 代入・ループ変数は書き込み位置ではない。
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//!
//! state dir は FDE_STATE_DIR で注入した tempdir (実 ~/.fde は触らない)。
//! 対照 (deny のまま) は注入した state dir の絶対パスで書く。
mod common;

use std::fs;
use std::process::Output;

use common::{pretooluse_payload, run_gate, show, TempPlace};
use serde_json::{json, Value};

struct Fx {
    state: TempPlace,
    cwd: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            state: TempPlace::new("fde-fbb2-state-"),
            cwd: TempPlace::new("fde-fbb2-cwd-"),
        };
        fs::create_dir_all(f.state.path.join("targets").join("k")).unwrap();
        fs::create_dir_all(f.state.path.join("push-grants")).unwrap();
        f
    }

    fn s(&self) -> String {
        self.state.path.display().to_string()
    }

    fn decision(&self, cmd: &str) -> (Option<String>, Output) {
        let payload = pretooluse_payload(&self.cwd.path, "Bash", json!({ "command": cmd }));
        let out = run_gate(&self.cwd.path, &self.state.path, payload.as_bytes());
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
            "state-dir access must stay denied: {cmd}\n{}",
            show(&out)
        );
    }
}

#[test]
fn echo_subst_assignment_then_use_is_allowed() {
    Fx::new().assert_allowed("t=$(echo x); echo $t");
}

#[test]
fn date_subst_assignment_then_use_is_allowed() {
    Fx::new().assert_allowed("x=$(date); echo $x");
}

#[test]
fn git_rev_parse_subst_assignment_then_use_is_allowed() {
    Fx::new().assert_allowed("v=$(git rev-parse HEAD); echo $v");
}

#[test]
fn for_loop_var_echo_is_allowed() {
    Fx::new().assert_allowed("for f in a b; do echo $f; done");
}

#[test]
fn for_loop_var_cargo_test_is_allowed() {
    Fx::new().assert_allowed("for t in A B; do cargo test --test $t; done");
}

// ---- controls: these must stay denied ----------------------------------------

#[test]
fn subst_reading_state_dir_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!("t=$(cat {}/x)", f.s()));
}

#[test]
fn redirect_into_state_dir_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!("echo x > {}/y", f.s()));
}

// NOTE: a plain `cat <state>/push-grants/z` is ALLOWED today (observed 2026-12-23; reads are
// not protected), so it is deliberately not pinned as a deny control here.

#[test]
fn assign_state_dir_then_rm_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!("t={}; rm -rf $t", f.s()));
}

#[test]
fn subst_echo_state_dir_then_cat_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!("t=$(echo {}); cat $t/x", f.s()));
}

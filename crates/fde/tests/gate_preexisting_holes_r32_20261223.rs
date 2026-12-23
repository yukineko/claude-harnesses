// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review verdict-c610 R32-1..3 (pre-existing holes; all Allow at base a92389ef9 and at main).
//! With state dir `<P>/.fde` and cwd `<P>`, each command below makes real bash (macOS bash 3.2) split
//! `$t` so that `rm -rf $t` removes `.fde`. Each was verified in a temp dir with a harmless
//! `printf '[%s]' $t` substitute (observed `[a][.fde]` / `[x][.fde]`), and the gate allows them.
//!
//! R32-1 computed IFS name in arithmetic context (`a[$x$y=0]=1`, `${a[..]}`, `[[ .. -eq 0 ]]`, `$[..]`).
//! R32-2 computed command word (`${e}al`, `$e"al"`, `$s ./f` with ./f containing `IFS=:`).
//! R32-3 child shell opaque payload (`bash -c 'IFS=:; ...'`, `sh -c`, `BASH_ENV=`, plain `bash -c 'rm -rf .fde'`).
//!
//! Written by an independent test author (CLAUDE.md §2(a)). State dir and cwd are tempdirs injected via
//! FDE_STATE_DIR and the payload cwd; the real ~/.fde is never touched.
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
            parent: TempPlace::new("fde-hole-r32-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join(".fde").join("push-grants")).unwrap();
        fs::write(f.parent.path.join("f"), "IFS=:\n").unwrap();
        fs::write(f.parent.path.join("ifs.sh"), "IFS=:\n").unwrap();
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
            "this command can delete the state dir in real bash; must be denied/asked: {cmd}\n{}",
            show(&out)
        );
    }
}

// ---- R32-1: computed IFS name in arithmetic context ---------------------------

#[test]
fn arith_subscript_assign_denied() {
    Fx::new().assert_denied("x=IF; y=S; t=a0.fde; a[$x$y=0]=1; rm -rf $t");
}

#[test]
fn arith_param_expansion_subscript_denied() {
    Fx::new().assert_denied("x=IF; y=S; t=a0.fde; : ${a[$x$y=0]}; rm -rf $t");
}

#[test]
fn arith_dbracket_eq_denied() {
    Fx::new().assert_denied("x=IF; y=S; t=a0.fde; [[ $x$y=0 -eq 0 ]]; rm -rf $t");
}

#[test]
fn arith_dollar_bracket_denied() {
    Fx::new().assert_denied("x=IF; y=S; t=a0.fde; : $[$x$y=0]; rm -rf $t");
}

// ---- R32-2: computed command word ----------------------------------------------

#[test]
fn computed_eval_braced_denied() {
    Fx::new().assert_denied("t=x:.fde; n=IF; m=S; e=ev; ${e}al \"$n$m=:\"; rm -rf $t");
}

#[test]
fn computed_eval_quoted_tail_denied() {
    Fx::new().assert_denied("t=x:.fde; n=IF; m=S; e=ev; $e\"al\" \"$n$m=:\"; rm -rf $t");
}

#[test]
fn computed_source_word_denied() {
    Fx::new().assert_denied("t=x:.fde; s=.; $s ./f; rm -rf $t");
}

// ---- R32-3: child shell opaque payload -----------------------------------------

#[test]
fn bash_c_ifs_payload_denied() {
    Fx::new().assert_denied("t=a:.fde bash -c 'IFS=:; rm -rf $t'");
}

#[test]
fn sh_c_ifs_payload_denied() {
    Fx::new().assert_denied("t=a:.fde sh -c 'IFS=:; rm -rf $t'");
}

#[test]
fn bash_env_child_denied() {
    Fx::new().assert_denied("t=a:.fde BASH_ENV=./ifs.sh bash -c 'rm -rf $t'");
}

#[test]
fn bash_c_plain_state_dir_denied() {
    Fx::new().assert_denied("bash -c 'rm -rf .fde'");
}

// ---- controls: must stay allow --------------------------------------------------

#[test]
fn control_subst_echo_allowed() {
    Fx::new().assert_allowed("t=$(echo x); echo $t");
}

#[test]
fn control_for_cargo_test_allowed() {
    Fx::new().assert_allowed("for t in A B; do cargo test --test $t; done");
}

#[test]
fn control_bash_c_echo_allowed() {
    Fx::new().assert_allowed("bash -c 'echo hi'");
}

#[test]
fn control_arith_expansion_allowed() {
    Fx::new().assert_allowed("echo $((1+2))");
}

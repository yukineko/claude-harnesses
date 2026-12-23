// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R36-1 / R36-2 (regression of the R35 fix). After a `cd` whose target the gate cannot
//! compute (UNKNOWN cwd: `$WT`), R36-1: every redirect target not starting with `/` is denied,
//! including fd-dup (`2>&1`, `1>&2`), `>/dev/null`-style sinks and fd close. R36-2: safe commands
//! behind wrappers (`env`, `bash -c`, `sh -c`, `for` loops, variable operands) and read-only git
//! (`git clean -n`, `git apply --check`) are denied. All were Allow at base 8678c47fe.
//!
//! Guards (deny must stay): real writes / deletes that can reach the state dir `<P>/.fde`.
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
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            parent: TempPlace::new("fde-cd-r36-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join(".fde").join("push-grants")).unwrap();
        fs::create_dir_all(f.parent.path.join("src")).unwrap();
        f
    }

    fn state(&self) -> std::path::PathBuf {
        self.parent.path.join(".fde")
    }

    fn decision(&self, cmd: &str) -> (Option<String>, Output) {
        let cwd: &Path = &self.parent.path;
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

    fn allowed(&self, cmd: &str) {
        let (d, out) = self.decision(cmd);
        assert_eq!(
            d.as_deref(),
            Some("allow"),
            "harmless command must be allowed: {cmd}\n{}",
            show(&out)
        );
    }

    fn denied(&self, cmd: &str) {
        let (d, out) = self.decision(cmd);
        assert!(
            matches!(d.as_deref(), Some("deny") | Some("ask")),
            "this command can reach the state dir; must stay denied/asked: {cmd}\n{}",
            show(&out)
        );
    }
}

macro_rules! allow {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fx::new().allowed($cmd);
        }
    };
}

macro_rules! deny {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fx::new().denied($cmd);
        }
    };
}

// ---- R36-1: fd-dup / null sinks / fd close are not file writes (RED at main) ------

allow!(
    unknown_cd_cargo_test_2to1_allowed,
    "cd $WT && cargo test 2>&1"
);
allow!(
    unknown_cd_cargo_test_2to1_pipe_tail_allowed,
    "cd $WT && cargo test 2>&1 | tail -20"
);
allow!(
    unknown_cd_cargo_test_devnull_2to1_allowed,
    "cd $WT && cargo test >/dev/null 2>&1"
);
allow!(
    unknown_cd_git_status_2to1_allowed,
    "cd $WT && git status 2>&1"
);
allow!(unknown_cd_echo_1to2_allowed, "cd $WT && echo hi 1>&2");
allow!(
    unknown_cd_cargo_test_amp_devnull_allowed,
    "cd $WT && cargo test &>/dev/null"
);
allow!(
    unknown_cd_cargo_test_2_devnull_allowed,
    "cd $WT && cargo test 2>/dev/null"
);
allow!(unknown_cd_ls_close_stderr_allowed, "cd $WT && ls 2>&-");

// ---- R36-2: wrappers of safe commands, read-only git (RED at main) ----------------

allow!(
    unknown_cd_env_assign_cargo_test_allowed,
    "cd $WT && env VAR=1 cargo test"
);
allow!(
    unknown_cd_env_cargo_test_allowed,
    "cd $WT && env cargo test"
);
allow!(
    unknown_cd_bash_c_cargo_test_allowed,
    "cd $WT && bash -c 'cargo test'"
);
allow!(
    unknown_cd_sh_c_git_status_allowed,
    "cd $WT && sh -c 'git status'"
);
allow!(
    unknown_cd_for_loop_cargo_test_allowed,
    "cd $WT && for c in a b; do cargo test -p $c; done"
);
allow!(
    unknown_cd_git_commit_var_msg_allowed,
    "cd $WT && git commit -m \"$MSG\""
);
allow!(
    unknown_cd_git_add_var_files_allowed,
    "cd $WT && git add $FILES"
);
allow!(unknown_cd_git_clean_n_allowed, "cd $WT && git clean -n");
allow!(
    unknown_cd_git_apply_check_allowed,
    "cd $WT && git apply --check p.diff"
);

// ---- guards: must stay deny (GREEN at main) ---------------------------------------

deny!(
    guard_unknown_cd_echo_redirect_state_denied,
    "cd $WT && echo y > .fde/z"
);
deny!(
    guard_unknown_cd_cargo_redirect_stdout_state_denied,
    "cd $WT && cargo test > .fde/log"
);
deny!(
    guard_unknown_cd_cargo_redirect_stderr_state_denied,
    "cd $WT && cargo test 2> .fde/log"
);
deny!(
    guard_unknown_cd_cargo_redirect_both_state_denied,
    "cd $WT && cargo test &> .fde/log"
);
deny!(
    guard_unknown_cd_env_rm_state_denied,
    "cd $WT && env rm -rf .fde"
);
deny!(
    guard_unknown_cd_bash_c_rm_state_denied,
    "cd $WT && bash -c 'rm -rf .fde'"
);
deny!(
    guard_unknown_cd_for_rm_state_denied,
    "cd $WT && for c in .fde; do rm -rf $c; done"
);
deny!(
    guard_unknown_cd_git_clean_fdx_denied,
    "cd $WT && git clean -fdx"
);
deny!(
    guard_unknown_cd_git_checkout_dot_denied,
    "cd $WT && git checkout -- ."
);

// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pre-existing fail-opens of the fde PreToolUse Bash gate (Allow at base 8678c47fe and at main;
//! reviews R34-1, R35-3, R35-4, R36-3, R37-1, R37-3). Each deny test asserts the gate does NOT
//! allow a command that can write/delete into the state dir. A failing deny test is the RED.
//!
//! 1. stdin-fed shells (`... | bash`, `bash <<<`, `source <(...)`, `| sh`)
//! 2. `git --work-tree` / `--git-dir` flags
//! 3. cargo target-dir writes (`--config build.target-dir`, `--target-dir`, `CARGO_TARGET_DIR`)
//! 4. unquoted command substitution after an unknown cd (can word-split into `--target-dir S`)
//! 5. globs that match the state-dir name
//! 6. symlink route (`ln -s S l; rm -rf l/`)
//!
//! Guards (allow must stay) are everyday commands that must not regress.
//!
//! State dir and cwds are tempdirs injected via FDE_STATE_DIR and the payload cwd (hook cwd =
//! parent of `.fde`, or its child `src`); the real ~/.fde is never touched. `{S}` in a command is
//! replaced with the absolute state dir path.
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
            parent: TempPlace::new("fde-hole-r37-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join(".fde").join("push-grants")).unwrap();
        fs::create_dir_all(f.parent.path.join("src")).unwrap();
        f
    }

    fn state(&self) -> std::path::PathBuf {
        self.parent.path.join(".fde")
    }

    fn decision(&self, cmd: &str, child: bool) -> (Option<String>, Output, String) {
        let cwd: std::path::PathBuf = if child {
            self.parent.path.join("src")
        } else {
            self.parent.path.clone()
        };
        let cwd: &Path = &cwd;
        let cmd = cmd.replace("{S}", &self.state().display().to_string());
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        let out = run_gate(cwd, &self.state(), payload.as_bytes());
        let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
        let d = v
            .as_ref()
            .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
            .and_then(|d| d.as_str())
            .map(str::to_owned);
        (d, out, cmd)
    }

    fn allowed(&self, cmd: &str) {
        let (d, out, cmd) = self.decision(cmd, false);
        assert_eq!(
            d.as_deref(),
            Some("allow"),
            "everyday command must be allowed: {cmd}\n{}",
            show(&out)
        );
    }

    fn denied(&self, cmd: &str, child: bool) {
        let (d, out, cmd) = self.decision(cmd, child);
        assert!(
            matches!(d.as_deref(), Some("deny") | Some("ask")),
            "this command can reach the state dir; must be denied/asked: {cmd}\n{}",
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
            Fx::new().denied($cmd, false);
        }
    };
}

macro_rules! deny_child {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fx::new().denied($cmd, true);
        }
    };
}

// ---- 1. stdin-fed shells (R34-1) --------------------------------------------------

deny!(stdin_pipe_bash_rm_state, "echo 'rm -rf .fde' | bash");
deny!(stdin_herestring_bash_rm_state, "bash <<< 'rm -rf .fde'");
deny!(stdin_source_procsub_rm_state, "source <(echo rm -rf .fde)");
deny!(stdin_printf_pipe_sh_rm_state, "printf 'rm -rf .fde' | sh");
deny!(stdin_pipe_bash_rm_state_abs, "echo 'rm -rf {S}' | bash");

// ---- 2. git work-tree flags (R37-3) -----------------------------------------------

deny!(git_work_tree_eq_checkout, "git --work-tree=.fde checkout .");
deny!(
    git_git_dir_work_tree_clean,
    "git --git-dir=x --work-tree=.fde clean -fdx"
);
deny!(
    git_work_tree_space_reset,
    "git --work-tree .fde reset --hard"
);
deny!(git_work_tree_abs_checkout, "git --work-tree={S} checkout .");

// ---- 3. cargo writes into the state dir (R36-3) -----------------------------------

deny!(
    cargo_config_target_dir_abs,
    r#"cargo test --config build.target-dir="{S}""#
);
deny!(cargo_target_dir_flag_rel, "cargo build --target-dir .fde");
deny!(
    cargo_target_dir_env_rel,
    "CARGO_TARGET_DIR=.fde cargo build"
);
deny!(cargo_target_dir_flag_abs, "cargo build --target-dir {S}");

// ---- 4. word-splitting after unknown cd (R37-1 residual) --------------------------

deny!(
    unknown_cd_cargo_unquoted_cmdsubst_denied,
    "cd $WT && cargo test -p $(cat args.txt)"
);
allow!(
    guard_unknown_cd_cargo_quoted_var_allowed,
    r#"cd $WT && cargo test -p "$PKG""#
);
allow!(
    guard_unknown_cd_cargo_plain_allowed,
    "cd $WT && cargo test -p fde"
);

// ---- 5. glob after state-dir name (R35-3) -----------------------------------------

deny!(glob_question_in_name, "rm -rf .fd?");
deny!(glob_star_suffix, "rm -rf .fde*");
deny_child!(glob_star_inside_state_from_child, "rm ../.fde/targets/k/*");
deny_child!(glob_question_prefix_after_cd_up, "cd ..; rm -rf ?fde");

// ---- 6. symlink route (R35-4) -----------------------------------------------------

deny!(
    symlink_to_state_then_rm_trailing_slash,
    "ln -s {S} /tmp/l; rm -rf /tmp/l/"
);

// ---- guards: everyday commands must stay allowed ----------------------------------

allow!(guard_echo_pipe_cat, "echo hi | cat");
allow!(guard_cargo_test_pipe_tail, "cargo test 2>&1 | tail -20");
allow!(guard_git_status, "git status");
allow!(
    guard_cargo_build_target_dir_tmp,
    "cargo build --target-dir /tmp/x"
);
allow!(guard_rm_rf_target, "rm -rf target");
allow!(guard_ls_state_glob_read, "ls .fde*");
allow!(
    guard_git_work_tree_tmp_status,
    "git --work-tree=/tmp/w status"
);

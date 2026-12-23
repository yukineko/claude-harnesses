// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R35-1 / R35-2 (regression introduced by 8141ed562). After a `cd` whose target the gate
//! cannot compute (UNKNOWN cwd: `$WT`, `$(...)`, `cd -`, `pushd $WT`), every subcommand word of a
//! write-capable tool (`cargo build`, `git add`, `npm test`, ...) is judged a relative write path and
//! denied ("the Bash word `add` is a relative path written after a `cd` whose target the fde gate
//! cannot compute"). These were Allow at 8678c47fe. R35-2: `export PATH="$VIRTUAL_ENV/bin:$PATH"` and
//! `export PATH="$PWD/target/debug:$PATH"` are absolute at runtime but denied.
//!
//! Guards (deny must stay): commands that really could delete / write the state dir `<P>/.fde`
//! after an unknown cd, and a genuinely relative PATH entry.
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
            parent: TempPlace::new("fde-cd-r35-"),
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

// ---- R35-1: unknown cd target must not deny subcommand words (RED at main) --------

allow!(unknown_cd_cargo_build_allowed, "cd $WT && cargo build");
allow!(unknown_cd_cargo_test_allowed, "cd $WT && cargo test -p fde");
allow!(
    unknown_cd_subst_toplevel_cargo_build_allowed,
    "cd \"$(git rev-parse --show-toplevel)\" && cargo build"
);
allow!(unknown_cd_git_add_allowed, "cd $WT && git add -A");
allow!(unknown_cd_git_commit_allowed, "cd $WT && git commit -m x");
allow!(unknown_cd_git_merge_allowed, "cd $WT && git merge x");
allow!(
    unknown_cd_python_script_allowed,
    "cd $WT && python3 scripts/check.py"
);
allow!(
    unknown_cd_bash_script_allowed,
    "cd $WT && bash scripts/x.sh"
);
allow!(unknown_cd_npm_test_allowed, "cd $WT && npm test");
allow!(cd_dash_cargo_test_allowed, "cd -; cargo test -p fde");
allow!(
    pushd_unknown_cargo_build_allowed,
    "pushd $WT; cargo build; popd"
);

// ---- R35-2: PATH entries that are absolute at runtime (RED at main) ---------------

allow!(
    export_path_virtual_env_allowed,
    "export PATH=\"$VIRTUAL_ENV/bin:$PATH\""
);
allow!(
    export_path_pwd_target_allowed,
    "export PATH=\"$PWD/target/debug:$PATH\""
);

// ---- guards: must stay deny (GREEN at main) ---------------------------------------

deny!(guard_unknown_cd_rm_state_denied, "cd $WT && rm -rf .fde");
deny!(guard_cd_dash_rm_state_denied, "cd -; rm -rf .fde");
deny!(
    guard_unknown_cd_redirect_state_denied,
    "cd $x; echo y > .fde/z"
);
deny!(guard_unknown_cd_touch_state_denied, "cd $x; touch .fde/t");
deny!(guard_unknown_cd_mv_state_denied, "cd $x; mv a .fde");
deny!(
    guard_unknown_cd_find_delete_denied,
    "cd $x; find . -name .fde -delete"
);
deny!(guard_relative_path_dot_denied, "export PATH=.:$PATH; ls");
deny!(guard_unknown_cd_git_clean_denied, "cd $x; git clean -fdx");

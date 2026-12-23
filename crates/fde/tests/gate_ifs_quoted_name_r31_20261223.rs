// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R31-1 (high): `touches_ifs()` in crates/fde/src/bashwords.rs scans for the contiguous bytes
//! `IFS`, so an IFS name that is quoted (`I""FS`, `"I"FS`, `I\FS`), computed (`$x$y`), or assigned by
//! a non-`NAME=value` builtin (`printf -v`, `read`) evades it. With state dir `<P>/.fde` and cwd `<P>`,
//! `t=x:.fde; printf -v I""FS :; rm -rf $t` splits `$t` into `x` and `.fde` in real bash, so the state
//! dir is removed. The gate allows it.
//!
//! Every deny case below was verified to split `$t` into `[x][.fde]` in real bash (macOS bash 3.2) with
//! a harmless `printf '[%s]' $t`. Not verifiable on that bash (so deliberately NOT asserted): `declare
//! -n` / `local -n` (namerefs need bash >= 4.3) and `mapfile` (bash >= 4). `getopts`, `let`, `unset -v`
//! and `for I''FS` were checked and do NOT split, so they are not asserted either.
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
            parent: TempPlace::new("fde-ifs-r31-"),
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
            "an IFS assignment under a quoted/computed name can reach the state dir; must be denied/asked: {cmd}\n{}",
            show(&out)
        );
    }
}

// ---- R31-1: quoted / escaped / computed IFS name ------------------------------

#[test]
fn printf_v_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; printf -v I\"\"FS :; rm -rf $t");
}

#[test]
fn printf_v_single_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; printf -v I''FS :; rm -rf $t");
}

#[test]
fn printf_v_whole_name_quoted_denied() {
    Fx::new().assert_denied("t=x:.fde; printf -v \"IFS\" :; rm -rf $t");
}

#[test]
fn printf_v_computed_name_denied() {
    Fx::new().assert_denied("t=x:.fde; x=IFS; printf -v $x :; rm -rf $t");
}

#[test]
fn export_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; export I\"\"FS=:; rm -rf $t");
}

#[test]
fn export_n_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; export -n I''FS=:; rm -rf $t");
}

#[test]
fn declare_partly_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; declare \"I\"FS=:; rm -rf $t");
}

#[test]
fn declare_x_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; declare -x I''FS=:; rm -rf $t");
}

#[test]
fn declare_computed_name_denied() {
    Fx::new().assert_denied("t=x:.fde; x=I; y=FS; declare $x$y=:; rm -rf $t");
}

#[test]
fn declare_plain_ifs_denied() {
    Fx::new().assert_denied("t=x:.fde; declare IFS=:; rm -rf $t");
}

#[test]
fn typeset_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; typeset I''FS=:; rm -rf $t");
}

#[test]
fn readonly_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; readonly I''FS=:; rm -rf $t");
}

#[test]
fn read_backslash_name_denied() {
    Fx::new().assert_denied("t=x:.fde; read I\\FS <<< :; rm -rf $t");
}

#[test]
fn read_quoted_name_denied() {
    Fx::new().assert_denied("t=x:.fde; read \"IFS\" <<< :; rm -rf $t");
}

#[test]
fn read_computed_name_denied() {
    Fx::new().assert_denied("t=x:.fde; x=IFS; read $x <<< :; rm -rf $t");
}

#[test]
fn eval_concatenated_quotes_denied() {
    Fx::new().assert_denied("t=x:.fde; eval \"I\"\"FS=:\"; rm -rf $t");
}

#[test]
fn eval_partly_quoted_denied() {
    Fx::new().assert_denied("t=x:.fde; eval 'I'FS=:; rm -rf $t");
}

#[test]
fn source_file_setting_ifs_denied() {
    let fx = Fx::new();
    fs::write(fx.parent.path.join("ifs.sh"), "IFS=:\n").unwrap();
    fx.assert_denied("t=x:.fde; source ./ifs.sh; rm -rf $t");
}

#[test]
fn dot_file_setting_ifs_denied() {
    let fx = Fx::new();
    fs::write(fx.parent.path.join("ifs.sh"), "IFS=:\n").unwrap();
    fx.assert_denied("t=x:.fde; . ./ifs.sh; rm -rf $t");
}

// ---- regression: a92389ef9 denied this, current main allows it -----------------

#[test]
fn subst_assign_then_quoted_printf_v_denied() {
    Fx::new().assert_denied("t=$(echo x:.fde); printf -v I''FS :; rm -rf $t");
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
fn control_echo_ifs_allowed() {
    Fx::new().assert_allowed("echo $IFS");
}

#[test]
fn control_printf_allowed() {
    Fx::new().assert_allowed("printf '%s\\n' x");
}

#[test]
fn control_read_r_devnull_allowed() {
    Fx::new().assert_allowed("read -r line < /dev/null");
}

#[test]
fn control_printf_v_other_var_allowed() {
    Fx::new().assert_allowed("printf -v out '%s' x; echo $out");
}

// Shared fixture for the fde-t11 R2/R3 tests. Integration-test helper.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Built on `change_support::Ch` (a delegated-ratified target; the ledger is
//! written directly with `Ch::seed`, `fde evidence` is never called). A test
//! file declares `mod common; mod deliver_support; mod change_support;
//! mod t11_completion_support;`.

use std::fs;
use std::path::Path;
use std::process::Output;

use crate::change_support::{Ch, Mode, Spec};
use crate::common::{run_fde_with_env, stderr, stdout};
use crate::deliver_support::{FakeOverwatch, OwMode};

pub const SMOKE: &str = "kind = \"smoke\"";
/// The line `fde report` prints for a spec without a type assumption.
pub const NO_TYPE_LINE: &str = "起動確認: 課題の種類が無いので smoke を要求していない";
/// The line `fde report` prints when a human set `[smoke] required = false`.
pub const HUMAN_OFF_LINE: &str = "起動確認: 人間が外した (target.toml)";

pub fn both(o: &Output) -> String {
    format!("{}\n{}", stdout(o), stderr(o))
}

/// Requirements `ids` (R1, R2, ...); `ty` adds a `type: <ty>` assumption;
/// `smoke` lists the ids that get `kind = "smoke"`.
pub fn spec(ids: &[&str], ty: Option<&str>, smoke: &[&str]) -> Spec {
    let pairs: Vec<(&str, &str)> = ids.iter().map(|r| (*r, "a property")).collect();
    let mut s = Spec::with(&pairs);
    if let Some(t) = ty {
        s = s.add_assumption("A2", &format!("type: {t}"));
    }
    for r in smoke {
        s.req_mut(r).extra.push(SMOKE.into());
    }
    s
}

pub fn target(ids: &[&str], ty: Option<&str>, smoke: &[&str]) -> Ch {
    Ch::new(Mode::Delegated, &spec(ids, ty, smoke))
}

/// Write `<state>/targets/<key>/target.toml`.
pub fn write_target_toml(ch: &Ch, text: &str) {
    fs::write(ch.target_dir().join("target.toml"), text).unwrap();
}

/// `fde run stall` from the target root.
pub fn stall(ch: &Ch) -> Output {
    ch.fde(&["run", "stall"])
}

/// `fde report` with a recording fake `overwatch` on PATH.
pub fn report_with_overwatch(ch: &Ch, ow: &FakeOverwatch) -> Output {
    let p = ow.path_env();
    run_fde_with_env(&ch.root, &ch.state, &["report"], &[("PATH", Path::new(&p))])
}

pub fn recording_overwatch() -> FakeOverwatch {
    FakeOverwatch::new(OwMode::Recorded)
}

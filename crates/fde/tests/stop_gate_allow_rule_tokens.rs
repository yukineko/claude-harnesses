// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Non-clean allows of `fde stop-gate` must be tagged in the usage log
//! (`<HOME>/.harness/usage/<YYYY-MM-DD>.jsonl`, `harness_core::usage_log::default_dir`
//! over `config::home()`, which honours the sandbox `HOME` the fixtures set):
//!
//! - rule `unchecked`: the P-driver UNCHECKED notice and the P-condukt bounded
//!   allow on re-entry ("判定不能のまま通しました");
//! - rule `repeat-waiver`: the P-condukt waiver notice ("2度目のため通しました");
//! - a clean allow carries no `rule` key.
//!
//! Each test: stdout control (notice text present), exactly one `gate` verdict
//! line with outcome `allow`, and the expected `rule`.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use serde_json::{json, Value};
use stage3_p5_support::Env;
use std::fs;
use std::path::Path;

/// Debug builds record nowhere unless `HARNESS_USAGE_DIR` is set
/// (`harness_core::usage_log::entry_dir`), so every run points it here.
fn usage_dir(home: &Path) -> std::path::PathBuf {
    home.join("usage-under-test")
}

fn run(env: &Env, active: bool) -> stage3_p5_support::Outcome {
    let d = usage_dir(env.home());
    env.run_env(active, &[("HARNESS_USAGE_DIR", d.to_str().unwrap())])
}

/// All JSON lines of every day file under the usage dir.
fn usage_lines(home: &Path) -> Vec<Value> {
    let dir = usage_dir(home);
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(&dir) else {
        return out;
    };
    for e in rd.flatten() {
        let text = fs::read_to_string(e.path()).unwrap_or_default();
        out.extend(text.lines().filter_map(|l| serde_json::from_str(l).ok()));
    }
    out
}

/// The single gate verdict line; asserts it is an allow and returns it.
fn the_allow_verdict(home: &Path, dbg: &str) -> Value {
    let all = usage_lines(home);
    // "invoked" is the entry marker, not a verdict.
    let gates: Vec<&Value> = all
        .iter()
        .filter(|v| v["kind"] == "gate" && v["outcome"] != "invoked")
        .collect();
    assert_eq!(
        gates.len(),
        1,
        "exactly one gate verdict line\n{all:?}\n{dbg}"
    );
    let v = gates[0].clone();
    assert_eq!(v["outcome"], "allow", "{v}\n{dbg}");
    v
}

fn first_condukt_block(env: &Env) {
    env.write_phase("continuing");
    env.pending(2);
    run(env, false).assert_block();
}

#[test]
fn clean_allow_has_no_rule_key() {
    let env = Env::new();
    env.write_phase("done");
    let o = run(&env, false);
    o.assert_exit0();
    assert!(
        o.stdout.trim().is_empty(),
        "clean allow prints nothing\n{}",
        o.dbg()
    );
    let v = the_allow_verdict(env.home(), &o.dbg());
    assert!(v.get("rule").is_none(), "clean allow has no rule: {v}");
}

#[test]
fn p_driver_unchecked_notice_is_tagged_unchecked() {
    let env = Env::new();
    let f = &env.f;
    f.register(&f.session);
    f.status_undetermined();
    f.next_none();
    f.claims_empty();
    f.circuit_continue();
    let o = run(&env, false);
    o.assert_allow();
    assert!(o.system_message().contains("UNCHECKED"), "{}", o.dbg());
    let v = the_allow_verdict(env.home(), &o.dbg());
    assert_eq!(v["rule"], json!("unchecked"), "{v}\n{}", o.dbg());
}

#[test]
fn p_condukt_bounded_allow_on_reentry_is_tagged_unchecked() {
    let env = Env::new();
    env.write_phase("continuing");
    env.write_run_state_raw("{ this is not json ");
    let o = run(&env, true);
    o.assert_exit0();
    assert!(o.stdout.contains("判定不能のまま通しました"), "{}", o.dbg());
    let v = the_allow_verdict(env.home(), &o.dbg());
    assert_eq!(v["rule"], json!("unchecked"), "{v}\n{}", o.dbg());
}

#[test]
fn p_condukt_repeat_waiver_is_tagged_repeat_waiver() {
    let env = Env::new();
    first_condukt_block(&env);
    env.pending(2);
    let o = run(&env, false);
    o.assert_exit0();
    assert!(
        o.stdout.contains("同じ指摘の2度目のため通しました"),
        "{}",
        o.dbg()
    );
    let all = usage_lines(env.home());
    let allows: Vec<&Value> = all
        .iter()
        .filter(|v| v["kind"] == "gate" && v["outcome"] == "allow")
        .collect();
    assert_eq!(allows.len(), 1, "exactly one allow verdict\n{all:?}");
    assert_eq!(allows[0]["rule"], json!("repeat-waiver"), "{}", allows[0]);
}

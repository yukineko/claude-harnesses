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

// ---- precedence: reentry-undetermined > unchecked > repeat-waiver ----------

use common::{code, parse_resolved, show, Engagement, TEST_SESSION_ID};

/// Every `gate` verdict line whose outcome is `allow`.
fn allow_lines(home: &Path) -> Vec<Value> {
    usage_lines(home)
        .into_iter()
        .filter(|v| v["kind"] == "gate" && v["outcome"] == "allow")
        .collect()
}

/// Exactly one allow verdict line; returned.
fn single_allow(home: &Path, dbg: &str) -> Value {
    let all = usage_lines(home);
    let allows = allow_lines(home);
    assert_eq!(allows.len(), 1, "exactly one allow verdict\n{all:?}\n{dbg}");
    allows[0].clone()
}

/// Run with the engagement's state dir (its owned target) instead of the
/// fixture's empty one; the later `FDE_STATE_DIR` entry overrides the default.
fn run_with_target(env: &Env, active: bool, e: &Engagement) -> stage3_p5_support::Outcome {
    let d = usage_dir(env.home());
    env.run_env(
        active,
        &[
            ("HARNESS_USAGE_DIR", d.to_str().unwrap()),
            ("FDE_STATE_DIR", e.state.path.to_str().unwrap()),
        ],
    )
}

fn driver_undetermined(env: &Env) {
    let f = &env.f;
    f.register(&f.session);
    f.status_undetermined();
    f.next_none();
    f.claims_empty();
    f.circuit_continue();
}

/// Ratified target owned by `TEST_SESSION_ID`, R1 RED only (report says 1).
fn red_target() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&out), Some(0), "RED R1: {}", show(&out));
    e
}

fn corrupt_evidence(e: &Engagement) {
    let mut hit = false;
    let mut stack = vec![e.state.path.clone()];
    while let Some(d) = stack.pop() {
        for ent in fs::read_dir(&d).unwrap().flatten() {
            let p = ent.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n == "evidence.json") {
                fs::write(&p, b"{ this is not json").unwrap();
                hit = true;
            }
        }
    }
    assert!(hit, "an evidence.json must exist after RED");
}

#[test]
fn unchecked_wins_over_repeat_waiver() {
    let env = Env::new();
    driver_undetermined(&env);
    // First stop: P-condukt blocks (the driver is only UNCHECKED, no block).
    first_condukt_block(&env);
    env.pending(2);
    // Second identical finding: waived (repeat-waiver) while the P-driver is
    // still undetermined (unchecked). Both hold; one rule is recorded.
    let o = run(&env, false);
    o.assert_exit0();
    assert!(o.stdout.contains("UNCHECKED"), "{}", o.dbg());
    assert!(
        o.stdout.contains("同じ指摘の2度目のため通しました"),
        "the waiver really happened: {}",
        o.dbg()
    );
    let v = single_allow(env.home(), &o.dbg());
    assert_eq!(v["rule"], json!("unchecked"), "{v}\n{}", o.dbg());
}

#[test]
fn reentry_undetermined_wins_over_unchecked() {
    let env = Env::for_session(TEST_SESSION_ID);
    driver_undetermined(&env);
    let e = red_target();
    corrupt_evidence(&e);
    let o = run_with_target(&env, true, &e);
    o.assert_exit0();
    assert!(
        o.stdout.contains("without a verdict (re-entry)"),
        "P-report undetermined was allowed on re-entry: {}",
        o.dbg()
    );
    assert!(
        o.stdout.contains("UNCHECKED"),
        "driver unchecked too: {}",
        o.dbg()
    );
    let v = single_allow(env.home(), &o.dbg());
    assert_eq!(v["rule"], json!("reentry-undetermined"), "{v}\n{}", o.dbg());
}

#[test]
fn reentry_undetermined_wins_over_condukt_bounded_allow() {
    let env = Env::for_session(TEST_SESSION_ID);
    env.write_phase("continuing");
    env.write_run_state_raw("{ this is not json ");
    let e = red_target();
    corrupt_evidence(&e);
    let o = run_with_target(&env, true, &e);
    o.assert_exit0();
    assert!(
        o.stdout.contains("without a verdict (re-entry)"),
        "{}",
        o.dbg()
    );
    assert!(o.stdout.contains("判定不能のまま通しました"), "{}", o.dbg());
    let v = single_allow(env.home(), &o.dbg());
    assert_eq!(v["rule"], json!("reentry-undetermined"), "{v}\n{}", o.dbg());
}

// ---- legitimate notices carry no rule ---------------------------------------

fn target_toml_path(e: &Engagement) -> std::path::PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key).join("target.toml")
}

#[test]
fn human_ratification_pending_notice_has_no_rule() {
    let env = Env::for_session(TEST_SESSION_ID);
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let p = target_toml_path(&e);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, b"ratify = \"human\"\n").unwrap();
    let o = run_with_target(&env, false, &e);
    o.assert_exit0();
    assert!(
        o.stdout.contains("an owned target needs a human"),
        "{}",
        o.dbg()
    );
    assert!(!o.stdout.contains("\"block\""), "{}", o.dbg());
    let v = single_allow(env.home(), &o.dbg());
    assert!(
        v.get("rule").is_none(),
        "a legitimate notice has no rule: {v}"
    );
}

#[test]
fn explicit_user_stop_allow_has_no_rule() {
    let env = Env::for_session(TEST_SESSION_ID);
    let e = red_target();
    env.write_transcript(&[
        Env::user_line("do the work"),
        Env::assistant_line("working"),
        Env::user_line("止めて"),
    ]);
    let o = run_with_target(&env, false, &e);
    o.assert_exit0();
    assert!(!o.stdout.contains("\"block\""), "{}", o.dbg());
    assert!(
        o.stdout.contains("the user explicitly asked to stop"),
        "the allow must come from the explicit-user-stop path\n{}",
        o.dbg()
    );
    let v = single_allow(env.home(), &o.dbg());
    assert!(
        v.get("rule").is_none(),
        "a user-stop allow has no rule: {v}"
    );
}

// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! N12 of spec fde-multisession (R4): the shared test helpers set
//! CLAUDE_CODE_SESSION_ID, because `fde begin` now refuses without a
//! determinable session id. Run:
//! `env -u CLAUDE_CODE_SESSION_ID cargo test -p fde --test multisession_support`.
//!
//! The variable is observed through its only visible effect: the `owner` that
//! `fde begin` records in owner.json. The test itself never sets the variable
//! in the process environment, so it cannot be inherited by accident.

mod common;
mod deliver_support;

use std::fs;
use std::path::Path;

use common::{
    code, parse_resolved, run_fde, run_fde_with_env, show, spec_toml, Engagement, SESSION_ID_VAR,
    TEST_SESSION_ID,
};
use serde_json::Value;

fn owner_of(e: &Engagement) -> String {
    let (_, key) = parse_resolved(&e.fde(&["resolve"]));
    let p = crate::common::target_dir_of(&e.state.path, key).join("owner.json");
    let v: Value = serde_json::from_slice(&fs::read(&p).unwrap_or_else(|err| {
        panic!("owner.json must exist after begin ({}): {err}", p.display())
    }))
    .expect("owner.json parses");
    v["owner"].as_str().expect("owner string").to_string()
}

fn fresh() -> Engagement {
    let e = Engagement::new(&[("R1", "first")]);
    fs::write(&e.spec, spec_toml("ms-support", &[("R1", "first")])).unwrap();
    e
}

#[test]
fn the_shared_helper_sets_the_session_id_for_begin() {
    let e = fresh();
    let o = run_fde(e.root(), &e.state.path, &["begin", "--spec", e.spec_str()]);
    assert_eq!(
        code(&o),
        Some(0),
        "helper-run begin must register: {}",
        show(&o)
    );
    assert_eq!(
        owner_of(&e),
        TEST_SESSION_ID,
        "owner is the helper's session id"
    );
}

#[test]
fn a_test_supplied_session_id_overrides_the_helper_default() {
    let e = fresh();
    let o = run_fde_with_env(
        e.root(),
        &e.state.path,
        &["begin", "--spec", e.spec_str()],
        &[(SESSION_ID_VAR, Path::new("sess-supplied"))],
    );
    assert_eq!(code(&o), Some(0), "begin: {}", show(&o));
    assert_eq!(owner_of(&e), "sess-supplied");
}

#[test]
fn the_engagement_and_deliver_fixtures_register_under_the_helper_id() {
    // Engagement::begin (common) and Fx::human (deliver_support) both run
    // `fde begin` through the shared helpers.
    let e = Engagement::ratified(&[("R1", "first")]);
    assert_eq!(owner_of(&e), TEST_SESSION_ID);
    let fx = deliver_support::Fx::human(&deliver_support::std_spec());
    let p = fx.target_dir().join("owner.json");
    let v: Value =
        serde_json::from_slice(&fs::read(&p).expect("owner.json after Fx::human")).unwrap();
    assert_eq!(v["owner"], TEST_SESSION_ID);
}

#[test]
fn the_helper_constants_are_what_the_cmd_relies_on() {
    assert_eq!(SESSION_ID_VAR, "CLAUDE_CODE_SESSION_ID");
    assert!(
        !TEST_SESSION_ID.trim().is_empty(),
        "the default id must be non-blank"
    );
}

// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 5 (A8 and A3 for P-condukt): the operator escapes
//! (`~/.autoflow/config.toml`, `AUTOFLOW_DISABLE=1`; names kept per D-5) and
//! the user's own explicit stop.
//!
//! Ports `crates/autoflow/tests/hook_contract.rs::{claim_config_*,
//! claim_disable_env, claim_silent_when_disabled_or_no_run_file,
//! claim_explicit_stop_*, claim_unreadable_transcript_not_stop}` and the
//! explicit-stop control of `undetermined_liveness.rs`.
//!
//! A3 here is the P-condukt half: an explicit user stop allows THIS stop
//! (a `systemMessage` is fine), is an observation of the user's instruction so
//! it is checked before the undetermined blocks, and is NOT latched into
//! `done`. `stop_intent` itself (what counts as a stop instruction) is tested by
//! `stage3_p2_p3_stop_gate.rs` / `stage3_fix1_stop_intent_string.rs`; an
//! unreadable or malformed transcript assumes no stop intent.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use serde_json::json;
use stage3_p5_support::*;

fn env_with_work() -> Env {
    let env = Env::new();
    env.write_phase("record_requested");
    env.pending(2);
    env
}

fn untouched(env: &Env) {
    assert_eq!(
        env.statuses(),
        vec![
            ("t1".to_string(), "pending".to_string()),
            ("t2".to_string(), "pending".to_string())
        ],
        "an allowed stop must leave the run alone"
    );
}

// ---- A8: AUTOFLOW_DISABLE

#[test]
fn a8_autoflow_disable_1_allows_silently_and_touches_nothing() {
    let env = env_with_work();
    let before = fs::read(env.state_path()).unwrap();
    assert_silent(&env.run_env(false, &[("AUTOFLOW_DISABLE", "1")]));
    untouched(&env);
    assert_eq!(fs::read(env.state_path()).unwrap(), before);
    // control: the same state blocks without the variable.
    env.run(false).assert_block();
}

#[test]
fn a8_only_the_value_1_disables() {
    for v in ["0", "", "true", "yes"] {
        let env = env_with_work();
        env.run_env(false, &[("AUTOFLOW_DISABLE", v)])
            .assert_block();
    }
}

#[test]
fn a8_the_escape_is_checked_before_anything_that_can_fail() {
    // Unreadable run-state AND an undetermined liveness answer: the operator
    // escape still wins, with no block and no bounded-allow log line.
    let env = Env::new();
    env.write_phase("record_requested");
    env.write_run_state_raw("{ this is not json ");
    env.lock_raw("garbage\n", 0);
    assert_silent(&env.run_env(false, &[("AUTOFLOW_DISABLE", "1")]));
    assert!(env.log_lines().is_empty());
}

#[test]
fn a8_the_escape_applies_to_reentry_too() {
    let env = env_with_work();
    assert_silent(&env.run_env(true, &[("AUTOFLOW_DISABLE", "1")]));
}

// ---- A8: ~/.autoflow/config.toml

#[test]
fn a8_enabled_false_in_config_allows_silently() {
    let env = env_with_work();
    env.write_config("enabled = false\n");
    assert_silent(&env.run(false));
    untouched(&env);
}

#[test]
fn a8_enabled_true_in_config_changes_nothing() {
    let env = env_with_work();
    env.write_config("enabled = true\n");
    env.run(false).assert_block();
}

#[test]
fn a8_an_unparseable_config_means_defaults_which_block() {
    let env = env_with_work();
    env.write_config("this is = = not [valid toml\n\u{0}\u{1}");
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#[test]
fn a8_a_wrongly_typed_config_is_unparseable_so_defaults_apply() {
    let env = env_with_work();
    env.write_config("enabled = \"no\"\n");
    env.run(false).assert_block();
}

#[test]
fn a8_state_dir_in_config_relocates_the_session_state_and_the_log() {
    let env = Env::new();
    env.write_config("state_dir = \"~/custom-state\"\n");
    let custom = env.home().join("custom-state");
    fs::create_dir_all(&custom).unwrap();
    fs::write(
        custom.join(format!("{}.json", env.session())),
        json!({"phase": "continuing"}).to_string(),
    )
    .unwrap();
    env.pending(2);
    env.run(false).assert_block();
    assert!(
        env.state_path()
            .parent()
            .is_some_and(|d| !d.join(format!("{}.json", env.session())).exists()),
        "the default state dir must not be used when state_dir is configured"
    );
    // The bounded-allow log follows the configured dir as well.
    env.write_run_state_raw("{ this is not json ");
    assert_bounded_allow(&env.run(true));
    let log = fs::read_to_string(custom.join("log.jsonl")).unwrap_or_default();
    assert!(log.contains("bounded_allow"), "log in custom dir: {log:?}");
}

#[test]
fn a8_no_condukt_run_and_a_disabled_config_are_both_silent() {
    let env = Env::new();
    env.write_phase("continuing");
    assert_silent(&env.run(false));
    let env = Env::new();
    env.write_config("enabled = false\n");
    env.pending(1);
    assert_silent(&env.run(false));
}

// ---- A3: explicit user stop

#[test]
fn a3_a_typed_stop_instruction_allows_this_stop() {
    let env = env_with_work();
    env.write_transcript(&[Env::user_line("作業を続けて"), Env::user_line("止めて")]);
    let before = fs::read(env.state_path()).unwrap();
    env.run(false).assert_allow();
    assert_eq!(fs::read(env.state_path()).unwrap(), before);
    untouched(&env);
}

#[test]
fn a3_control_an_ordinary_last_message_blocks() {
    let env = env_with_work();
    env.write_transcript(&[Env::user_line("続けて")]);
    env.run(false).assert_block();
}

#[test]
fn a3_an_askuserquestion_answer_that_ends_the_session_allows() {
    let env = env_with_work();
    let ask = json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_ask","name":"AskUserQuestion","input":{"questions":[]}}]}})
    .to_string();
    let ans = json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":"toolu_ask","content":"終了する"}]},
        "toolUseResult":{"answers":{"q":"終了する"}}})
    .to_string();
    env.write_transcript(&[ask, ans]);
    env.run(false).assert_allow();
    untouched(&env);
}

#[test]
fn a3_the_explicit_stop_is_not_latched() {
    let env = env_with_work();
    env.write_transcript(&[Env::user_line("止めて")]);
    env.run(false).assert_allow();
    assert_ne!(env.phase().as_deref(), Some("done"));

    // The user keeps working: a later ordinary message.
    env.write_transcript(&[
        Env::user_line("止めて"),
        Env::user_line("やっぱり続きをお願いします"),
    ]);
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#[test]
fn a3_an_explicit_stop_wins_over_an_undetermined_run_state() {
    let env = Env::new();
    env.write_phase("record_requested");
    env.write_run_state_raw("{ this is not json ");
    env.write_transcript(&[Env::user_line("止めて")]);
    env.run(false).assert_allow();
}

#[test]
fn a3_an_explicit_stop_wins_over_an_undetermined_liveness_answer() {
    let env = env_with_work();
    env.lock_raw("garbage not json\n", 0);
    env.write_transcript(&[
        Env::user_line("continue with the backlog"),
        Env::assistant_line("working on it"),
        Env::user_line("ok, please stop for now"),
    ]);
    env.run(false).assert_allow();
}

#[test]
fn a3_a_malformed_transcript_assumes_no_stop_intent() {
    let env = env_with_work();
    fs::write(&env.f.transcript, "{ not json\n止めて\n\u{0}\u{1}\n").unwrap();
    let o = env.run(false);
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#[test]
fn a3_an_unreadable_transcript_assumes_no_stop_intent() {
    let env = env_with_work();
    env.write_transcript(&[Env::user_line("止めて")]);
    fs::set_permissions(&env.f.transcript, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(
        fs::read_to_string(&env.f.transcript).is_err(),
        "premise: the transcript must really be unreadable (running as root?)"
    );
    let o = env.run(false);
    fs::set_permissions(&env.f.transcript, fs::Permissions::from_mode(0o644)).unwrap();
    o.assert_block();
    assert!(o.reason().contains("/condukt"), "{}", o.dbg());
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (memory audit 2026-12-13, rule no-repeated-wait-messages; user ruling
//! 2026-11-30): never emit the same status message twice. Observed at HEAD: a
//! second Stop of the same session whose final assistant text is byte-identical
//! to the previous Stop's final text is accepted (clean, empty stdout).
//!
//! Desired: that second Stop is a block whose reason mentions the repeat.
//! The deterministic subset pinned here is EXACT equality of consecutive
//! final texts within one session. The owner crate is a decision for the
//! implementer (the test lives in answerlang only because it already owns the
//! Stop transcript reader and the `Env` harness).
//!
//! CONTROLS (pass today): the first Stop is clean; a second Stop with a
//! different text is clean.
//!
//! DOES NOT PROVE: near-duplicate wording, repeats across sessions, repeats
//! separated by an intervening different message, short messages.

mod common;
use common::*;

fn ja_env() -> Env {
    let env = Env::new();
    env.write_config(JA_CONFIG);
    env
}

#[test]
fn controls_first_stop_and_changed_text_are_clean() {
    let env = ja_env();
    let t1 = env.answer_transcript("t1.jsonl", &ja(120));
    let o1 = env.stop("s-rep", Some(&t1), false);
    assert!(o1.is_empty(), "first stop must be clean: {}", o1.stdout);
    let t2 = env.answer_transcript("t2.jsonl", &ja(150));
    let o2 = env.stop("s-rep", Some(&t2), false);
    assert!(o2.is_empty(), "a changed text must be clean: {}", o2.stdout);
}

#[test]
#[ignore = "RED(7c3d1d3f): identical repeated Stop final text must block"]
fn identical_consecutive_final_text_is_blocked() {
    let env = ja_env();
    let t1 = env.answer_transcript("t1.jsonl", &ja(120));
    let o1 = env.stop("s-rep2", Some(&t1), false);
    assert!(o1.is_empty(), "first stop must be clean: {}", o1.stdout);
    let t2 = env.answer_transcript("t2.jsonl", &ja(120));
    let o2 = env.stop("s-rep2", Some(&t2), false);
    assert!(
        o2.is_block(),
        "identical repeated final message must block (ruling 2026-11-30): {}",
        o2.stdout
    );
}

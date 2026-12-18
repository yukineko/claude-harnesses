// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t11 R2: 課題の種類が existing/new/legacy/web と明示された spec は、現 epoch で
//! GREEN を持つ smoke 要件が無ければ report / verify が 1、stall も未完了扱い。
//! type: harness と type 無しは従来どおり（type 無しは report と完了レビュー entry に
//! 「起動確認: 課題の種類が無いので smoke を要求していない」）。
//! target.toml の `[smoke] required = false` で外せ、不正値・未知キーは exit 2。
//!
//! 実装者とは別の独立したテスト作者が書く。実装をこのテストに合わせる（緩めない）。
//!
//! 台帳は `Ch::seed` で直接書く（`fde evidence` は呼ばない）。「control」と書いた
//! テストは今の挙動が変わらないことを固定する（実装前から通る）。
//!
//! Run: `cargo test -p fde --test t11_r2_completion`

mod change_support;
mod common;
mod deliver_support;
mod t11_completion_support;

use std::process::Output;

use common::{code, show, stdout};
use t11_completion_support::*;

fn assert_code(o: &Output, want: i32, what: &str) {
    assert_eq!(code(o), Some(want), "{what}: {}", show(o));
}

/// verify と report は同じ判定でなければならない。
fn assert_both(ch: &change_support::Ch, want: i32, what: &str) {
    assert_code(&ch.report(), want, &format!("{what} (report)"));
    assert_code(&ch.verify(), want, &format!("{what} (evidence verify)"));
}

fn says_smoke_green_missing(o: &Output) -> bool {
    let t = both(o);
    t.contains("smoke") && t.contains("GREEN")
}

fn reads_not_stalled(o: &Output) -> bool {
    let t = stdout(o);
    t.contains("\"stalled\": false") || t.contains("\"stalled\":false")
}

// ---------------------------------------------------------------- type: new

#[test]
fn new_without_smoke_requirement_is_not_complete() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    let r = ch.report();
    assert_code(&r, 1, "type: new, only a normal requirement RED->GREEN");
    assert!(
        says_smoke_green_missing(&r),
        "stderr says the smoke GREEN is missing: {}",
        show(&r)
    );
}

#[test]
fn new_with_smoke_red_green_is_complete() {
    let ch = target(&["R1", "R2"], Some("new"), &["R2"]);
    ch.done("R1", "a");
    ch.done("R2", "b");
    assert_both(&ch, 0, "type: new with a smoke requirement RED->GREEN");
}

#[test]
fn new_with_smoke_red_only_is_not_complete() {
    let ch = target(&["R1", "R2"], Some("new"), &["R2"]);
    ch.done("R1", "a");
    ch.red("R2", "b");
    assert_code(&ch.report(), 1, "smoke requirement has RED but no GREEN");
}

#[test]
fn new_with_smoke_pass_only_is_not_complete() {
    let ch = target(&["R1", "R2"], Some("new"), &["R2"]);
    ch.done("R1", "a");
    ch.seed("pass", "R2", &ch.cmd("b"));
    assert_both(&ch, 1, "a smoke requirement with PASS only never completes");
}

#[test]
fn existing_requires_the_smoke_green() {
    let ch = target(&["R1"], Some("existing"), &[]);
    ch.done("R1", "a");
    assert_code(
        &ch.report(),
        1,
        "type: existing without a smoke requirement",
    );
}

#[test]
fn web_requires_the_smoke_green() {
    let ch = target(&["R1"], Some("web"), &[]);
    ch.done("R1", "a");
    assert_code(&ch.report(), 1, "type: web without a smoke requirement");
}

#[test]
fn evidence_verify_agrees_with_report_for_new_without_smoke() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    let v = ch.verify();
    assert_code(&v, 1, "evidence verify: type: new, no smoke GREEN");
    assert!(
        says_smoke_green_missing(&v),
        "verify names the missing smoke GREEN: {}",
        show(&v)
    );
}

// ---------------------------------------------------------------- stall

#[test]
fn stall_does_not_treat_new_without_smoke_green_as_complete() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    let s = stall(&ch);
    assert!(
        !(code(&s) == Some(0) && reads_not_stalled(&s)),
        "stall must not read a target lacking the smoke GREEN as complete: {}",
        show(&s)
    );
}

#[test]
fn stall_control_new_with_smoke_green_is_complete() {
    let ch = target(&["R1", "R2"], Some("new"), &["R2"]);
    ch.done("R1", "a");
    ch.done("R2", "b");
    let s = stall(&ch);
    assert_code(&s, 0, "stall of a complete type: new target");
    assert!(reads_not_stalled(&s), "not stalled: {}", show(&s));
}

// ---------------------------------------------------------------- unchanged paths

#[test]
fn control_harness_without_smoke_is_complete() {
    let ch = target(&["R1"], Some("harness"), &[]);
    ch.done("R1", "a");
    assert_both(&ch, 0, "type: harness needs no smoke");
}

#[test]
fn no_type_without_smoke_is_complete_and_report_says_so() {
    let ch = target(&["R1"], None, &[]);
    ch.done("R1", "a");
    let r = ch.report();
    assert_code(&r, 0, "no type assumption, all RED->GREEN");
    assert!(
        both(&r).contains(NO_TYPE_LINE),
        "report carries the no-type line: {}",
        show(&r)
    );
}

#[test]
fn no_type_verify_is_also_zero() {
    let ch = target(&["R1"], None, &[]);
    ch.done("R1", "a");
    assert_code(&ch.verify(), 0, "evidence verify, no type assumption");
}

#[test]
fn control_typed_spec_report_does_not_print_the_no_type_line() {
    let ch = target(&["R1"], Some("harness"), &[]);
    ch.done("R1", "a");
    let r = ch.report();
    assert!(
        !both(&r).contains(NO_TYPE_LINE),
        "a typed spec never says it has no type: {}",
        show(&r)
    );
}

#[test]
fn no_type_review_entry_carries_the_same_line() {
    let ch = target(&["R1"], None, &[]);
    ch.done("R1", "a");
    let ow = recording_overwatch();
    let r = report_with_overwatch(&ch, &ow);
    assert_code(&r, 0, "report 0");
    let es = ow.entries("fde-deliver");
    assert_eq!(es.len(), 1, "exactly one review entry: {}", show(&r));
    assert!(
        es[0].text().contains(NO_TYPE_LINE),
        "the review entry carries the no-type line: {}",
        es[0].text()
    );
}

#[test]
fn control_typed_review_entry_does_not_carry_the_no_type_line() {
    let ch = target(&["R1"], Some("harness"), &[]);
    ch.done("R1", "a");
    let ow = recording_overwatch();
    let r = report_with_overwatch(&ch, &ow);
    assert_code(&r, 0, "report 0");
    let es = ow.entries("fde-deliver");
    assert_eq!(es.len(), 1, "exactly one review entry");
    assert!(
        !es[0].text().contains(NO_TYPE_LINE),
        "typed spec: no no-type line in the entry: {}",
        es[0].text()
    );
}

// ---------------------------------------------------------------- [smoke] in target.toml

#[test]
fn smoke_required_false_lets_new_complete_without_a_smoke_requirement() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nrequired = false\n");
    assert_both(&ch, 0, "type: new with [smoke] required = false");
}

#[test]
fn smoke_required_true_still_requires_it() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nrequired = true\n");
    assert_both(&ch, 1, "[smoke] required = true changes nothing");
}

#[test]
fn smoke_required_must_be_a_bool() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nrequired = \"no\"\n");
    assert_code(&ch.report(), 2, "[smoke] required = \"no\"");
}

#[test]
fn smoke_unknown_key_is_undetermined() {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nother = 1\n");
    assert_code(&ch.report(), 2, "[smoke] other = 1");
}

#[test]
fn smoke_bad_value_is_undetermined_even_for_a_complete_harness_spec() {
    // 不正な値は type に関わらず判定不能（黙って無視して 0 にしない）。
    let ch = target(&["R1"], Some("harness"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nrequired = \"no\"\n");
    assert_code(&ch.report(), 2, "bad [smoke] value with type: harness");
}

// ---------------------------------------------------------------- type doubts

// `fde begin` now refuses a bad `type:` at registration (exit 2,
// `begin_type_refusal`), so these specs can no longer be registered as-is
// (ff353353). To keep judging the REPORT path, register a valid spec, then
// replace it with the bad one and re-ratify (fingerprint matches again), so
// only the type doubt remains for `fde report`.
fn ratified_then_retyped(bad: &change_support::Spec) -> change_support::Ch {
    let ch = target(&["R1"], Some("new"), &[]);
    ch.done("R1", "a");
    ch.set_spec(bad);
    assert_code(&ch.ratify(), 0, "premise: re-ratify the edited spec");
    ch
}

#[test]
fn unknown_type_value_is_undetermined() {
    let ch = ratified_then_retyped(&spec(&["R1"], Some("banana"), &[]));
    let out = ch.report();
    assert_code(&out, 2, "type: banana");
    assert!(show(&out).contains("banana"), "{}", show(&out));
}

#[test]
fn two_type_assumptions_are_undetermined() {
    let ch = ratified_then_retyped(
        &spec(&["R1"], Some("new"), &[]).add_assumption("A3", "type: harness"),
    );
    let out = ch.report();
    assert_code(&out, 2, "two type assumptions");
    assert!(
        show(&out).contains("2 `type:` assumptions"),
        "{}",
        show(&out)
    );
}

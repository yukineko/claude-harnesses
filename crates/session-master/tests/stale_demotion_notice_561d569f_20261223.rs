#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 561d569f: a session that was demoted by a takeover and later
//! became master again by ELECTION (the taker left) must not be told on its
//! next prompt that it was demoted.
//!
//! DOES NOT PROVE: the takeover-back path (covered by
//! takeover_followup_notice_20261222), nor wording of the notice.
mod support;
use serde_json::json;
use support::*;

const NOW: i64 = T0 + 5;
const TAKER: &str = "sess-taker-9b21";
const WHY: &str = "zz-unique-reason-561d";

fn prompt_context(sb: &Sandbox, session: &str, now: i64) -> String {
    let payload = json!({
        "session_id": session,
        "cwd": sb.repo.to_str().unwrap(),
        "hook_event_name": "UserPromptSubmit",
        "prompt": "hello"
    });
    let o = sb.run_with(
        &["hook", "prompt"],
        &now.to_string(),
        &[],
        Some(&payload.to_string()),
    );
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    o.json()["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext")
        .to_string()
}

/// A (master) is taken over by TAKER.
fn taken_over() -> Sandbox {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register(TAKER, T0 + 1).code, 0);
    let o = sb.sm(&["takeover", "--reason", WHY], TAKER, NOW);
    assert_eq!(o.code, 0, "takeover: {} {}", o.stdout, o.stderr);
    assert_eq!(o.json()["taken_over"], true, "{}", o.stdout);
    sb
}

#[test]
fn control_demoted_session_sees_notice_exactly_once() {
    let sb = taken_over();
    let first = prompt_context(&sb, "A", NOW + 1);
    assert!(first.contains(WHY), "demoted A must see the notice: {first}");
    let second = prompt_context(&sb, "A", NOW + 2);
    assert!(!second.contains(WHY), "notice must be one-shot: {second}");
}

#[test]
fn re_elected_master_prompt_has_no_stale_demotion_notice() {
    let sb = taken_over();
    let o = sb.sm(&["leave"], TAKER, NOW + 1);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let ctx = prompt_context(&sb, "A", NOW + 2);
    assert_eq!(sb.role("A", NOW + 3).code, 0, "precondition: A is master");
    assert!(
        !ctx.contains(WHY) && !ctx.contains(TAKER),
        "re-promoted master A is shown a stale demotion notice: {ctx}"
    );
}

#[test]
fn re_elected_via_role_then_prompt_has_no_stale_demotion_notice() {
    let sb = taken_over();
    let o = sb.sm(&["leave"], TAKER, NOW + 1);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_eq!(sb.role("A", NOW + 2).code, 0, "precondition: A is master");
    let ctx = prompt_context(&sb, "A", NOW + 3);
    assert!(
        !ctx.contains(WHY) && !ctx.contains(TAKER),
        "re-promoted master A is shown a stale demotion notice: {ctx}"
    );
}

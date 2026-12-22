#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! F-stale-notice: a session that is master again must not be told, on its
//! next prompt, that it was demoted by an earlier takeover.
//!
//! DOES NOT PROVE: whether the stale notice may resurface after a LATER
//! demotion, or anything about the other roles' notices.
mod support;
use serde_json::json;
use support::*;

const NOW: i64 = T0 + 5;
const TAKER: &str = "sess-taker-7f3a";
const WHY: &str = "zz-unique-reason-41c9";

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

fn takeover(sb: &Sandbox, session: &str, reason: &str, now: i64) {
    let o = sb.sm(&["takeover", "--reason", reason], session, now);
    assert_eq!(o.code, 0, "takeover: {} {}", o.stdout, o.stderr);
    assert_eq!(o.json()["taken_over"], true, "{}", o.stdout);
}

/// A (master, registered first) is taken over by TAKER.
fn taken_over() -> Sandbox {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register(TAKER, T0 + 1).code, 0);
    takeover(&sb, TAKER, WHY, NOW);
    sb
}

fn assert_no_notice_for_master(sb: &Sandbox, now: i64) {
    assert_eq!(sb.role("A", now).code, 0, "precondition: A is master again");
    let ctx = prompt_context(sb, "A", now + 1);
    assert_eq!(sb.role("A", now + 2).code, 0, "A must still be master");
    assert!(
        !ctx.contains(WHY) && !ctx.contains(TAKER),
        "master A is told about its old demotion: {ctx}"
    );
}

#[test]
#[ignore = "backlog 561d569f: RED: takeover の古い降格通知が master 復帰後にも出る"]
fn f_stale_notice_after_taker_leaves() {
    let sb = taken_over();
    let o = sb.sm(&["leave"], TAKER, NOW + 1);
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_no_notice_for_master(&sb, NOW + 2);
}

#[test]
fn f_stale_notice_after_taking_over_back() {
    let sb = taken_over();
    takeover(&sb, "A", "second-takeover-back", NOW + 1);
    assert_no_notice_for_master(&sb, NOW + 2);
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract items 2-8 of the git-hook join (2026-12-13): `session-master git-hook
//! <pre-commit|pre-push>` registers the calling session (identified by env
//! CLAUDE_CODE_SESSION_ID) and, at pre-push, refuses members.
//!
//! Black-box only. Not covered here: item 8's real `drain --push-only` -> git push
//! -> hook chain (only "a master calling pre-push exits 0" is observed), and the
//! .githooks wiring (see scripts/test_session_master_githook_wiring.py).
mod support;
use serde_json::Value;
use std::path::PathBuf;
use support::*;

const SID: &str = "CLAUDE_CODE_SESSION_ID";

fn hook(sb: &Sandbox, which: &str, session: Option<&str>, now: i64) -> Out {
    let repo = sb.repo.to_str().unwrap().to_string();
    let args = ["git-hook", which, "--cwd", repo.as_str()];
    match session {
        Some(s) => sb.run_with(&args, &now.to_string(), &[(SID, s)], None),
        None => sb.run_with(&args, &now.to_string(), &[], None),
    }
}

fn sessions(st: &Value) -> Vec<String> {
    st["members"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| s["session"].as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn pending_pushes_from(st: &Value, session: &str) -> usize {
    st["queue"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "push" && i["status"] == "pending" && i["requester"] == session)
        .count()
}

fn state_file(sb: &Sandbox) -> PathBuf {
    let groups = sb.home.join("sm").join("groups");
    for e in std::fs::read_dir(&groups).unwrap() {
        let p = e.unwrap().path().join("state.json");
        if p.exists() {
            return p;
        }
    }
    panic!("no state.json under {}", groups.display());
}

// ---- control: existing behaviour is unchanged (passes before the feature) ----

#[test]
fn gj_control_register_and_status_still_work() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register("B", T0 + 1).code, 0);
    let st = sb.status("B", T0 + 2);
    assert_eq!(st["master"]["session"], "A");
    assert_eq!(sessions(&st).len(), 2, "{st}");
}

// ---- item 2 ----

#[test]
fn gj_2_no_session_id_exits_0_and_registers_nothing() {
    let sb = Sandbox::new();
    for which in ["pre-commit", "pre-push"] {
        let o = hook(&sb, which, None, T0);
        assert_eq!(o.code, 0, "{which}: stderr {}", o.stderr);
    }
    let o = hook(&sb, "pre-push", Some(""), T0);
    assert_eq!(o.code, 0, "empty session id counts as none: {}", o.stderr);
    let st = sb.status("probe", T0 + 1);
    assert!(sessions(&st).is_empty(), "nothing may be registered: {st}");
    assert!(st["master"].is_null(), "{st}");
}

// ---- items 3 / election ----

#[test]
fn gj_3_session_id_registers_and_first_joiner_is_master() {
    let sb = Sandbox::new();
    let o = hook(&sb, "pre-commit", Some("A"), T0);
    assert_eq!(o.code, 0, "{}", o.stderr);
    let st = sb.status("A", T0 + 1);
    assert_eq!(sessions(&st), vec!["A".to_string()], "{st}");
    assert_eq!(st["master"]["session"], "A", "{st}");
}

#[test]
fn gj_3_second_joiner_is_member_and_join_is_idempotent() {
    let sb = Sandbox::new();
    assert_eq!(hook(&sb, "pre-commit", Some("A"), T0).code, 0);
    assert_eq!(hook(&sb, "pre-commit", Some("B"), T0 + 1).code, 0);
    assert_eq!(hook(&sb, "pre-commit", Some("B"), T0 + 2).code, 0);
    let st = sb.status("A", T0 + 3);
    assert_eq!(st["master"]["session"], "A", "{st}");
    let mut s = sessions(&st);
    s.sort();
    assert_eq!(s, vec!["A".to_string(), "B".to_string()], "{st}");
    assert_eq!(sb.role("B", T0 + 3).stdout.trim(), "member");
}

#[test]
fn gj_3_pre_push_also_registers() {
    let sb = Sandbox::new();
    let o = hook(&sb, "pre-push", Some("A"), T0);
    assert_eq!(
        o.code, 0,
        "first joiner is master, push allowed: {}",
        o.stderr
    );
    let st = sb.status("A", T0 + 1);
    assert_eq!(st["master"]["session"], "A", "{st}");
}

// ---- item 4 ----

#[test]
fn gj_4_pre_commit_never_blocks_a_member() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    let o = hook(&sb, "pre-commit", Some("B"), T0 + 1);
    assert_eq!(o.code, 0, "{}", o.stderr);
}

#[test]
fn gj_4_pre_commit_join_failure_is_warning_only() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    std::fs::write(state_file(&sb), "{ not json").unwrap();
    let o = hook(&sb, "pre-commit", Some("B"), T0 + 1);
    assert_eq!(o.code, 0, "pre-commit must not block on join failure");
    assert!(
        !o.stderr.trim().is_empty(),
        "the failure must be surfaced on stderr"
    );
}

// ---- item 5 ----

#[test]
fn gj_5_master_pre_push_exits_0() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    let o = hook(&sb, "pre-push", Some("A"), T0 + 1);
    assert_eq!(o.code, 0, "{}", o.stderr);
}

// ---- item 6 ----

#[test]
fn gj_6_member_pre_push_refused_names_master_and_queues_one_push() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("MASTER-A", T0).code, 0);
    let o = hook(&sb, "pre-push", Some("MEMBER-B"), T0 + 1);
    assert_ne!(o.code, 0, "member push must be refused");
    assert!(
        o.stderr.contains("MASTER-A"),
        "must name the master: {}",
        o.stderr
    );
    let st = sb.status("MASTER-A", T0 + 2);
    assert_eq!(pending_pushes_from(&st, "MEMBER-B"), 1, "{st}");
    // second call: still refused, no duplicate request.
    let o2 = hook(&sb, "pre-push", Some("MEMBER-B"), T0 + 3);
    assert_ne!(o2.code, 0);
    let st = sb.status("MASTER-A", T0 + 4);
    assert_eq!(
        pending_pushes_from(&st, "MEMBER-B"),
        1,
        "no duplicate: {st}"
    );
    assert_eq!(pending_pushes_from(&st, "MASTER-A"), 0, "{st}");
}

// ---- item 7 ----

#[test]
fn gj_7_corrupt_state_pre_push_is_restrictive() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    std::fs::write(state_file(&sb), "{ not json").unwrap();
    for who in ["A", "B"] {
        let o = hook(&sb, "pre-push", Some(who), T0 + 1);
        assert_ne!(o.code, 0, "{who}: undeterminable must refuse");
        assert!(
            !o.stderr.trim().is_empty() && !o.stderr.contains("usage:"),
            "a real reason (not usage text) must be given: {}",
            o.stderr
        );
    }
}

#[test]
fn gj_7_unresolvable_git_dir_pre_push_is_restrictive() {
    let sb = Sandbox::new();
    let o = sb.run_with(
        &["git-hook", "pre-push", "--cwd", sb.home.to_str().unwrap()],
        &T0.to_string(),
        &[(SID, "A")],
        None,
    );
    assert_ne!(o.code, 0, "{}", o.stderr);
    assert!(
        !o.stderr.contains("usage:"),
        "must be a real refusal, not usage text: {}",
        o.stderr
    );
}

// ---- item 8 (as far as black-box allows) ----

#[test]
fn gj_8_master_env_with_push_only_session_still_passes() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    // the master's own background push inherits its CLAUDE_CODE_SESSION_ID
    let o = hook(&sb, "pre-push", Some("A"), T0 + 5);
    assert_eq!(o.code, 0, "{}", o.stderr);
}

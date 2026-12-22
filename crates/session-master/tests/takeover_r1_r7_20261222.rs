#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `session-master takeover`, R1-R7 of docs/specs/session-master-takeover.md.
//!
//! DOES NOT PROVE: that the user really asked for the takeover (`reason` is
//! self-declared); that the old master's process is stopped (it is not meant
//! to be); atomicity against a takeover racing a `next` / a drain that starts
//! after the refusal checks. `previous: null` and takeover while the master is
//! dead/expired are not pinned: the spec does not say whether election runs
//! first.
mod support;
use serde_json::{json, Value};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use support::*;

const NOW: i64 = T0 + 5;
const REASON: &str = "user asked: background master cannot be opened";

fn takeover(sb: &Sandbox, session: &str, reason: &str, now: i64) -> Out {
    sb.sm(&["takeover", "--reason", reason], session, now)
}

fn assert_taken(o: &Out, me: &str, previous: &str) {
    assert_eq!(o.code, 0, "stdout {} stderr {}", o.stdout, o.stderr);
    assert_eq!(
        o.json(),
        json!({"master": me, "previous": previous, "taken_over": true})
    );
}

/// The single group dir the sandbox created (holds state.json and the locks).
fn group_dir(sb: &Sandbox) -> PathBuf {
    let dirs: Vec<PathBuf> = std::fs::read_dir(sb.home.join("sm").join("groups"))
        .expect("groups dir")
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    dirs.into_iter().next().unwrap()
}

fn state_bytes(sb: &Sandbox) -> String {
    std::fs::read_to_string(group_dir(sb).join("state.json")).unwrap()
}

fn state_json(sb: &Sandbox) -> Value {
    serde_json::from_str(&state_bytes(sb)).unwrap()
}

/// Master = A, member = B, both heartbeats current at NOW (so that a touch of
/// the caller at NOW changes nothing).
fn group_at_now() -> Sandbox {
    let sb = Sandbox::new();
    sb.master_and_member();
    assert_eq!(sb.sm(&["heartbeat"], "A", NOW).code, 0);
    assert_eq!(sb.sm(&["heartbeat"], "B", NOW).code, 0);
    sb
}

/// Exit 1, a reason on stderr, state untouched.
fn assert_refused(sb: &Sandbox, o: &Out, before: &str) {
    assert_eq!(o.code, 1, "stdout {} stderr {}", o.stdout, o.stderr);
    assert!(!o.stderr.trim().is_empty(), "stderr must carry the reason");
    let after: Value = state_json(sb);
    let before: Value = serde_json::from_str(before).unwrap();
    assert_eq!(after, before, "a refused takeover must change nothing");
}

fn flock_exclusive(path: &Path) -> std::fs::File {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    // SAFETY: flock on a valid, owned fd; released when the File drops.
    let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(rc, 0, "test could not take the lock");
    f
}

/// A real process standing in for a live, idle master.
struct LiveProc(Child);

impl LiveProc {
    fn new() -> LiveProc {
        LiveProc(Command::new("sleep").arg("600").spawn().expect("sleep"))
    }
}

impl Drop for LiveProc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// ---- R1 ----

#[test]
fn r1_member_takes_over_from_live_master() {
    let sb = Sandbox::new();
    sb.master_and_member();
    assert_eq!(sb.role("B", NOW).code, 1);
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
    let st = sb.status("B", NOW);
    assert_eq!(st["master"]["session"], "B", "{st}");
    assert_eq!(state_json(&sb)["promoted_at"], NOW);
    assert_eq!(sb.role("B", NOW).code, 0);
    assert_eq!(sb.role("A", NOW).code, 1);
}

#[test]
fn r1_takes_over_from_idle_master_whose_process_is_alive() {
    let sb = Sandbox::new();
    let proc_a = LiveProc::new();
    let pid = proc_a.0.id().to_string();
    let o = sb.run_with(
        &[
            "register",
            "--session",
            "A",
            "--cwd",
            sb.repo.to_str().unwrap(),
        ],
        &T0.to_string(),
        &[("SESSION_MASTER_OWNER_PID", &pid)],
        None,
    );
    assert_eq!(o.code, 0, "{}", o.stderr);
    let later = T0 + 10_000;
    assert_eq!(sb.register("B", later).code, 0);
    // precondition: far past the TTL, the live process still keeps the role
    assert_eq!(sb.role("B", later).code, 1);
    assert_taken(&takeover(&sb, "B", REASON, later), "B", "A");
    assert_eq!(sb.role("B", later + 1).code, 0);
    assert_eq!(sb.role("A", later + 1).code, 1);
}

#[test]
fn r1_unregistered_session_is_registered_and_takes_over() {
    let sb = Sandbox::new();
    sb.master_and_member();
    assert_taken(&takeover(&sb, "C", REASON, NOW), "C", "A");
    let st = sb.status("C", NOW);
    assert_eq!(st["master"]["session"], "C", "{st}");
    assert!(
        st["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["session"] == "C" && m["role"] == "master"),
        "{st}"
    );
}

#[test]
fn r1_pending_queue_item_does_not_block_takeover() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.sm(
        &["request", "--kind", "push", "--command", "git push"],
        "B",
        NOW,
    );
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
}

// ---- R2 ----

#[test]
fn r2_takeover_is_recorded_and_shown_in_status() {
    let sb = Sandbox::new();
    sb.master_and_member();
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
    let want = json!([{"from": "A", "to": "B", "at": NOW, "reason": REASON}]);
    assert_eq!(state_json(&sb)["takeovers"], want);
    assert_eq!(sb.status("B", NOW)["takeovers"], want);
}

#[test]
fn r2_only_the_newest_20_takeovers_are_kept() {
    let sb = Sandbox::new();
    sb.master_and_member();
    for i in 0..25 {
        let (me, prev) = if i % 2 == 0 { ("B", "A") } else { ("A", "B") };
        let o = takeover(&sb, me, &format!("reason-{i}"), NOW + i);
        assert_taken(&o, me, prev);
    }
    let want: Vec<String> = (5..25).map(|i| format!("reason-{i}")).collect();
    for v in [state_json(&sb), sb.status("B", NOW + 25)] {
        let got: Vec<String> = v["takeovers"]
            .as_array()
            .expect("takeovers array")
            .iter()
            .map(|t| t["reason"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(got, want);
    }
}

// ---- R3 ----

#[test]
fn r3a_missing_or_blank_reason_is_refused() {
    let sb = group_at_now();
    let before = state_bytes(&sb);
    let o = sb.sm(&["takeover"], "B", NOW);
    assert_refused(&sb, &o, &before);
    for blank in ["", "   ", " \t\n "] {
        let o = takeover(&sb, "B", blank, NOW);
        assert_refused(&sb, &o, &before);
    }
    // control: the same call with a real reason succeeds
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
}

#[test]
fn r3b_in_progress_item_refuses_and_names_the_item() {
    let sb = group_at_now();
    let o = sb.sm(
        &["request", "--kind", "push", "--command", "git push"],
        "B",
        NOW,
    );
    assert_eq!(o.code, 0, "{}", o.stderr);
    let v = sb.sm(&["next"], "A", NOW).json();
    let id = v["item"]["id"].as_str().expect("item id").to_string();
    let before = state_bytes(&sb);
    let o = takeover(&sb, "B", REASON, NOW);
    assert_refused(&sb, &o, &before);
    assert!(o.stderr.contains(&id), "stderr {:?} lacks {id}", o.stderr);
    // control: once completed, takeover succeeds
    let c = sb.sm(&["complete", &id, "--outcome", "ok"], "A", NOW);
    assert_eq!(c.code, 0, "{}", c.stderr);
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
}

#[test]
fn r3c_held_drain_lock_refuses() {
    let sb = group_at_now();
    let before = state_bytes(&sb);
    let held = flock_exclusive(&group_dir(&sb).join("drain.lock"));
    let o = takeover(&sb, "B", REASON, NOW);
    assert_refused(&sb, &o, &before);
    // control: released (the file stays behind) => succeeds
    drop(held);
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
}

// ---- R4 ----

#[test]
fn r4_unreadable_state_is_undetermined_and_left_as_is() {
    let sb = group_at_now();
    let path = group_dir(&sb).join("state.json");
    let good = state_bytes(&sb);
    std::fs::write(&path, "{ not json").unwrap();
    let o = takeover(&sb, "B", REASON, NOW);
    assert_eq!(o.code, 2, "stdout {} stderr {}", o.stdout, o.stderr);
    assert!(!o.stderr.trim().is_empty());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    // control: with a readable state the same call succeeds
    std::fs::write(&path, good).unwrap();
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
}

#[test]
fn r4_unobtainable_state_lock_is_undetermined() {
    let sb = group_at_now();
    let before = state_bytes(&sb);
    let held = flock_exclusive(&group_dir(&sb).join("lock"));
    let o = takeover(&sb, "B", REASON, NOW);
    assert_eq!(o.code, 2, "stdout {} stderr {}", o.stdout, o.stderr);
    assert!(!o.stderr.trim().is_empty());
    assert_eq!(state_bytes(&sb), before);
    drop(held);
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
}

// ---- R5 ----

#[test]
fn r5_master_takeover_is_a_no_op() {
    let sb = group_at_now();
    let before = state_json(&sb);
    let o = takeover(&sb, "A", REASON, NOW);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(
        o.json(),
        json!({"master": "A", "previous": "A", "taken_over": false})
    );
    assert_eq!(state_json(&sb), before);
}

#[test]
fn r5_repeated_takeover_is_not_recorded_twice() {
    let sb = Sandbox::new();
    sb.master_and_member();
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
    let o = takeover(&sb, "B", "again", NOW + 1);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert_eq!(
        o.json(),
        json!({"master": "B", "previous": "B", "taken_over": false})
    );
    assert_eq!(state_json(&sb)["takeovers"].as_array().unwrap().len(), 1);
    assert_eq!(state_json(&sb)["promoted_at"], NOW);
}

// ---- R6 ----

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

fn old_master_and_taker() -> Sandbox {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register(TAKER, T0 + 1).code, 0);
    assert_taken(&takeover(&sb, TAKER, WHY, NOW), TAKER, "A");
    sb
}

#[test]
fn r6_next_prompt_of_old_master_names_taker_and_reason() {
    let sb = old_master_and_taker();
    let ctx = prompt_context(&sb, "A", NOW + 1);
    assert!(ctx.contains(TAKER), "{ctx}");
    assert!(ctx.contains(WHY), "{ctx}");
}

#[test]
fn r6_notice_survives_other_calls_before_the_next_prompt() {
    let sb = old_master_and_taker();
    assert_eq!(sb.sm(&["heartbeat"], "A", NOW + 1).code, 0);
    assert_eq!(sb.role("A", NOW + 2).code, 1);
    sb.status("A", NOW + 3);
    sb.gate_bash("A", &sb.repo, "ls", NOW + 4);
    let ctx = prompt_context(&sb, "A", NOW + 5);
    assert!(ctx.contains(TAKER), "{ctx}");
    assert!(ctx.contains(WHY), "{ctx}");
}

// ---- R7 ----

fn assert_still_member(sb: &Sandbox, now: i64) {
    let r = sb.role("A", now);
    assert_eq!(r.code, 1, "old master is master again: {}", r.stdout);
    assert_eq!(r.stdout.trim(), "member");
    let st = sb.status("A", now);
    assert_eq!(st["master"]["session"], "B", "{st}");
}

#[test]
fn r7_live_old_master_does_not_get_the_role_back() {
    let sb = Sandbox::new();
    sb.master_and_member();
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
    for (i, sub) in ["heartbeat", "register", "heartbeat"].iter().enumerate() {
        let now = NOW + 1 + i as i64;
        let o = sb.sm(&[sub], "A", now);
        assert_eq!(o.code, 0, "{sub}: {}", o.stderr);
        assert_still_member(&sb, now);
    }
    prompt_context(&sb, "A", NOW + 10);
    assert_still_member(&sb, NOW + 11);
    let o = sb.gate_bash("A", &sb.repo, "session-master next", NOW + 12);
    assert!(
        is_deny(&o),
        "old master's next must be denied: {}",
        o.stdout
    );
    assert_still_member(&sb, NOW + 13);
}

#[test]
fn r7_old_master_with_live_process_stays_member() {
    let sb = Sandbox::new();
    let proc_a = LiveProc::new();
    let pid = proc_a.0.id().to_string();
    let as_a = |sub: &str, now: i64| {
        sb.run_with(
            &[sub, "--session", "A", "--cwd", sb.repo.to_str().unwrap()],
            &now.to_string(),
            &[("SESSION_MASTER_OWNER_PID", &pid)],
            None,
        )
    };
    assert_eq!(as_a("register", T0).code, 0);
    assert_eq!(sb.register("B", T0 + 1).code, 0);
    assert_taken(&takeover(&sb, "B", REASON, NOW), "B", "A");
    for sub in ["heartbeat", "register"] {
        assert_eq!(as_a(sub, NOW + 1).code, 0);
    }
    let r = as_a("role", NOW + 2);
    assert_eq!((r.code, r.stdout.trim()), (1, "member"), "{}", r.stderr);
    let s = as_a("status", NOW + 3).json();
    assert_eq!(s["master"]["session"], "B", "{s}");
    assert_eq!(sb.role("B", NOW + 4).code, 0);
}

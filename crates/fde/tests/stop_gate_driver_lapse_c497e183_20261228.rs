// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog c497e183 (p1 fail-open): a looping /fde:loop session that waits more
//! than LOCK_STALE_TTL_SECS (1800) on background agents has its backlog driver
//! registration reaped, and `fde stop-gate` (P-driver) then treated it as "not a
//! driver" and allowed a stop with pending work (observed 2026-12-28).
//!
//! Decided behaviour (reversible; these tests pin it):
//! - R1: while the session is registered, `fde stop-gate` and `fde prompt-submit`
//!   refresh its heartbeat by calling `backlog driver heartbeat --session-id <sid>
//!   --project <p>` (observed through the stub's calls.log).
//! - R2 (backlog side, see backlog tests): register records a per-session marker.
//! - R3: marker present + session no longer registered (reaped) => stop-gate
//!   BLOCKS, reason names the lapse and says to re-register or unregister (loop
//!   Step 4).
//! - R4: no marker => unchanged (never-registered session is not gated).
//!
//! ASSUMPTION (marker location, shared with the backlog-side test): the marker is
//! `$HOME/.backlog/driver-markers/<fnv1a64-hex(session_id)>.marker` (HOME is the
//! fixture's isolated home; fde already reads `$HOME/.backlog/drivers`).
//!
//! DOES NOT PROVE: that the real `backlog` heartbeat actually rewrites the
//! registry file (stubbed here); that a marker for a different session or
//! project is ignored; that the lapse block survives `stop_hook_active=true`;
//! that a marker left by a crashed session is eventually cleaned up; undetermined
//! status with a marker present.
mod stage3_p4_support;

use serde_json::json;
use stage3_p4_support::*;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

fn write_marker(f: &Fixture, session: &str) {
    let dir = f.home.join(".backlog").join("driver-markers");
    fs::create_dir_all(&dir).unwrap();
    let slug = format!("{:016x}", harness_core::hash::fnv1a64(session.as_bytes()));
    fs::write(dir.join(format!("{slug}.marker")), "{}").unwrap();
}

fn assert_heartbeat(f: &Fixture) {
    let calls = f.calls();
    let ok = calls.lines().any(|l| {
        l.contains("\tdriver\theartbeat")
            && l.contains(&format!("--session-id\t{}", f.session))
            && l.contains("--project")
    });
    assert!(
        ok,
        "expected `backlog driver heartbeat --session-id {} --project ..`; calls:\n{calls}",
        f.session
    );
}

fn quiet_live(f: &Fixture) {
    // Production layout: a real record under $HOME/.backlog/drivers/<bucket>/.
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.claims_empty();
    f.circuit_continue();
}

#[test]
fn r1_stop_gate_heartbeats_a_registered_session() {
    let f = Fixture::new();
    f.register(&f.session);
    f.live_with_task();
    let _ = f.run(false);
    assert_heartbeat(&f);
}

#[test]
fn r1_stop_gate_heartbeats_even_when_it_allows() {
    let f = Fixture::new();
    quiet_live(&f);
    let _ = f.run(false);
    assert_heartbeat(&f);
}

#[test]
fn r1_prompt_submit_heartbeats_a_registered_session() {
    let f = Fixture::new();
    quiet_live(&f);
    let path = format!("{}:{BARE_PATH}", f.root.join("path-stubs").display());
    let payload = json!({
        "session_id": f.session,
        "cwd": f.project_str(),
        "hook_event_name": "UserPromptSubmit",
        "prompt": "hello",
        "permission_mode": "default",
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
        .arg("prompt-submit")
        .current_dir(&f.project)
        .env("HOME", &f.home)
        .env("PATH", path)
        .env("FDE_STATE_DIR", &f.state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let _ = child.wait_with_output().unwrap();
    assert_heartbeat(&f);
}

#[test]
fn r3_marker_and_reaped_registration_blocks_naming_the_lapse() {
    let f = Fixture::new();
    write_marker(&f, &f.session);
    // A real reap deletes this session's record; the bucket stays and another
    // session's record may remain.
    f.register(OTHER_SESSION);
    f.status_stale(&f.session);
    f.next_none();
    f.claims_empty();
    let o = f.run(false);
    o.assert_block();
    let r = o.reason().to_lowercase();
    assert!(
        r.contains("lapse"),
        "reason must name the lapse: {}",
        o.dbg()
    );
    assert!(r.contains("register"), "must say re-register: {}", o.dbg());
    assert!(
        r.contains("unregister"),
        "must mention unregister (loop Step 4): {}",
        o.dbg()
    );
}

#[test]
fn r3_marker_and_session_absent_from_status_also_blocks() {
    let f = Fixture::new();
    write_marker(&f, &f.session);
    f.register(OTHER_SESSION);
    let out = json!({"active": false, "count": 0, "drivers": [], "stale": [],
        "project": f.project_str(), "undetermined": false});
    f.set("driver_status", &out.to_string(), 0);
    f.next_none();
    f.claims_empty();
    f.run(false).assert_block();
}

#[test]
fn r3_marker_with_live_registration_and_no_work_does_not_lapse_block() {
    let f = Fixture::new();
    write_marker(&f, &f.session);
    quiet_live(&f);
    // The empty queue also needs the 2026-12-28 charter-refill record; this test pins only that
    // the marker does not lapse-block, so the refill step is recorded as done.
    f.refill_done();
    f.run(false).assert_allow();
}

#[test]
fn r4_no_marker_reaped_registration_is_unaffected() {
    let f = Fixture::new();
    f.status_stale(&f.session);
    f.next_none();
    f.claims_empty();
    f.run(false).assert_allow();
}

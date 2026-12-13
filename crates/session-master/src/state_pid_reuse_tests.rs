//! RED (2026-12-13): a recycled pid must not keep a dead master Alive.
//!
//! Defect: `liveness` trusts `Session.pid` alone (`holder_alive(pid, None)`).
//! If the original Claude process died and the OS handed its pid to an
//! unrelated process, the dead master reads Alive forever and nobody can be
//! promoted.
//!
//! Interface the implementer must add (this file compiles today because the
//! session is built through serde, which ignores the unknown key; it fails at
//! the assert):
//!   `Session.pid_start: Option<i64>` (`#[serde(default)]`) = start time of the
//!   process at `pid`, unix seconds, recorded together with `pid` on touch.
//!   `liveness` must treat `pid` alive but whose current start time differs
//!   from `pid_start` as NOT Alive (Dead, or Unknown at most).
//! Existing literal-constructed `Session { .. }` tests will need
//! `pid_start: None` added by the implementer.

use super::*;

const T0: i64 = 1_800_000_000;
const TTL: i64 = 900;

#[test]
fn live_pid_with_mismatched_start_time_is_not_alive() {
    // The test process itself: its pid is alive but it is NOT the process the
    // session recorded (start time 1 = 1970, never true for this process).
    let s: Session = serde_json::from_value(serde_json::json!({
        "registered_at": T0,
        "last_heartbeat": T0,
        "cwd": "",
        "name": null,
        "pid": std::process::id(),
        "pid_start": 1
    }))
    .expect("session json");
    let now = T0 + 10 * TTL; // heartbeat long lapsed: only the pid keeps it Alive
    assert_ne!(
        liveness(&s, now, TTL),
        Liveness::Alive,
        "pid alive but process identity (pid_start) mismatches: recycled pid"
    );
}

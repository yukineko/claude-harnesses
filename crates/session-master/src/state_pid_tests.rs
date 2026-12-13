//! RED (2026-12-13, user ruling 「それは修正して」): a master whose owning
//! Claude process is still alive must not lose the role just because no hook
//! fired for longer than the heartbeat TTL (e.g. while waiting for the human).
//! Observed: master 92fc6de1 idled on a /reload-plugins request, its heartbeat
//! lapsed, `elect` promoted bd19ad1e, and its push was denied as member-only.
//!
//! Contract asserted here: `Session.pid` (the owning Claude pid) decides
//! liveness when known — alive process => Alive regardless of heartbeat age,
//! dead process => Dead; unknown pid keeps the heartbeat rule unchanged.

use super::*;

const T0: i64 = 1_800_000_000;
const TTL: i64 = 900;

fn sess(registered_at: i64, hb: i64, pid: Option<u32>) -> Session {
    Session {
        registered_at,
        last_heartbeat: Some(hb),
        cwd: String::new(),
        name: None,
        pid,
        pid_start: None,
    }
}

fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("/usr/bin/true")
        .spawn()
        .expect("spawn /usr/bin/true");
    let pid = child.id();
    child.wait().expect("wait");
    pid
}

fn state_with(master_pid: Option<u32>, now: i64) -> State {
    let mut st = State::default();
    // A: master, heartbeat far older than TTL.
    st.sessions.insert("A".into(), sess(T0, T0, master_pid));
    // B: member, fresh heartbeat, no pid (heartbeat rule).
    st.sessions.insert("B".into(), sess(T0 + 1, now, None));
    st.master = Some("A".into());
    st
}

#[test]
fn idle_master_with_live_process_keeps_role() {
    let now = T0 + 10 * TTL;
    let mut st = state_with(Some(std::process::id()), now);
    assert_eq!(
        liveness(&st.sessions["A"], now, TTL),
        Liveness::Alive,
        "a stale heartbeat must not make a session with a live owning process Dead"
    );
    st.elect(now, TTL);
    assert_eq!(
        st.master.as_deref(),
        Some("A"),
        "idle master with a live process was demoted"
    );
}

#[test]
fn master_with_dead_process_is_demoted() {
    let now = T0 + 10 * TTL;
    let mut st = state_with(Some(dead_pid()), now);
    assert_eq!(liveness(&st.sessions["A"], now, TTL), Liveness::Dead);
    st.elect(now, TTL);
    assert_eq!(st.master.as_deref(), Some("B"));
}

#[test]
fn master_without_pid_keeps_heartbeat_rule() {
    let now = T0 + 10 * TTL;
    let mut st = state_with(None, now);
    assert_eq!(liveness(&st.sessions["A"], now, TTL), Liveness::Dead);
    st.elect(now, TTL);
    assert_eq!(st.master.as_deref(), Some("B"));
}

#[test]
fn old_state_json_without_pid_still_parses() {
    let raw = r#"{"registered_at":1,"last_heartbeat":2,"cwd":"/x"}"#;
    let s: Session = serde_json::from_str(raw).expect("old session json parses");
    assert_eq!(s.pid, None);
}

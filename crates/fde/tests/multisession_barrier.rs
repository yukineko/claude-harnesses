// Integration-test file: unwrap/expect/panic are intended (workspace lints are production-only).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! R5 (fde-multisession): the fde-parallel batch barrier across sessions.
//!
//! Run records are `<state>/targets/<key>/cmd-runs/<run_id>.json` holding
//! `session_id`, `pid`, `started_at` (A8; `started_at` here is epoch seconds).
//! "Live" = pid of a spawned `sleep`; "dead" = pid of a reaped child.
//!
//! Every `fde` command sets CLAUDE_CODE_SESSION_ID explicitly or removes it
//! explicitly (A2). The gate's session id is the payload `session_id`; when
//! the payload and the env var are both set and DIFFER, the multi-session
//! barrier decision is a deny (A13), while an unrelated op is decided exactly
//! as without the mismatch.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::{code, fde_bin, show, stderr, stdout, Engagement, TempPlace};
use serde_json::{json, Value};

const VAR: &str = "CLAUDE_CODE_SESSION_ID";

struct Sleeper(Child);
impl Sleeper {
    fn new() -> Self {
        Sleeper(
            Command::new("sleep")
                .arg("300")
                .spawn()
                .expect("spawn sleep"),
        )
    }
    fn pid(&self) -> u32 {
        self.0.id()
    }
}
impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn dead_pid() -> u32 {
    let mut c = Command::new("true").spawn().expect("spawn true");
    let pid = c.id();
    c.wait().expect("wait true");
    pid
}

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = common::parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn write_record(e: &Engagement, run_id: &str, session: &str, pid: u32) -> PathBuf {
    let dir = key_dir(e).join("cmd-runs");
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join(format!("{run_id}.json"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let v = json!({"session_id": session, "pid": pid, "started_at": now});
    fs::write(&p, v.to_string()).unwrap();
    p
}

/// `fde gate` as the hook: payload session id `payload_sid`, env var `env_sid`
/// (`None` = removed explicitly).
fn gate(
    e: &Engagement,
    payload_sid: &str,
    env_sid: Option<&str>,
    tool: &str,
    input: Value,
) -> Output {
    use std::io::Write;
    let payload = json!({
        "session_id": payload_sid,
        "transcript_path": "/dev/null",
        "cwd": e.root().to_str().unwrap(),
        "permission_mode": "default",
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
    })
    .to_string();
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    match env_sid {
        Some(s) => c.env(VAR, s),
        None => c.env_remove(VAR),
    };
    let mut child = c.spawn().expect("spawn fde gate");
    {
        let mut si = child.stdin.take().unwrap();
        let _ = si.write_all(payload.as_bytes());
    }
    child.wait_with_output().expect("wait gate")
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn reason(out: &Output) -> String {
    let v: Value = serde_json::from_str(stdout(out).trim()).unwrap_or(Value::Null);
    let r = v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap_or("")
        .to_string();
    format!("{r}{}", stderr(out))
}

fn checkout(e: &Engagement) -> Value {
    json!({"command": format!("git -C {} checkout -q main", e.root().display())})
}
fn commit(e: &Engagement) -> Value {
    json!({"command": format!("cd {} && git commit -q -m x", e.root().display())})
}
fn write_in_root(e: &Engagement) -> Value {
    json!({"file_path": e.root().join("barrier-new.txt").to_str().unwrap(), "content": "x\n"})
}

fn assert_barrier_deny(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: {}",
        show(out)
    );
    assert_eq!(code(out), Some(2), "{what}: deny exits 2: {}", show(out));
    assert!(
        reason(out).to_lowercase().contains("barrier"),
        "{what}: the reason must name the barrier: {}",
        show(out)
    );
}

fn assert_allow(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("allow"),
        "{what}: {}",
        show(out)
    );
    assert_eq!(code(out), Some(0), "{what}: {}", show(out));
}

#[test]
fn another_sessions_live_record_denies_root_moving_ops_and_root_writes() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let a = Sleeper::new();
    write_record(&e, "run-a", "sess-a", a.pid());

    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    assert_barrier_deny(&out, "checkout in root by sess-b");
    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", commit(&e));
    assert_barrier_deny(&out, "commit in root by sess-b");
    let out = gate(&e, "sess-b", Some("sess-b"), "Write", write_in_root(&e));
    assert_barrier_deny(&out, "Write into root by sess-b");

    // Anti-vacuity: an op that neither moves nor modifies the root is not denied.
    let status = json!({"command": format!("git -C {} status --short", e.root().display())});
    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", status);
    assert_allow(&out, "read-only git status is not a barrier op");
}

#[test]
fn own_record_does_not_deny_but_a_third_sessions_live_record_still_does() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let a = Sleeper::new();
    let c = Sleeper::new();
    write_record(&e, "run-a", "sess-a", a.pid());
    write_record(&e, "run-c", "sess-c", c.pid());

    let out = gate(&e, "sess-a", Some("sess-a"), "Bash", checkout(&e));
    assert_barrier_deny(&out, "sess-a while sess-c's record is live");

    drop(c);
    fs::remove_file(key_dir(&e).join("cmd-runs").join("run-c.json")).unwrap();
    let out = gate(&e, "sess-a", Some("sess-a"), "Bash", checkout(&e));
    assert_allow(&out, "sess-a with only its own record");
}

#[test]
fn dead_pid_record_is_stale_reaped_and_no_longer_denies() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let p = write_record(&e, "run-dead", "sess-a", dead_pid());

    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    assert_allow(&out, "a dead-pid record must not deny");
    assert!(
        !p.exists(),
        "the stale record must be reaped (file removed)"
    );
}

#[test]
fn corrupt_record_file_denies() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let dir = key_dir(&e).join("cmd-runs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("run-bad.json"), "{not json").unwrap();

    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    assert_barrier_deny(&out, "corrupt record");
}

#[test]
fn cmd_runs_absent_with_readable_state_dir_allows() {
    let e = Engagement::ratified(&[("R1", "first")]);
    assert!(
        !key_dir(&e).join("cmd-runs").exists(),
        "premise: cmd-runs/ does not exist (ENOENT)"
    );
    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    assert_allow(&out, "ENOENT on cmd-runs with a readable state dir");
}

#[test]
fn cmd_runs_mode_000_eacces_denies() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let dir = key_dir(&e).join("cmd-runs");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();

    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_barrier_deny(&out, "cmd-runs with mode 000 (EACCES)");
}

#[test]
fn cmd_runs_a_regular_file_not_a_directory_denies() {
    let e = Engagement::ratified(&[("R1", "first")]);
    fs::write(key_dir(&e).join("cmd-runs"), "x").unwrap();

    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    assert_barrier_deny(&out, "cmd-runs is a regular file");
}

#[test]
fn unreadable_target_state_dir_denies() {
    // The state dir also holds the ratification, so the pre-existing gate
    // rules may deny this for their own reason; only the deny is asserted.
    let e = Engagement::ratified(&[("R1", "first")]);
    let dir = key_dir(&e);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();

    let out = gate(&e, "sess-b", Some("sess-b"), "Bash", checkout(&e));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(decision(&out).as_deref(), Some("deny"), "{}", show(&out));
    assert_eq!(code(&out), Some(2), "{}", show(&out));
}

#[test]
fn payload_and_env_session_id_mismatch_denies_barrier_op_but_not_unrelated_ops() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let a = Sleeper::new();
    write_record(&e, "run-a", "sess-a", a.pid());

    // Mismatch: payload sess-b, env sess-x, another session's record live.
    let out = gate(&e, "sess-b", Some("sess-x"), "Bash", checkout(&e));
    assert_barrier_deny(&out, "mismatching ids, barrier op");

    // Mismatch must not make the caller look like the record's owner either.
    let out = gate(&e, "sess-a", Some("sess-x"), "Bash", checkout(&e));
    assert_barrier_deny(&out, "payload equals the record owner but env differs");

    // An op unrelated to any multi-session rule is decided exactly as without
    // the mismatch (compare against the equal-ids decision).
    let status = json!({"command": format!("git -C {} status --short", e.root().display())});
    let same = gate(&e, "sess-b", Some("sess-b"), "Bash", status.clone());
    let diff = gate(&e, "sess-b", Some("sess-x"), "Bash", status);
    assert_allow(&same, "unrelated op, equal ids");
    assert_eq!(
        (decision(&diff), code(&diff)),
        (decision(&same), code(&same)),
        "unrelated op must be decided as without the mismatch: {}",
        show(&diff)
    );

    // Equal ids: per A2 the caller is sess-a, owner of the only record => allowed.
    drop(a);
    let _ = fs::remove_file(key_dir(&e).join("cmd-runs").join("run-a.json"));
    let b = Sleeper::new();
    write_record(&e, "run-own", "sess-a", b.pid());
    let out = gate(&e, "sess-a", Some("sess-a"), "Bash", checkout(&e));
    assert_allow(&out, "equal ids, only own record");
}

#[test]
fn real_evidence_run_creates_a_record_during_cmd_and_removes_it_after() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let m = TempPlace::new("fde-r5-markers-");
    let runs = key_dir(&e).join("cmd-runs");
    let cmd = "touch \"$CARGO_TARGET_DIR/started\"; n=0; while [ ! -e \"$CARGO_TARGET_DIR/go\" ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done; exit 1";
    let mut child = spawn_evidence(&e, "sess-a", &m.path, "R1", cmd);
    wait_for(&m.path.join("started"));

    let recs = list_records(&runs);
    assert_eq!(recs.len(), 1, "one live record during the CMD: {recs:?}");
    let v: Value = serde_json::from_str(&fs::read_to_string(&recs[0]).unwrap()).unwrap();
    assert_eq!(v["session_id"], "sess-a", "{v}");
    assert!(v["pid"].as_u64().is_some_and(|p| p > 0), "{v}");
    assert!(v.get("started_at").is_some(), "{v}");

    fs::write(m.path.join("go"), "").unwrap();
    let out = child.wait().unwrap();
    assert_eq!(out.code(), Some(0), "RED records");
    assert_eq!(
        list_records(&runs).len(),
        0,
        "the record is removed on exit"
    );
}

#[test]
fn two_concurrent_evidence_runs_from_different_sessions_both_succeed_with_two_records() {
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);
    let m = TempPlace::new("fde-r5-markers-");
    let runs = key_dir(&e).join("cmd-runs");
    let cmd = |i: u8| {
        format!("touch \"$CARGO_TARGET_DIR/started{i}\"; n=0; while [ ! -e \"$CARGO_TARGET_DIR/go\" ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done; exit 1")
    };
    let mut a = spawn_evidence(&e, "sess-a", &m.path, "R1", &cmd(1));
    let mut b = spawn_evidence(&e, "sess-b", &m.path, "R2", &cmd(2));
    wait_for(&m.path.join("started1"));
    wait_for(&m.path.join("started2"));

    assert_eq!(
        list_records(&runs).len(),
        2,
        "each concurrent run has its own record"
    );

    fs::write(m.path.join("go"), "").unwrap();
    assert_eq!(a.wait().unwrap().code(), Some(0), "sess-a RED must record");
    assert_eq!(b.wait().unwrap().code(), Some(0), "sess-b RED must record");
    assert_eq!(list_records(&runs).len(), 0, "both records removed on exit");
}

fn spawn_evidence(e: &Engagement, session: &str, markers: &Path, req: &str, cmd: &str) -> Child {
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .args(["evidence", "red", "--req", req, "--cmd", cmd])
        .env("FDE_STATE_DIR", &e.state.path)
        .env("CARGO_TARGET_DIR", markers)
        .env(VAR, session)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.spawn().expect("spawn fde evidence")
}

fn wait_for(p: &Path) {
    let t = Instant::now();
    while !p.exists() {
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "timed out waiting for {p:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn list_records(runs: &Path) -> Vec<PathBuf> {
    match fs::read_dir(runs) {
        Ok(rd) => rd.filter_map(|x| x.ok().map(|d| d.path())).collect(),
        Err(_) => Vec::new(),
    }
}

// ------------------------------------------------------------------ P1: no record, no barrier

fn unresolvable_root_cmd(e: &Engagement) -> Value {
    json!({"command": format!("out=$(git -C {} status)", e.root().display())})
}

#[test]
fn no_records_means_the_barrier_does_not_deny_an_unresolvable_root_command() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let out = gate(
        &e,
        "sess-b",
        Some("sess-b"),
        "Bash",
        unresolvable_root_cmd(&e),
    );
    assert!(
        !reason(&out).to_lowercase().contains("barrier"),
        "R5: the barrier applies only while another session's record is live; \
         with no cmd-runs record a deny must not name the barrier: {}",
        show(&out)
    );
}

#[test]
fn control_unresolvable_root_command_is_barrier_denied_with_another_live_record() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let a = Sleeper::new();
    write_record(&e, "run-a", "sess-a", a.pid());
    let out = gate(
        &e,
        "sess-b",
        Some("sess-b"),
        "Bash",
        unresolvable_root_cmd(&e),
    );
    assert_barrier_deny(&out, "unresolvable root command with sess-a live");
}

// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-multisession: the claim lease expires with the holder's
//! heartbeat (TTL 900 s); an undeterminable heartbeat keeps the claim HELD;
//! recovery goes through `--release` (holder) or `--release --force`
//! (owner / session-master only).
//! Run: `cargo test -p fde --test multisession_lease`.
//!
//! FIXTURE CONTRACT (the spec does not fix file layouts; fixed here, change it
//! here and in the implementation together):
//!   - heartbeat of session S = file `<target state dir>/heartbeats/S` whose
//!     content is the decimal unix time in seconds (e.g. `1765600000`);
//!   - claims are made through the real CLI (`fde run claim`), so the claims
//!     file layout is never written by this test;
//!   - session-master fixture = `<SESSION_MASTER_HOME>/groups/<key>/state.json`
//!     with `{"master": "<id>"}`, key = first 16 hex of sha256 of the
//!     canonical git common dir (session-master group.rs key_of);
//!   - owner = the session that ran `fde begin` (owner.json, spec R4).
//!
//! Every command sets CLAUDE_CODE_SESSION_ID explicitly or removes it
//! explicitly; SESSION_MASTER_HOME is always pinned to a temp dir. Each
//! refusal is preceded by a successful claim (premise), because a missing
//! subcommand also exits non-zero. No test runs `fde evidence`.

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::{code, fde_bin, parse_resolved, show, stdout, Engagement, TempPlace};

const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
const OWNER: &str = "sess-owner";

struct Fx {
    e: Engagement,
    sm_home: TempPlace,
}

fn cmd(fx: &Fx, session: Option<&str>) -> Command {
    let mut c = Command::new(fde_bin());
    c.current_dir(&fx.e.repo.root)
        .env("FDE_STATE_DIR", &fx.e.state.path)
        .env("SESSION_MASTER_HOME", &fx.sm_home.path);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    match session {
        Some(id) => c.env(SESSION_VAR, id),
        None => c.env_remove(SESSION_VAR),
    };
    c
}

fn fde(fx: &Fx, session: &str, args: &[&str]) -> Output {
    cmd(fx, Some(session)).args(args).output().expect("spawn")
}

fn must_ok(out: &Output, what: &str) {
    assert_eq!(code(out), Some(0), "{what}: {}", show(out));
}

fn must_refuse(out: &Output, what: &str) {
    let c = code(out);
    assert!(
        c.is_some() && c != Some(0),
        "{what}: expected a refusal (non-zero; a premise claim proves the subcommand exists): {}",
        show(out)
    );
}

/// begin (as OWNER) + ratify.
fn ratified() -> Fx {
    let fx = Fx {
        e: Engagement::new(&[("R1", "first"), ("R2", "second")]),
        sm_home: TempPlace::new("sm-home"),
    };
    let spec = fx.e.spec_str().to_string();
    must_ok(&fde(&fx, OWNER, &["begin", "--spec", &spec]), "begin");
    must_ok(&fde(&fx, OWNER, &["ratify", "--spec", &spec]), "ratify");
    fx
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn tdir(fx: &Fx) -> PathBuf {
    let (_root, key) = parse_resolved(&fde(fx, OWNER, &["resolve"]));
    crate::common::target_dir_of(&fx.e.state.path, key)
}

fn hb_path(fx: &Fx, session: &str) -> PathBuf {
    tdir(fx).join("heartbeats").join(session)
}

fn set_hb(fx: &Fx, session: &str, text: &str) {
    let p = hb_path(fx, session);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, text).unwrap();
}

fn claim(fx: &Fx, session: &str, req: &str) -> Output {
    fde(fx, session, &["run", "claim", "--req", req])
}

fn red_list(fx: &Fx, session: &str) -> Vec<String> {
    let out = fde(fx, session, &["run", "next"]);
    must_ok(&out, "run next");
    let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap();
    v["parallel"]["red"]
        .as_array()
        .unwrap_or_else(|| panic!("parallel.red must be an array: {v}"))
        .iter()
        .map(|x| x.as_str().unwrap_or_default().to_string())
        .collect()
}

/// sess-a claims R1 (premise asserted), then its heartbeat is set to `text`.
fn held_by_a_with_heartbeat(text: Option<String>) -> Fx {
    let fx = ratified();
    must_ok(&claim(&fx, "sess-a", "R1"), "premise: sess-a claims R1");
    match text {
        Some(t) => set_hb(&fx, "sess-a", &t),
        None => {
            let _ = fs::remove_dir_all(tdir(&fx).join("heartbeats"));
        }
    }
    fx
}

fn assert_still_held(fx: &Fx) {
    must_refuse(
        &claim(fx, "sess-b", "R1"),
        "an undeterminable heartbeat keeps the claim held",
    );
    assert!(
        !red_list(fx, "sess-b").contains(&"R1".to_string()),
        "held claim must stay hidden from sess-b"
    );
}

#[test]
fn stale_holder_901s_can_be_taken_over_and_is_listed_again() {
    let fx = held_by_a_with_heartbeat(Some((now() - 901).to_string()));
    assert!(
        red_list(&fx, "sess-b").contains(&"R1".to_string()),
        "expired claim: run next lists R1 again"
    );
    must_ok(
        &claim(&fx, "sess-b", "R1"),
        "expired claim: another session may claim",
    );
}

#[test]
fn fresh_holder_10s_keeps_the_claim() {
    let fx = held_by_a_with_heartbeat(Some((now() - 10).to_string()));
    must_refuse(&claim(&fx, "sess-b", "R1"), "fresh heartbeat");
    assert!(!red_list(&fx, "sess-b").contains(&"R1".to_string()));
}

#[test]
fn missing_heartbeat_keeps_the_claim_held() {
    assert_still_held(&held_by_a_with_heartbeat(None));
}

#[test]
fn garbage_heartbeat_keeps_the_claim_held() {
    assert_still_held(&held_by_a_with_heartbeat(Some("not a time".to_string())));
}

#[test]
fn future_heartbeat_61s_keeps_the_claim_held() {
    assert_still_held(&held_by_a_with_heartbeat(Some((now() + 61).to_string())));
}

#[test]
fn owner_can_force_release_an_undeterminable_claim() {
    let fx = held_by_a_with_heartbeat(Some("garbage".to_string()));
    let out = fde(
        &fx,
        OWNER,
        &["run", "claim", "--release", "--force", "--req", "R1"],
    );
    must_ok(&out, "owner --release --force");
    must_ok(
        &claim(&fx, "sess-b", "R1"),
        "R1 is free after force release",
    );
}

#[test]
fn master_can_force_release_and_a_third_session_cannot() {
    let fx = held_by_a_with_heartbeat(Some("garbage".to_string()));
    let common = fs::canonicalize(fx.e.root().join(".git")).unwrap();
    let digest = Sha256::digest(common.to_str().unwrap().as_bytes());
    let gkey: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let gdir = fx.sm_home.path.join("groups").join(gkey);
    fs::create_dir_all(&gdir).unwrap();
    fs::write(
        gdir.join("state.json"),
        json!({"master": "sess-m"}).to_string(),
    )
    .unwrap();

    let third = fde(
        &fx,
        "sess-x",
        &["run", "claim", "--release", "--force", "--req", "R1"],
    );
    must_refuse(&third, "third session (neither owner nor master)");
    must_refuse(
        &claim(&fx, "sess-b", "R1"),
        "still held after the refused force",
    );

    let master = fde(
        &fx,
        "sess-m",
        &["run", "claim", "--release", "--force", "--req", "R1"],
    );
    must_ok(&master, "master --release --force");
    must_ok(
        &claim(&fx, "sess-b", "R1"),
        "R1 is free after master release",
    );
}

#[test]
fn force_release_with_an_undeterminable_master_is_refused() {
    let fx = held_by_a_with_heartbeat(Some("garbage".to_string()));
    let common = fs::canonicalize(fx.e.root().join(".git")).unwrap();
    let digest = Sha256::digest(common.to_str().unwrap().as_bytes());
    let gkey: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let gdir = fx.sm_home.path.join("groups").join(gkey);
    fs::create_dir_all(&gdir).unwrap();
    fs::write(gdir.join("state.json"), b"{ not json").unwrap();
    let out = fde(
        &fx,
        "sess-m",
        &["run", "claim", "--release", "--force", "--req", "R1"],
    );
    must_refuse(
        &out,
        "master file unparsable: caller cannot be shown to be master",
    );
    // No master file at all: also refused (sess-m is not the owner).
    let _ = fs::remove_dir_all(&gdir);
    let out = fde(
        &fx,
        "sess-m",
        &["run", "claim", "--release", "--force", "--req", "R1"],
    );
    must_refuse(&out, "no master recorded");
    // And an undeterminable caller (no session id) is refused too.
    let anon = cmd(&fx, None)
        .args(["run", "claim", "--release", "--force", "--req", "R1"])
        .output()
        .unwrap();
    must_refuse(&anon, "undeterminable caller");
}

#[test]
fn holder_release_frees_and_non_holder_release_is_refused() {
    let fx = held_by_a_with_heartbeat(Some((now() - 10).to_string()));
    let other = fde(&fx, "sess-b", &["run", "claim", "--req", "R1", "--release"]);
    must_refuse(&other, "non-holder --release");
    must_refuse(
        &claim(&fx, "sess-b", "R1"),
        "claim survives a refused release",
    );
    let mine = fde(&fx, "sess-a", &["run", "claim", "--req", "R1", "--release"]);
    must_ok(&mine, "holder --release");
    must_ok(
        &claim(&fx, "sess-b", "R1"),
        "R1 is free after the holder released",
    );
}

#[test]
fn gate_call_by_the_holder_refreshes_its_heartbeat() {
    let fx = held_by_a_with_heartbeat(Some((now() - 100).to_string()));
    let before = now();
    let payload = json!({
        "session_id": "sess-a",
        "cwd": fx.e.root(),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "true"},
    })
    .to_string();
    // session_id comes from the payload only: the env var is removed.
    let mut child = cmd(&fx, None)
        .arg("gate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(payload.as_bytes());
    let _ = child.wait_with_output().unwrap();
    let text = fs::read_to_string(hb_path(&fx, "sess-a")).unwrap_or_default();
    let t: i64 = text.trim().parse().unwrap_or(0);
    assert!(
        t >= before - 1,
        "gate must refresh sess-a's heartbeat to ~now (>= {before}), file holds {text:?}"
    );
}

#[test]
fn claim_and_run_next_refresh_the_callers_heartbeat() {
    let fx = ratified();
    let start = now();
    must_ok(&claim(&fx, "sess-a", "R1"), "claim");
    let t1: i64 = fs::read_to_string(hb_path(&fx, "sess-a"))
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0);
    assert!(t1 >= start - 1, "claim refreshes the heartbeat: {t1}");
    set_hb(&fx, "sess-a", &(now() - 100).to_string());
    let before = now();
    must_ok(&fde(&fx, "sess-a", &["run", "next"]), "run next");
    let t2: i64 = fs::read_to_string(hb_path(&fx, "sess-a"))
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0);
    assert!(t2 >= before - 1, "run next refreshes the heartbeat: {t2}");
}

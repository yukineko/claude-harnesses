// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t16 R5: when fde meets a record whose `schema` is LARGER than the largest it can
//! handle (a newer fde wrote it), the error says this fde (with its version) is older than the
//! record and that `/reload-plugins` should be run after a rollout. The comparison is per file
//! kind against that kind's SCHEMA constant. Older schemas (below the max, 0), broken records
//! and an empty owner get NO hint. The command stays undetermined (exit 2 / deny / block).
//! Run: `cargo test -p fde --test t16_r5_newer_schema_hint`.
//!
//! Test-author assumptions (guesses, not facts from the spec):
//! - The per-kind max is read from `src/` at test time: `const <NAME>: u32 = N;` where NAME is
//!   `SCHEMA` in evidence.rs / ask.rs / owner.rs, `SCHEMA` in ratify.rs (registration),
//!   `RATIFICATION_SCHEMA` in ratify.rs (ratification). env_run.rs has no constant today (the
//!   literal `schema == 1` / `schema: 1`); the helper takes any `const *SCHEMA*: u32` in
//!   env_run.rs if the implementer adds one, else that literal.
//! - Commands chosen so that the seeded file is the first one read and fails:
//!   evidence.json / registration.json / ratification.json -> `fde report`;
//!   ask-approval.json -> `fde ratify --by-ask` on a begun-only target (ask::read is first);
//!   env-runs.json -> `fde report` on a ratified target (report_section);
//!   owner.json -> `fde forget` on a begun-only target.
//!   If a command ends earlier on another error the `/reload-plugins` assertion still fails
//!   with the full output shown; the "reached the file" check is the exit code 2 / non-zero
//!   plus the message naming the file.
//! - "Broken ledger" = unknown key at the top level; "empty owner" = schema 1 with owner "".

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{
    code, fde_bin, parse_resolved, show, stderr, stdout, Engagement, TempPlace, TEST_SESSION_ID,
};
use serde_json::{json, Value};

const HINT: &str = "/reload-plugins";
const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---- reading the SCHEMA constants from src

fn src(file: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// The value of `const <name>: u32 = N;` in `src/<file>` (exact const name).
fn const_u32(file: &str, name: &str) -> u32 {
    let text = src(file);
    let needle = format!("const {name}: u32 =");
    for line in text.lines() {
        let t = line.trim_start();
        let t = t.strip_prefix("pub(crate) ").unwrap_or(t);
        let t = t.strip_prefix("pub ").unwrap_or(t);
        if let Some(rest) = t.strip_prefix(&needle) {
            let n: String = rest
                .trim()
                .trim_end_matches(';')
                .trim()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            return n
                .parse()
                .unwrap_or_else(|_| panic!("{file}: cannot parse `{line}`"));
        }
    }
    panic!("{file}: no `{needle}` line");
}

/// env_run.rs: the largest `const *SCHEMA*: u32` if one exists, else the literal the reader
/// compares against today (`f.schema == N`).
fn env_schema_max() -> u32 {
    let text = src("env_run.rs");
    let mut best: Option<u32> = None;
    for line in text.lines() {
        let t = line.trim_start();
        let t = t.strip_prefix("pub(crate) ").unwrap_or(t);
        let t = t.strip_prefix("pub ").unwrap_or(t);
        if let Some(rest) = t.strip_prefix("const ") {
            if let Some((name, tail)) = rest.split_once(": u32 =") {
                if name.contains("SCHEMA") {
                    let n: String = tail
                        .trim()
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    if let Ok(n) = n.parse::<u32>() {
                        best = Some(best.map_or(n, |b| b.max(n)));
                    }
                }
            }
        }
    }
    if let Some(b) = best {
        return b;
    }
    for line in text.lines() {
        if let Some(i) = line.find("schema == ") {
            let n: String = line[i + "schema == ".len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(n) = n.parse() {
                return n;
            }
        }
    }
    panic!("env_run.rs: no schema constant or `schema == N` literal found");
}

fn ledger_max() -> u32 {
    const_u32("evidence.rs", "SCHEMA")
}
fn registration_max() -> u32 {
    const_u32("ratify.rs", "SCHEMA")
}
fn ratification_max() -> u32 {
    const_u32("ratify.rs", "RATIFICATION_SCHEMA")
}
fn ask_max() -> u32 {
    const_u32("ask.rs", "SCHEMA")
}
fn owner_max() -> u32 {
    const_u32("owner.rs", "SCHEMA")
}

// ---- fixtures

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

/// begin + ratify + RED R1 (so evidence.json, registration.json, ratification.json exist).
fn red_target() -> Engagement {
    let e = Engagement::ratified(&[("R1", "first")]);
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));
    e
}

/// begin only (registered, owned, not ratified).
fn begun_target() -> Engagement {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    e
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display())))
        .unwrap_or_else(|e| panic!("{} is not JSON: {e}", p.display()))
}

fn set_schema(p: &Path, schema: u32) {
    let mut v = read_json(p);
    v["schema"] = json!(schema);
    fs::write(p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}

fn assert_hint(out: &Output, what: &str) {
    let err = stderr(out);
    assert!(
        err.contains(HINT),
        "{what}: stderr must contain {HINT}: {}",
        show(out)
    );
    assert!(
        err.contains(VERSION),
        "{what}: stderr must contain the fde version {VERSION}: {}",
        show(out)
    );
}

fn assert_no_hint(out: &Output, what: &str) {
    let all = format!("{}{}", stdout(out), stderr(out));
    assert!(
        !all.contains(HINT),
        "{what}: must NOT mention {HINT}: {}",
        show(out)
    );
}

fn report(e: &Engagement) -> Output {
    e.fde(&["report"])
}

// ---- stop-gate runner (same shape as the other stop-gate tests)

fn stop_gate(state: &Path, active: bool) -> Output {
    let elsewhere = TempPlace::new("fde-t16r5-cwd-");
    let payload = json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": active,
        "transcript_path": "/dev/null",
        "hook_event_name": "Stop",
    });
    let mut child = Command::new(fde_bin())
        .current_dir(&elsewhere.path)
        .arg("stop-gate")
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde stop-gate");
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes());
    child.wait_with_output().expect("wait fde stop-gate")
}

// ---- newer schema => hint (one test per file kind)

#[test]
fn ledger_newer_schema_report_exit2_with_hint_and_version() {
    let e = red_target();
    set_schema(&target_dir(&e).join("evidence.json"), ledger_max() + 1);
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_hint(&out, "evidence.json");
}

#[test]
fn registration_newer_schema_report_exit2_with_hint_and_version() {
    let e = red_target();
    set_schema(
        &target_dir(&e).join("registration.json"),
        registration_max() + 1,
    );
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_hint(&out, "registration.json");
}

#[test]
fn ratification_newer_schema_report_exit2_with_hint_and_version() {
    let e = red_target();
    set_schema(
        &target_dir(&e).join("ratification.json"),
        ratification_max() + 1,
    );
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_hint(&out, "ratification.json");
}

#[test]
fn ask_approval_newer_schema_ratify_by_ask_has_hint() {
    let e = begun_target();
    let dir = target_dir(&e);
    let approval = json!({
        "schema": ask_max() + 1,
        "fingerprint": "0".repeat(64),
        "session_id": TEST_SESSION_ID,
        "recorded_at": 1,
        "items": ["R1"],
        "registration": "x",
    });
    fs::write(
        dir.join("ask-approval.json"),
        serde_json::to_vec(&approval).unwrap(),
    )
    .unwrap();
    let out = e.fde(&["ratify", "--by-ask"]);
    assert_ne!(code(&out), Some(0), "must not ratify: {}", show(&out));
    assert!(
        stderr(&out).contains("ask-approval.json"),
        "the command must have reached ask-approval.json: {}",
        show(&out)
    );
    assert_hint(&out, "ask-approval.json");
}

#[test]
fn env_state_newer_schema_report_has_hint() {
    let e = red_target();
    let dir = target_dir(&e);
    fs::write(
        dir.join("env-runs.json"),
        serde_json::to_vec(&json!({"schema": env_schema_max() + 1, "runs": []})).unwrap(),
    )
    .unwrap();
    let out = report(&e);
    assert!(
        format!("{}{}", stdout(&out), stderr(&out)).contains("env-runs.json"),
        "report must have reached env-runs.json: {}",
        show(&out)
    );
    let all = format!("{}{}", stdout(&out), stderr(&out));
    assert!(all.contains(HINT), "env-runs.json: {HINT}: {}", show(&out));
    assert!(
        all.contains(VERSION),
        "env-runs.json: version: {}",
        show(&out)
    );
}

#[test]
fn owner_newer_schema_forget_has_hint() {
    let e = begun_target();
    let dir = target_dir(&e);
    let owner = dir.join("owner.json");
    let mut v = read_json(&owner);
    assert!(v["owner"].as_str().is_some_and(|s| !s.is_empty()));
    v["schema"] = json!(owner_max() + 1);
    fs::write(&owner, serde_json::to_vec(&v).unwrap()).unwrap();
    let out = e.fde(&["forget"]);
    assert_ne!(code(&out), Some(0), "must refuse: {}", show(&out));
    assert!(
        stderr(&out).contains("owner.json"),
        "the command must have reached owner.json: {}",
        show(&out)
    );
    assert_hint(&out, "owner.json");
}

// ---- no hint for older / broken / empty

#[test]
fn ledger_schema_zero_has_no_hint() {
    let e = red_target();
    set_schema(&target_dir(&e).join("evidence.json"), 0);
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_no_hint(&out, "evidence.json schema 0");
}

#[test]
fn ledger_older_than_max_has_no_hint() {
    // The smallest legal schema (1) is below the max; it may be read or refused but never hinted.
    let e = red_target();
    set_schema(&target_dir(&e).join("evidence.json"), 1);
    let out = report(&e);
    assert_no_hint(&out, "evidence.json schema 1");
}

#[test]
fn broken_ledger_unknown_key_has_no_hint() {
    let e = red_target();
    let p = target_dir(&e).join("evidence.json");
    let mut v = read_json(&p);
    v["no_such_key_t16"] = json!(1);
    fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_no_hint(&out, "evidence.json unknown key");
}

#[test]
fn broken_ledger_wrong_type_has_no_hint() {
    let e = red_target();
    let p = target_dir(&e).join("evidence.json");
    let mut v = read_json(&p);
    v["schema"] = json!("four");
    fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_no_hint(&out, "evidence.json type mismatch");
}

#[test]
fn registration_schema_zero_has_no_hint() {
    let e = red_target();
    set_schema(&target_dir(&e).join("registration.json"), 0);
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_no_hint(&out, "registration.json schema 0");
}

#[test]
fn ratification_schema_zero_has_no_hint() {
    let e = red_target();
    set_schema(&target_dir(&e).join("ratification.json"), 0);
    let out = report(&e);
    assert_eq!(code(&out), Some(2), "report exit: {}", show(&out));
    assert_no_hint(&out, "ratification.json schema 0");
}

#[test]
fn owner_empty_has_no_hint() {
    let e = begun_target();
    let owner = target_dir(&e).join("owner.json");
    let mut v = read_json(&owner);
    v["owner"] = json!("");
    fs::write(&owner, serde_json::to_vec(&v).unwrap()).unwrap();
    let out = e.fde(&["forget"]);
    assert_ne!(code(&out), Some(0), "must refuse: {}", show(&out));
    assert_no_hint(&out, "owner.json empty owner");
}

#[test]
fn owner_schema_zero_has_no_hint() {
    let e = begun_target();
    let owner = target_dir(&e).join("owner.json");
    set_schema(&owner, 0);
    let out = e.fde(&["forget"]);
    assert_ne!(code(&out), Some(0), "must refuse: {}", show(&out));
    assert_no_hint(&out, "owner.json schema 0");
}

#[test]
fn ask_approval_schema_zero_has_no_hint() {
    let e = begun_target();
    let dir = target_dir(&e);
    let approval = json!({
        "schema": 0,
        "fingerprint": "0".repeat(64),
        "session_id": TEST_SESSION_ID,
        "recorded_at": 1,
        "items": ["R1"],
        "registration": "x",
    });
    fs::write(
        dir.join("ask-approval.json"),
        serde_json::to_vec(&approval).unwrap(),
    )
    .unwrap();
    let out = e.fde(&["ratify", "--by-ask"]);
    assert_ne!(code(&out), Some(0), "must not ratify: {}", show(&out));
    assert_no_hint(&out, "ask-approval.json schema 0");
}

// ---- stop-gate

#[test]
fn stop_gate_newer_ledger_first_stop_blocks_with_hint() {
    let e = red_target();
    set_schema(&target_dir(&e).join("evidence.json"), ledger_max() + 1);
    let out = stop_gate(&e.state.path, false);
    assert_eq!(code(&out), Some(0), "stop-gate exit: {}", show(&out));
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("stdout must be JSON ({err}): {}", show(&out)));
    assert_eq!(v["decision"], "block", "decision: {}", show(&out));
    assert!(
        v["reason"].as_str().unwrap_or("").contains(HINT),
        "reason must contain {HINT}: {}",
        show(&out)
    );
}

#[test]
fn stop_gate_newer_ledger_reentry_system_message_has_hint() {
    let e = red_target();
    set_schema(&target_dir(&e).join("evidence.json"), ledger_max() + 1);
    let out = stop_gate(&e.state.path, true);
    assert_eq!(code(&out), Some(0), "stop-gate exit: {}", show(&out));
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("stdout must be JSON ({err}): {}", show(&out)));
    assert!(
        v["systemMessage"].as_str().unwrap_or("").contains(HINT),
        "systemMessage must contain {HINT}: {}",
        show(&out)
    );
}

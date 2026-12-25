// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! R4 of spec fde-multisession (owner store), written by the test author, not
//! the implementer (CLAUDE.md 2(a)).
//! Run: `cargo test -p fde --test multisession_final`.
//!
//! Contract fixed here:
//!   - `<state>/targets/<key>/owner.json` = `{schema: 1, owner, registered_session,
//!     handover_from?}`; `fde begin` writes it BEFORE registration.json; no
//!     determinable session id (env absent/blank) => non-zero, nothing written.
//!   - registration.json keeps the pre-change shape (no new key).
//!   - `fde deliver` / `fde forget` of an owned target: owner or the
//!     session-master (`<SESSION_MASTER_HOME>/groups/<key>/state.json` `master`)
//!     only; owner.json absent = legacy = unowned (any same-project session);
//!     owner.json present but unreadable/blank owner => everything refused.
//!   - `fde run handover --to SESSION [TARGET]` rewrites only owner.json;
//!     `--by-ask` uses the approval `[fde-handover <key> <session>]` / `引き継ぐ`.
//!     (The spec fixes the marker and label; the CLI shape `--to S --by-ask`
//!     is this test's reading of "consumed by `fde run handover --by-ask`".)
//!   - `fde forget` removes owner.json LAST.
//!
//! Every fde child here sets CLAUDE_CODE_SESSION_ID explicitly or removes it.

mod common;
mod deliver_support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{
    code, fde_bin, parse_resolved, show, spec_toml, stderr, stdout, Engagement, TempPlace,
};
use deliver_support::{std_spec, Fx};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
const MASTER_VAR: &str = "SESSION_MASTER_HOME";
/// The session the shared helper registers `Fx` under.
const OWNER: &str = common::TEST_SESSION_ID;

// ------------------------------------------------------------------ plumbing

fn fde_as(
    cwd: &Path,
    state: &Path,
    master_home: &Path,
    session: Option<&str>,
    args: &[&str],
) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .args(args)
        .env("FDE_STATE_DIR", state)
        .env(MASTER_VAR, master_home);
    match session {
        Some(s) => c.env(SESSION_VAR, s),
        None => c.env_remove(SESSION_VAR),
    };
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.output().expect("spawn fde")
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A registered (begin + human ratify) target owned by `OWNER`, plus an empty
/// session-master home (so no master unless a test writes one).
struct W {
    fx: Fx,
    master_home: TempPlace,
}

impl W {
    fn new() -> W {
        W {
            fx: Fx::human(&std_spec()),
            master_home: TempPlace::new("fde-ms-master-"),
        }
    }
    fn dir(&self) -> PathBuf {
        self.fx.target_dir()
    }
    fn owner_path(&self) -> PathBuf {
        self.dir().join("owner.json")
    }
    fn reg_path(&self) -> PathBuf {
        self.dir().join("registration.json")
    }
    /// Turn the fixture into a legacy registration (no owner.json). Tolerates
    /// an already-absent file so the fixture is the same before and after the
    /// implementation.
    fn drop_owner(&self) {
        if self.owner_path().exists() {
            fs::remove_file(self.owner_path()).unwrap();
        }
    }
    fn run(&self, session: Option<&str>, args: &[&str]) -> Output {
        fde_as(
            &self.fx.root,
            &self.fx.state,
            &self.master_home.path,
            session,
            args,
        )
    }
    fn owner_json(&self) -> Value {
        serde_json::from_slice(&fs::read(self.owner_path()).expect("owner.json exists"))
            .expect("owner.json parses")
    }
    /// Make `master` the session-master of this repo group (fixture state.json).
    fn set_master(&self, master: &str) {
        let common = fs::canonicalize(self.fx.root.join(".git")).unwrap();
        let key = &sha_hex(common.to_str().unwrap().as_bytes())[..16];
        let dir = self.master_home.path.join("groups").join(key);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("state.json"),
            serde_json::to_vec(&json!({"master": master, "sessions": {}, "queue": []})).unwrap(),
        )
        .unwrap();
    }
    fn deliver(&self, session: Option<&str>) -> (Output, PathBuf) {
        let place = deliver_support::out_dir();
        let out = place.path.clone();
        let o = self.run(session, &["deliver", "--out", out.to_str().unwrap()]);
        std::mem::forget(place); // keep the dir for the caller's assertions
        (o, out)
    }
    fn assert_deliver_refused(&self, session: Option<&str>, what: &str) {
        let (o, out) = self.deliver(session);
        assert_ne!(
            code(&o),
            Some(0),
            "{what}: deliver must be refused: {}",
            show(&o)
        );
        assert!(
            fs::read_dir(&out).unwrap().next().is_none(),
            "{what}: nothing may be delivered"
        );
    }
    fn assert_deliver_allowed(&self, session: Option<&str>, what: &str) {
        let (o, out) = self.deliver(session);
        assert_eq!(code(&o), Some(0), "{what}: deliver must pass: {}", show(&o));
        assert!(
            fs::read_dir(&out).unwrap().next().is_some(),
            "{what}: documents written"
        );
    }
    fn assert_forget_refused(&self, session: Option<&str>, what: &str) {
        let o = self.run(session, &["forget"]);
        assert_ne!(
            code(&o),
            Some(0),
            "{what}: forget must be refused: {}",
            show(&o)
        );
        assert!(self.reg_path().is_file(), "{what}: registration must stay");
    }
    fn assert_forget_allowed(&self, session: Option<&str>, what: &str) {
        let o = self.run(session, &["forget"]);
        assert_eq!(code(&o), Some(0), "{what}: forget must pass: {}", show(&o));
        assert!(!self.reg_path().exists(), "{what}: registration removed");
    }
    /// Record a human approval through the real `fde ask-record` hook.
    fn approve(&self, question_tag: &str, label: &str, tool_id: &str) {
        let q = format!("確認してよいですか? {question_tag}");
        let qs = json!([{"question": q, "header": "確認",
            "options": [{"label": label, "description": "d"}, {"label": "しない", "description": "d"}],
            "multiSelect": false}]);
        let place = TempPlace::new("fde-ms-ans-");
        let tpath = place.path.join("transcript.jsonl");
        let line = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":tool_id,"name":"AskUserQuestion","input":{"questions": qs.clone()}}]}});
        fs::write(&tpath, format!("{line}\n")).unwrap();
        let payload = json!({
            "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
            "transcript_path": tpath, "tool_use_id": tool_id,
            "tool_input": {"questions": qs.clone()},
            "tool_response": {"questions": qs, "answers": {q: label}, "annotations": {}}
        });
        let mut c = Command::new(fde_bin());
        c.current_dir(&self.fx.root)
            .arg("ask-record")
            .env("FDE_STATE_DIR", &self.fx.state)
            .env_remove(SESSION_VAR)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().expect("spawn ask-record");
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        let out = child.wait_with_output().unwrap();
        assert_eq!(code(&out), Some(0), "ask-record: {}", show(&out));
    }
    fn forget_tag(&self) -> String {
        format!("[fde-forget {}]", self.fx.key)
    }
    fn handover_tag(&self, key: &str, session: &str) -> String {
        format!("[fde-handover {key} {session}]")
    }
}

/// A target registered by `fde begin` under `session` with a raw, owner-aware
/// run, for begin-specific tests.
struct B {
    e: Engagement,
    master_home: TempPlace,
}

impl B {
    fn new() -> B {
        let e = Engagement::new(&[("R1", "first")]);
        fs::write(&e.spec, spec_toml("ms-begin", &[("R1", "first")])).unwrap();
        B {
            e,
            master_home: TempPlace::new("fde-ms-bmaster-"),
        }
    }
    fn run(&self, session: Option<&str>, args: &[&str]) -> Output {
        fde_as(
            self.e.root(),
            &self.e.state.path,
            &self.master_home.path,
            session,
            args,
        )
    }
    fn key(&self) -> String {
        parse_resolved(&self.run(Some("sess-a"), &["resolve"])).1
    }
    /// The pre-scoping location `<state>/targets/<key>`.
    fn legacy_dir(&self) -> PathBuf {
        self.e.state.path.join("targets").join(self.key())
    }
    /// Every existing `<state>/*/*/targets/<key>` and `<state>/targets/<key>`.
    fn candidates(&self) -> Vec<PathBuf> {
        let key = self.key();
        let mut found = Vec::new();
        for user in fs::read_dir(&self.e.state.path).unwrap() {
            let user = user.unwrap();
            if user.file_name() == "targets" || !user.file_type().unwrap().is_dir() {
                continue;
            }
            for repo in fs::read_dir(user.path()).unwrap() {
                let c = repo.unwrap().path().join("targets").join(&key);
                if c.try_exists().unwrap() {
                    found.push(c);
                }
            }
        }
        let legacy = self.legacy_dir();
        if legacy.try_exists().unwrap() {
            found.push(legacy);
        }
        found
    }
    /// The one scoped directory `fde begin` registered; panics otherwise.
    fn dir(&self) -> PathBuf {
        let mut found = self.candidates();
        assert_eq!(found.len(), 1, "exactly one target dir: {found:?}");
        assert_ne!(found[0], self.legacy_dir(), "the target dir must be scoped");
        found.remove(0)
    }
    fn begin(&self, session: Option<&str>) -> Output {
        self.run(session, &["begin", "--spec", self.e.spec_str()])
    }
}

// ------------------------------------------------------------------ begin

#[test]
fn begin_without_session_id_registers_nothing() {
    let b = B::new();
    let o = b.begin(None);
    assert_ne!(
        code(&o),
        Some(0),
        "begin with no session id must refuse: {}",
        show(&o)
    );
    let found = b.candidates();
    assert_eq!(found.len(), 0, "no target dir: {found:?}");
    let checked = if found.is_empty() {
        vec![b.legacy_dir()]
    } else {
        found
    };
    for d in checked {
        assert!(!d.join("owner.json").exists(), "no owner.json");
        assert!(
            !d.join("registration.json").exists(),
            "no registration.json"
        );
    }
}

#[test]
fn begin_with_blank_session_id_registers_nothing() {
    for blank in ["", "   "] {
        let b = B::new();
        let o = b.begin(Some(blank));
        assert_ne!(
            code(&o),
            Some(0),
            "begin with blank session id {blank:?} must refuse: {}",
            show(&o)
        );
        let found = b.candidates();
        assert_eq!(found.len(), 0, "no target dir ({blank:?}): {found:?}");
        let checked = if found.is_empty() {
            vec![b.legacy_dir()]
        } else {
            found
        };
        for d in checked {
            assert!(!d.join("owner.json").exists(), "no owner.json ({blank:?})");
            assert!(
                !d.join("registration.json").exists(),
                "no registration.json ({blank:?})"
            );
        }
    }
}

#[test]
fn begin_with_session_id_writes_owner_and_registration() {
    let b = B::new();
    let o = b.begin(Some("sess-a"));
    assert_eq!(code(&o), Some(0), "begin: {}", show(&o));
    let d = b.dir();
    assert!(
        d.join("registration.json").is_file(),
        "registration.json written"
    );
    let v: Value = serde_json::from_slice(&fs::read(d.join("owner.json")).expect("owner.json"))
        .expect("owner.json parses");
    assert_eq!(v["schema"], json!(1), "{v}");
    assert_eq!(v["owner"], json!("sess-a"), "{v}");
    assert_eq!(v["registered_session"], json!("sess-a"), "{v}");
}

/// Copy of the pre-change `Registration` (ratify.rs), `deny_unknown_fields`.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OldRegistration {
    schema: u32,
    root: PathBuf,
    spec: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repo: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registered_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registered_from: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    registered_from_undetermined: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nonce: Option<String>,
}

fn assert_old_shape(bytes: &[u8], what: &str) {
    let old: OldRegistration = serde_json::from_slice(bytes).unwrap_or_else(|e| {
        panic!("{what}: registration.json must parse with the old deny_unknown_fields shape: {e}")
    });
    let mut again = serde_json::to_vec_pretty(&old).unwrap();
    again.push(b'\n');
    assert_eq!(
        again, bytes,
        "{what}: bytes must equal the pre-change writer's output (no new key)"
    );
}

#[test]
fn registration_json_keeps_the_pre_change_shape_after_begin() {
    let b = B::new();
    let o = b.begin(Some("sess-a"));
    assert_eq!(code(&o), Some(0), "begin: {}", show(&o));
    let bytes = fs::read(b.dir().join("registration.json")).unwrap();
    assert_old_shape(&bytes, "after begin");
    // Control that makes the check mean something: owner.json is where the
    // owner lives, so registration.json must not name the session.
    assert!(
        b.dir().join("owner.json").is_file(),
        "owner lives in the separate owner.json"
    );
}

#[test]
fn owner_json_write_failure_registers_nothing() {
    let b = B::new();
    // Planted before begin, so no scoped dir exists yet: the unmigrated location.
    let d = b.legacy_dir();
    fs::create_dir_all(d.join("owner.json")).unwrap(); // a directory in the way
    let o = b.begin(Some("sess-a"));
    assert_ne!(
        code(&o),
        Some(0),
        "owner.json write failure must fail begin: {}",
        show(&o)
    );
    assert!(
        !d.join("registration.json").exists(),
        "nothing registered when owner.json cannot be written"
    );
}

#[test]
fn a_leftover_owner_json_without_registration_is_overwritten_by_begin() {
    let b = B::new();
    // Planted before begin, so no scoped dir exists yet: the unmigrated location.
    let d = b.legacy_dir();
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("owner.json"),
        json!({"schema": 1, "owner": "sess-old", "registered_session": "sess-old"}).to_string(),
    )
    .unwrap();
    let o = b.begin(Some("sess-new"));
    assert_eq!(code(&o), Some(0), "begin: {}", show(&o));
    let v: Value = serde_json::from_slice(&fs::read(d.join("owner.json")).unwrap()).unwrap();
    assert_eq!(v["owner"], json!("sess-new"), "{v}");
}

// ------------------------------------------------------------------ owner rule

#[test]
fn deliver_is_restricted_to_owner_or_master() {
    let w = W::new();
    w.fx.complete();
    w.fx.assert_report(0, "complete human target");
    w.assert_deliver_refused(Some("sess-b"), "other session");
    w.assert_deliver_refused(None, "no session id on an owned target");
    w.set_master("sess-m");
    w.assert_deliver_allowed(Some("sess-m"), "master");
    w.assert_deliver_allowed(Some(OWNER), "owner");
}

#[test]
fn deliver_is_refused_when_master_state_is_absent_or_unreadable() {
    let w = W::new();
    w.fx.complete();
    w.assert_deliver_refused(Some("sess-m"), "no master state at all");
    let common = fs::canonicalize(w.fx.root.join(".git")).unwrap();
    let key = &sha_hex(common.to_str().unwrap().as_bytes())[..16];
    let dir = w.master_home.path.join("groups").join(key);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("state.json"), "not json {").unwrap();
    w.assert_deliver_refused(Some("sess-m"), "unreadable master state");
    w.assert_deliver_allowed(
        Some(OWNER),
        "owner still passes with unreadable master state",
    );
}

#[test]
fn forget_is_restricted_to_owner_or_master() {
    let w = W::new();
    w.assert_forget_refused(Some("sess-b"), "other session");
    w.assert_forget_refused(None, "no session id on an owned target");
    w.set_master("sess-m");
    w.assert_forget_allowed(Some("sess-m"), "master");

    let w2 = W::new();
    w2.assert_forget_refused(Some("sess-b"), "other session (2)");
    w2.assert_forget_allowed(Some(OWNER), "owner");
}

#[test]
fn forget_is_refused_when_master_state_is_absent_and_caller_is_not_owner() {
    let w = W::new();
    w.assert_forget_refused(Some("sess-m"), "no master state");
    assert!(w.owner_path().is_file(), "owner.json untouched");
}

#[test]
fn corrupt_owner_json_refuses_every_owner_gated_action() {
    for (label, body) in [
        ("empty", ""),
        ("invalid json", "{not json"),
        (
            "blank owner",
            r#"{"schema":1,"owner":"  ","registered_session":"x"}"#,
        ),
    ] {
        let w = W::new();
        w.fx.complete();
        fs::write(w.owner_path(), body).unwrap();
        w.set_master("sess-m");
        w.assert_deliver_refused(Some(OWNER), &format!("{label}: deliver as the old owner"));
        w.assert_deliver_refused(Some("sess-m"), &format!("{label}: deliver as master"));
        w.assert_forget_refused(Some(OWNER), &format!("{label}: forget as the old owner"));
        w.assert_forget_refused(Some("sess-m"), &format!("{label}: forget as master"));
    }
}

// ------------------------------------------------------------------ legacy

#[test]
fn legacy_registration_without_owner_json_is_unowned() {
    let w = W::new();
    w.fx.complete();
    w.drop_owner();
    w.assert_deliver_allowed(
        Some("sess-b"),
        "legacy: any same-project session may deliver",
    );
    let r = w.run(Some("sess-b"), &["report"]);
    assert!(
        stdout(&r).contains("owner: unowned (legacy registration)"),
        "report prints the unowned-legacy line: {}",
        show(&r)
    );
    w.assert_forget_allowed(
        Some("sess-b"),
        "legacy: any same-project session may forget",
    );
}

// ------------------------------------------------------------------ handover

#[test]
fn handover_by_owner_rewrites_only_owner_json() {
    let w = W::new();
    w.fx.complete();
    let reg_before = fs::read(w.reg_path()).unwrap();
    let st = w.run(Some(OWNER), &["status"]);
    assert_eq!(code(&st), Some(0), "premise: ratified: {}", show(&st));
    let o = w.run(Some(OWNER), &["run", "handover", "--to", "sess-c"]);
    assert_eq!(code(&o), Some(0), "owner hands over: {}", show(&o));
    assert_eq!(w.owner_json()["owner"], json!("sess-c"));
    assert_eq!(
        w.owner_json()["registered_session"],
        json!(OWNER),
        "registered_session keeps naming the registrant"
    );
    assert_eq!(
        sha_hex(&fs::read(w.reg_path()).unwrap()),
        sha_hex(&reg_before),
        "registration.json bytes are identical after handover"
    );
    let st = w.run(Some("sess-c"), &["status"]);
    assert_eq!(
        code(&st),
        Some(0),
        "ratification still verifies: {}",
        show(&st)
    );
    w.assert_forget_refused(Some(OWNER), "the previous owner is refused after handover");
    w.assert_deliver_allowed(Some("sess-c"), "the new owner delivers");
}

#[test]
fn handover_by_master_works_and_a_third_session_is_refused() {
    let w = W::new();
    w.set_master("sess-m");
    let o = w.run(Some("sess-x"), &["run", "handover", "--to", "sess-c"]);
    assert_ne!(code(&o), Some(0), "third session refused: {}", show(&o));
    assert_eq!(w.owner_json()["owner"], json!(OWNER), "owner unchanged");
    let reg_before = fs::read(w.reg_path()).unwrap();
    let o = w.run(Some("sess-m"), &["run", "handover", "--to", "sess-c"]);
    assert_eq!(code(&o), Some(0), "master hands over: {}", show(&o));
    assert_eq!(w.owner_json()["owner"], json!("sess-c"));
    assert_eq!(
        fs::read(w.reg_path()).unwrap(),
        reg_before,
        "registration.json untouched"
    );
}

#[test]
fn handover_of_a_legacy_target_creates_owner_json_only() {
    let w = W::new();
    w.drop_owner();
    let reg_before = fs::read(w.reg_path()).unwrap();
    let o = w.run(Some("sess-b"), &["run", "handover", "--to", "sess-c"]);
    assert_eq!(code(&o), Some(0), "legacy handover: {}", show(&o));
    assert_eq!(w.owner_json()["owner"], json!("sess-c"));
    assert_eq!(
        fs::read(w.reg_path()).unwrap(),
        reg_before,
        "registration.json untouched"
    );
}

#[test]
fn handover_without_a_session_id_is_refused() {
    let w = W::new();
    let o = w.run(None, &["run", "handover", "--to", "sess-c"]);
    assert_ne!(code(&o), Some(0), "{}", show(&o));
    assert_eq!(w.owner_json()["owner"], json!(OWNER));
}

// ------------------------------------------------------------------ by-ask routes

#[test]
fn forget_by_ask_works_with_dead_owner_and_no_master() {
    let w = W::new();
    // Dead owner: nobody runs as OWNER; no master state exists. The caller is
    // a stranger session.
    let o = w.run(Some("sess-z"), &["forget", "--by-ask"]);
    assert_ne!(
        code(&o),
        Some(0),
        "no approval recorded => refused: {}",
        show(&o)
    );
    assert!(w.reg_path().is_file(), "nothing removed without approval");
    w.approve(&w.forget_tag(), "削除する", "toolu_MS_FORGET");
    let o = w.run(Some("sess-z"), &["forget", "--by-ask"]);
    assert_eq!(code(&o), Some(0), "approved forget --by-ask: {}", show(&o));
    assert!(!w.reg_path().exists(), "registration removed");
    assert!(!w.owner_path().exists(), "owner.json removed with it");
}

#[test]
fn a_ratify_approval_does_not_authorize_forget_by_ask() {
    let w = W::new();
    let spec = fs::read(&w.fx.spec).unwrap();
    let tag = format!("[fde-ratify {} {}]", w.fx.key, sha_hex(&spec));
    w.approve(&tag, "批准", "toolu_MS_RATIFY");
    let o = w.run(Some("sess-z"), &["forget", "--by-ask"]);
    assert_ne!(
        code(&o),
        Some(0),
        "批准 must not authorize forget: {}",
        show(&o)
    );
    assert!(w.reg_path().is_file());
    assert!(w.owner_path().is_file());
}

#[test]
fn handover_by_ask_works_with_dead_owner_and_no_master() {
    let w = W::new();
    let reg_before = fs::read(w.reg_path()).unwrap();
    let o = w.run(
        Some("sess-z"),
        &["run", "handover", "--to", "sess-d", "--by-ask"],
    );
    assert_ne!(
        code(&o),
        Some(0),
        "no approval recorded => refused: {}",
        show(&o)
    );
    assert_eq!(w.owner_json()["owner"], json!(OWNER));

    // An approval for a different session does not apply.
    w.approve(
        &w.handover_tag(&w.fx.key, "sess-e"),
        "引き継ぐ",
        "toolu_MS_HO_E",
    );
    let o = w.run(
        Some("sess-z"),
        &["run", "handover", "--to", "sess-d", "--by-ask"],
    );
    assert_ne!(
        code(&o),
        Some(0),
        "approval for sess-e must not apply to sess-d: {}",
        show(&o)
    );
    assert_eq!(w.owner_json()["owner"], json!(OWNER));

    // An approval for a different key does not apply.
    w.approve(
        &w.handover_tag("other-key-0000", "sess-d"),
        "引き継ぐ",
        "toolu_MS_HO_K",
    );
    let o = w.run(
        Some("sess-z"),
        &["run", "handover", "--to", "sess-d", "--by-ask"],
    );
    assert_ne!(
        code(&o),
        Some(0),
        "approval for another key must not apply: {}",
        show(&o)
    );
    assert_eq!(w.owner_json()["owner"], json!(OWNER));

    // The matching approval works and rewrites only owner.json.
    w.approve(
        &w.handover_tag(&w.fx.key, "sess-d"),
        "引き継ぐ",
        "toolu_MS_HO_D",
    );
    let o = w.run(
        Some("sess-z"),
        &["run", "handover", "--to", "sess-d", "--by-ask"],
    );
    assert_eq!(code(&o), Some(0), "approved handover: {}", show(&o));
    assert_eq!(w.owner_json()["owner"], json!("sess-d"));
    assert_eq!(
        fs::read(w.reg_path()).unwrap(),
        reg_before,
        "registration.json untouched"
    );
}

#[test]
fn a_forget_approval_does_not_authorize_handover() {
    let w = W::new();
    w.approve(&w.forget_tag(), "削除する", "toolu_MS_FORGET2");
    let o = w.run(
        Some("sess-z"),
        &["run", "handover", "--to", "sess-d", "--by-ask"],
    );
    assert_ne!(
        code(&o),
        Some(0),
        "削除する must not authorize handover: {}",
        show(&o)
    );
    assert_eq!(w.owner_json()["owner"], json!(OWNER));
    assert!(w.reg_path().is_file());
}

// ------------------------------------------------------------------ B1: present-but-not-a-regular-file

fn assert_not_legacy_report(w: &W, what: &str) {
    let r = w.run(Some("sess-b"), &["report"]);
    assert!(
        !stdout(&r).contains("unowned (legacy"),
        "{what}: a PRESENT non-regular owner.json is corrupt, never legacy: {}",
        show(&r)
    );
}

#[test]
fn owner_json_as_directory_is_corrupt_not_legacy() {
    let w = W::new();
    w.fx.complete();
    w.drop_owner();
    fs::create_dir_all(w.owner_path()).unwrap();
    w.assert_deliver_refused(Some("sess-b"), "owner.json dir: non-owner deliver");
    w.assert_forget_refused(Some("sess-b"), "owner.json dir: non-owner forget");
    assert_not_legacy_report(&w, "owner.json dir");
}

#[test]
fn owner_json_as_symlink_is_corrupt_not_legacy() {
    let w = W::new();
    w.fx.complete();
    let real = w.dir().join("owner-real.json");
    fs::copy(w.owner_path(), &real).unwrap();
    w.drop_owner();
    std::os::unix::fs::symlink(&real, w.owner_path()).unwrap();
    w.assert_deliver_refused(Some("sess-b"), "owner.json symlink: non-owner deliver");
    w.assert_forget_refused(Some("sess-b"), "owner.json symlink: non-owner forget");
    assert_not_legacy_report(&w, "owner.json symlink");
}

#[test]
fn control_real_owner_with_regular_owner_json_still_succeeds() {
    let w = W::new();
    w.fx.complete();
    assert!(w.owner_path().is_file());
    w.assert_deliver_refused(Some("sess-b"), "control: non-owner is refused");
    w.assert_deliver_allowed(Some(OWNER), "control: owner delivers");
    w.assert_forget_allowed(Some(OWNER), "control: owner forgets");
}

#[test]
fn control_absent_owner_json_stays_legacy() {
    let w = W::new();
    w.fx.complete();
    w.drop_owner();
    assert!(!w.owner_path().exists());
    let r = w.run(Some("sess-b"), &["report"]);
    assert!(
        stdout(&r).contains("unowned (legacy"),
        "absent owner.json is legacy: {}",
        show(&r)
    );
    w.assert_forget_allowed(Some("sess-b"), "control: legacy forget");
}

// ------------------------------------------------------------------ forget order

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "macOS only: uses chflags (uchg) to make a file immutable, which Linux does not have"
)]
fn forget_removes_registration_before_owner_json_and_never_orphans_a_registration() {
    // Ordering observation: make owner.json undeletable while it stays a
    // valid REGULAR file (so the owner check passes as the owner): the macOS
    // user-immutable flag makes unlink fail with EPERM. A forget that removes
    // owner.json LAST has already removed registration.json when that step
    // fails; one that removed owner.json first would stop with the
    // registration still present.
    let w = W::new();
    assert!(w.owner_path().is_file());
    let flag = |f: &str| {
        let st = Command::new("chflags")
            .arg(f)
            .arg(w.owner_path())
            .status()
            .expect("chflags");
        assert!(st.success(), "chflags {f}");
    };
    flag("uchg");
    struct Unlock<'a>(&'a dyn Fn(&str));
    impl Drop for Unlock<'_> {
        fn drop(&mut self) {
            (self.0)("nouchg");
        }
    }
    let _unlock = Unlock(&flag);
    let o = w.run(Some(OWNER), &["forget"]);
    assert_ne!(
        code(&o),
        Some(0),
        "an owner.json that cannot be removed must fail the forget: {}",
        show(&o)
    );
    assert!(
        !w.reg_path().exists(),
        "registration.json is removed before owner.json is attempted"
    );
    assert!(
        w.owner_path().is_file(),
        "owner.json is the last thing standing"
    );
}

#[test]
fn forget_failing_on_registration_leaves_owner_json_present() {
    // Fault injection: registration.json cannot be removed (a non-empty
    // directory in its place) => non-zero and owner.json still present.
    let w = W::new();
    fs::remove_file(w.reg_path()).unwrap();
    fs::create_dir_all(w.reg_path()).unwrap();
    fs::write(w.reg_path().join("pin"), "x").unwrap();
    let o = w.run(Some(OWNER), &["forget"]);
    assert_ne!(
        code(&o),
        Some(0),
        "undeletable registration must fail: {}",
        show(&o)
    );
    assert!(
        w.owner_path().is_file(),
        "never a registration without owner.json: {}",
        stderr(&o)
    );
}

#[test]
fn successful_forget_leaves_no_owner_json() {
    let w = W::new();
    w.assert_forget_allowed(Some(OWNER), "owner");
    assert!(!w.owner_path().exists(), "owner.json removed");
}

// Bin unit tests (no lib target): unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 + R2(F10) of spec env-confine. Included from ask.rs by one line:
//! `#[cfg(test)] #[path = "ask/push_grant_tests.rs"] mod push_grant_tests;`
//! Run: `cargo test -p fde --bin fde push_grant_issue_` and `... push_grant_cross_`.
//!
//! ASSUMPTIONS THE IMPLEMENTER MUST FOLLOW (the spec does not fix them):
//! * `pub fn record_at(payload: &str, state_dir: &Path, home: &Path, now: Option<u64>)
//!   -> Vec<String>` in `ask.rs` (notes to print); `record` calls it with the
//!   account home (getpwuid pw_dir) and `Some(system clock)` / `None`.
//! * `now = None` writes nothing and a note contains "clock" (case-insensitive).
//! * An unwritable home writes nothing and returns at least one non-empty note.
//! * The grant JSON holds remote_url, remote_ref, sha, issued_at, expires_at (u64
//!   seconds) and the payload session id (key name free; the test looks for the
//!   string `sess-grant` anywhere in the JSON).
//! * Checker CLI: `python3 .githooks/check-push-grant.py <remote-name>
//!   <remote-url> <pre-push stdin text> [--grant-dir <dir>]`; exit 0 = covered.
//! * The grep test inspects only fns of ask.rs named `*record_at*` / `*grant*`
//!   and requires `record_at` to exist there.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{record_at, APPROVE_LABEL, PUSH_GRANT_LABEL, PUSH_GRANT_TTL_SECS};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const ZERO: &str = "0000000000000000000000000000000000000000";
const URL: &str = "https://example.invalid/org/repo.git";
const TOOL_USE_ID: &str = "toolu_GRANT";
const NOW: u64 = 1_800_000_000;

/// Serialises every test of this file: one of them sets HOME/FDE_STATE_DIR.
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Fx {
    _dir: tempfile::TempDir,
    home: PathBuf,
    state: PathBuf,
    transcript: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("fde-grant-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        let state = root.join("state");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&state).unwrap();
        Fx {
            transcript: root.join("transcript.jsonl"),
            _dir: dir,
            home,
            state,
        }
    }

    fn questions(question: &str) -> Value {
        json!([{"question": question, "header": "push",
            "options": [{"label": PUSH_GRANT_LABEL, "description": "d"},
                        {"label": "いいえ", "description": "d"}],
            "multiSelect": false}])
    }

    /// Writes the transcript holding the model's own AskUserQuestion tool_use.
    fn write_transcript(&self, question: &str) {
        let lines = [
            json!({"type":"user","message":{"role":"user","content":"hi"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":TOOL_USE_ID,"name":"AskUserQuestion",
                 "input":{"questions": Self::questions(question)}}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(&self.transcript, body).unwrap();
    }

    /// The honest payload Claude Code sends after the human answered.
    fn payload(&self, question: &str, answer: &str) -> Value {
        let qs = Self::questions(question);
        json!({
            "session_id": "sess-grant", "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion", "tool_use_id": TOOL_USE_ID,
            "transcript_path": self.transcript.to_str().unwrap(),
            "tool_input": {"questions": qs.clone(), "answers": {question: answer}},
            "tool_response": {"questions": qs, "answers": {question: answer}, "annotations": {}}
        })
    }

    fn run(&self, payload: &Value, now: Option<u64>) -> Vec<String> {
        record_at(&payload.to_string(), &self.state, &self.home, now)
    }

    /// Honest run for `question` (transcript written to match).
    fn approve(&self, question: &str, now: Option<u64>) -> Vec<String> {
        self.write_transcript(question);
        self.run(&self.payload(question, PUSH_GRANT_LABEL), now)
    }

    fn grant_dir(&self) -> PathBuf {
        self.home.join(".fde").join("push-grants")
    }

    fn grants(&self) -> Vec<PathBuf> {
        files_under(&self.home)
    }
}

fn marker(url: &str, rref: &str, sha: &str) -> String {
    format!("このpushを許可しますか? [push-grant {url} {rref} {sha}]")
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    // Fail closed: only a missing directory means "nothing written"; any
    // other read error panics instead of reading as an empty set.
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => panic!("cannot read {}: {e}", dir.display()),
    };
    for e in rd {
        let p = e.expect("readable directory entry").path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn expected_name(sha: &str, rref: &str) -> String {
    format!("{sha}-{}.json", sha256_hex(rref))
}

// ------------------------------------------------------------ positives

#[test]
fn push_grant_issue_approved_with_proof_writes_one_grant() {
    let _g = lock();
    let fx = Fx::new();
    let notes = fx.approve(&marker(URL, "refs/heads/main", SHA), Some(NOW));
    let files = fx.grants();
    assert_eq!(
        files.len(),
        1,
        "exactly one file expected: {files:?} {notes:?}"
    );
    let f = &files[0];
    assert_eq!(f.parent().unwrap(), fx.grant_dir());
    assert_eq!(
        f.file_name().unwrap().to_str().unwrap(),
        expected_name(SHA, "refs/heads/main")
    );
    let v: Value = serde_json::from_str(&fs::read_to_string(f).unwrap()).unwrap();
    assert_eq!(v["remote_url"], URL);
    assert_eq!(v["remote_ref"], "refs/heads/main");
    assert_eq!(v["sha"], SHA);
    assert_eq!(v["issued_at"].as_u64(), Some(NOW));
    assert_eq!(v["expires_at"].as_u64(), Some(NOW + 3600));
    assert!(
        v.to_string().contains("sess-grant"),
        "the session id must be in the grant: {v}"
    );
}

#[test]
fn push_grant_issue_label_ttl_constants_are_the_new_ones() {
    assert_eq!(PUSH_GRANT_LABEL, "push を許可する");
    assert_ne!(PUSH_GRANT_LABEL, APPROVE_LABEL);
    assert_eq!(PUSH_GRANT_TTL_SECS, 3600);
}

#[test]
fn push_grant_issue_the_ratify_label_on_a_push_grant_question_writes_nothing() {
    let _g = lock();
    let fx = Fx::new();
    let q = marker(URL, "refs/heads/main", SHA);
    fx.write_transcript(&q);
    fx.run(&fx.payload(&q, APPROVE_LABEL), Some(NOW));
    assert!(fx.grants().is_empty(), "{:?}", fx.grants());
    // twin: the dedicated label on the same fixture writes
    fx.run(&fx.payload(&q, PUSH_GRANT_LABEL), Some(NOW));
    assert_eq!(fx.grants().len(), 1);
}

#[test]
fn push_grant_issue_a_tag_ref_marker_writes_nothing() {
    let _g = lock();
    let fx = Fx::new();
    fx.approve(&marker(URL, "refs/tags/v1.2.3", SHA), Some(NOW));
    assert!(fx.grants().is_empty(), "{:?}", fx.grants());
    // twin: the main marker on the same fixture writes
    fx.approve(&marker(URL, "refs/heads/main", SHA), Some(NOW));
    assert_eq!(fx.grants().len(), 1);
}

#[test]
fn push_grant_issue_all_zero_sha_is_a_valid_delete_marker() {
    let _g = lock();
    let fx = Fx::new();
    fx.approve(&marker(URL, "refs/heads/main", ZERO), Some(NOW));
    let files = fx.grants();
    assert_eq!(files.len(), 1, "{files:?}");
    let name = files[0].file_name().unwrap().to_str().unwrap().to_string();
    assert!(name.starts_with(&format!("{ZERO}-")), "{name}");
    assert_eq!(name, expected_name(ZERO, "refs/heads/main"));
    let v: Value = serde_json::from_str(&fs::read_to_string(&files[0]).unwrap()).unwrap();
    assert_eq!(v["sha"], ZERO);
}

#[test]
fn push_grant_issue_explicit_now_is_the_issued_at() {
    let _g = lock();
    let fx = Fx::new();
    fx.approve(&marker(URL, "refs/heads/main", SHA), Some(1_234_567));
    let files = fx.grants();
    assert_eq!(files.len(), 1, "{files:?}");
    let v: Value = serde_json::from_str(&fs::read_to_string(&files[0]).unwrap()).unwrap();
    assert_eq!(v["issued_at"].as_u64(), Some(1_234_567));
    assert_eq!(v["expires_at"].as_u64(), Some(1_234_567 + 3600));
}

// ------------------------------------------------------------ negatives (each fixture's twin is the first test)

#[test]
fn push_grant_issue_a_different_answer_writes_nothing() {
    let _g = lock();
    let fx = Fx::new();
    let q = marker(URL, "refs/heads/main", SHA);
    fx.write_transcript(&q);
    fx.run(&fx.payload(&q, "いいえ"), Some(NOW));
    assert!(fx.grants().is_empty(), "{:?}", fx.grants());
}

#[test]
fn push_grant_issue_an_absent_tool_response_writes_nothing() {
    let _g = lock();
    let fx = Fx::new();
    let q = marker(URL, "refs/heads/main", SHA);
    fx.write_transcript(&q);
    let mut p = fx.payload(&q, PUSH_GRANT_LABEL);
    p.as_object_mut().unwrap().remove("tool_response");
    fx.run(&p, Some(NOW));
    assert!(fx.grants().is_empty(), "{:?}", fx.grants());
}

#[test]
fn push_grant_issue_missing_proof_writes_nothing() {
    let _g = lock();
    let fx = Fx::new();
    let q = marker(URL, "refs/heads/main", SHA);
    fx.write_transcript(&q);
    for strip in ["transcript_path", "tool_use_id"] {
        let mut p = fx.payload(&q, PUSH_GRANT_LABEL);
        p.as_object_mut().unwrap().remove(strip);
        fx.run(&p, Some(NOW));
        assert!(fx.grants().is_empty(), "without {strip}: {:?}", fx.grants());
    }
    // A transcript whose tool_use did not ask this question is no proof.
    fx.write_transcript("a different question [push-grant x y z]");
    fx.run(&fx.payload(&q, PUSH_GRANT_LABEL), Some(NOW));
    assert!(fx.grants().is_empty(), "{:?}", fx.grants());
}

#[test]
fn push_grant_issue_malformed_markers_write_nothing() {
    let _g = lock();
    let fx = Fx::new();
    let upper = SHA.to_uppercase();
    let short = &SHA[..39];
    let long = format!("{SHA}0");
    let cases = [
        marker(URL, "refs/heads/main", &upper),
        marker(URL, "refs/heads/main", short),
        marker(URL, "refs/heads/main", &long),
        // remote-url field missing: only ref and sha
        "このpushを許可しますか? [push-grant refs/heads/main 0123456789abcdef0123456789abcdef01234567]"
            .to_string(),
        marker(URL, "refs/heads/feature", SHA),
        marker(URL, "refs/remotes/origin/main", SHA),
        marker(URL, "main", SHA),
        // not a marker at all
        "このpushを許可しますか? [push-grant]".to_string(),
    ];
    for q in cases {
        fx.approve(&q, Some(NOW));
        assert!(fx.grants().is_empty(), "{q:?} wrote {:?}", fx.grants());
    }
    // the fixture itself is fine: the twin writes
    fx.approve(&marker(URL, "refs/heads/main", SHA), Some(NOW));
    assert_eq!(fx.grants().len(), 1);
}

#[test]
fn push_grant_issue_the_clock_unreadable_writes_nothing_and_names_the_clock() {
    let _g = lock();
    let fx = Fx::new();
    let notes = fx.approve(&marker(URL, "refs/heads/main", SHA), None);
    assert!(fx.grants().is_empty(), "{:?}", fx.grants());
    let joined = notes.join("\n").to_lowercase();
    assert!(
        joined.contains("clock"),
        "the note must name the clock, got {notes:?}"
    );
    // twin
    fx.approve(&marker(URL, "refs/heads/main", SHA), Some(NOW));
    assert_eq!(fx.grants().len(), 1);
}

#[test]
fn push_grant_issue_an_unwritable_home_writes_nothing_and_says_why() {
    let _g = lock();
    let mut fx = Fx::new();
    let blocker = fx.home.join("regular-file");
    fs::write(&blocker, "x").unwrap();
    fx.home = blocker.join("under-a-file");
    let q = marker(URL, "refs/heads/main", SHA);
    let notes = fx.approve(&q, Some(NOW));
    assert!(!fx.home.exists(), "nothing may be created under a file");
    assert!(
        notes.iter().any(|n| !n.trim().is_empty()),
        "a note naming the reason is required: {notes:?}"
    );
}

// ------------------------------------------------------------ F1: the account home, never the environment

#[test]
fn push_grant_issue_home_and_state_dir_env_do_not_steer_the_grant() {
    let _g = lock();
    let fx = Fx::new();
    let decoy_home = fx.state.parent().unwrap().join("decoy-home");
    let decoy_state = fx.state.parent().unwrap().join("decoy-state");
    fs::create_dir_all(&decoy_home).unwrap();
    fs::create_dir_all(&decoy_state).unwrap();
    let old_home = std::env::var_os("HOME");
    let old_state = std::env::var_os("FDE_STATE_DIR");
    std::env::set_var("HOME", &decoy_home);
    std::env::set_var("FDE_STATE_DIR", &decoy_state);
    let q = marker(URL, "refs/heads/main", SHA);
    fx.write_transcript(&q);
    let notes = record_at(
        &fx.payload(&q, PUSH_GRANT_LABEL).to_string(),
        &decoy_state,
        &fx.home,
        Some(NOW),
    );
    match old_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    match old_state {
        Some(v) => std::env::set_var("FDE_STATE_DIR", v),
        None => std::env::remove_var("FDE_STATE_DIR"),
    }
    assert_eq!(
        fx.grants().len(),
        1,
        "grant lands under the injected home: {notes:?}"
    );
    assert!(
        files_under(&decoy_home).is_empty(),
        "{:?}",
        files_under(&decoy_home)
    );
    assert!(
        files_under(&decoy_state).is_empty(),
        "{:?}",
        files_under(&decoy_state)
    );
    assert!(
        files_under(&fx.state).is_empty(),
        "{:?}",
        files_under(&fx.state)
    );
}

// ------------------------------------------------------------ F11: no clock override in the issuer

/// The text of every fn in ask.rs whose name mentions `record_at` or `grant`.
fn grant_fn_text(src: &str) -> String {
    let mut out = String::new();
    let mut cur: Option<String> = None;
    for l in src.lines() {
        let is_fn =
            (l.starts_with("fn ") || l.starts_with("pub fn ") || l.starts_with("pub(crate) fn "))
                && (l.contains("record_at") || l.contains("grant"));
        let top_item =
            !l.is_empty() && !l.starts_with(' ') && !l.starts_with('}') && !l.starts_with("//");
        if is_fn {
            if let Some(c) = cur.take() {
                out.push_str(&c);
            }
            cur = Some(String::new());
        } else if top_item {
            if let Some(c) = cur.take() {
                out.push_str(&c);
            }
        }
        if let Some(c) = cur.as_mut() {
            c.push_str(l);
            c.push('\n');
        }
    }
    if let Some(c) = cur {
        out.push_str(&c);
    }
    out
}

#[test]
fn push_grant_issue_grant_code_reads_no_environment_variable() {
    let src = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/ask.rs")).unwrap();
    let text = grant_fn_text(&src);
    assert!(
        text.contains("record_at"),
        "no record_at fn found in ask.rs: the issuer core is missing"
    );
    for needle in ["env::var(", "env::var_os(", "env::vars("] {
        assert!(
            !text.contains(needle),
            "the grant code must not read the environment ({needle})"
        );
    }
}

// ------------------------------------------------------------ R2 cross tests (issuer -> python checker)

const CROSS_OTHER_SHA: &str = "89abcdef0123456789abcdef0123456789abcdef";
const CROSS_TOOL_USE_ID: &str = "toolu_CROSS";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .unwrap()
}

fn cross_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

struct Issued {
    _dir: tempfile::TempDir,
    grant_dir: PathBuf,
}

/// Issues a grant for (`url`, `rref`, `sha`) through the real issuer core.
fn cross_issue(url: &str, rref: &str, sha: &str) -> Issued {
    let dir = tempfile::Builder::new()
        .prefix("fde-cross-")
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    let state = root.join("state");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&state).unwrap();
    let question = format!("このpushを許可しますか? [push-grant {url} {rref} {sha}]");
    let qs = json!([{"question": question, "header": "push",
        "options": [{"label": PUSH_GRANT_LABEL, "description": "d"},
                    {"label": "いいえ", "description": "d"}],
        "multiSelect": false}]);
    let transcript = root.join("t.jsonl");
    let lines = [
        json!({"type":"user","message":{"role":"user","content":"hi"}}),
        json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":CROSS_TOOL_USE_ID,"name":"AskUserQuestion",
             "input":{"questions": qs.clone()}}]}}),
    ];
    let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
    fs::write(&transcript, body).unwrap();
    let payload: Value = json!({
        "session_id": "sess-cross", "hook_event_name": "PostToolUse",
        "tool_name": "AskUserQuestion", "tool_use_id": CROSS_TOOL_USE_ID,
        "transcript_path": transcript.to_str().unwrap(),
        "tool_input": {"questions": qs.clone(), "answers": {question.clone(): PUSH_GRANT_LABEL}},
        "tool_response": {"questions": qs, "answers": {question: PUSH_GRANT_LABEL}, "annotations": {}}
    });
    let notes = record_at(&payload.to_string(), &state, &home, Some(cross_now()));
    let grant_dir = home.join(".fde").join("push-grants");
    let n = files_under(&grant_dir).len();
    assert_eq!(n, 1, "the issuer must have written one grant: {notes:?}");
    Issued {
        _dir: dir,
        grant_dir,
    }
}

/// Runs the checker; returns (exit code, stderr).
fn check(grant_dir: &Path, url: &str, stdin_text: &str) -> (i32, String) {
    let script = repo_root().join(".githooks").join("check-push-grant.py");
    let out = Command::new("python3")
        .arg(&script)
        .arg("origin")
        .arg(url)
        .arg(stdin_text)
        .arg("--grant-dir")
        .arg(grant_dir)
        .current_dir(repo_root())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .expect("spawn python3");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// One pre-push stdin line: `<local-ref> <local-sha> <remote-ref> <remote-sha>`
/// (remote-sha all zeros = a new ref, so no ancestry check needs a repo).
fn line(local_sha: &str, remote_ref: &str) -> String {
    format!("refs/heads/work {local_sha} {remote_ref} {ZERO}\n")
}

#[test]
fn push_grant_cross_a_grant_the_issuer_wrote_passes_the_checker() {
    let g = cross_issue(URL, "refs/heads/main", SHA);
    let (code, err) = check(&g.grant_dir, URL, &line(SHA, "refs/heads/main"));
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn push_grant_cross_the_issued_grant_is_3600_seconds_and_a_900_one_is_refused() {
    let g = cross_issue(URL, "refs/heads/main", SHA);
    let files = files_under(&g.grant_dir);
    let mut v: Value = serde_json::from_str(&fs::read_to_string(&files[0]).unwrap()).unwrap();
    let issued = v["issued_at"].as_u64().unwrap();
    assert_eq!(v["expires_at"].as_u64(), Some(issued + 3600));
    let (code, err) = check(&g.grant_dir, URL, &line(SHA, "refs/heads/main"));
    assert_eq!(code, 0, "stderr: {err}");
    v["expires_at"] = json!(issued + 900);
    fs::write(&files[0], v.to_string()).unwrap();
    let (code, _) = check(&g.grant_dir, URL, &line(SHA, "refs/heads/main"));
    assert_eq!(code, 1, "a 900-second grant must be refused");
}

#[test]
fn push_grant_cross_an_all_zero_delete_grant_covers_the_delete_push() {
    let g = cross_issue(URL, "refs/heads/main", ZERO);
    let text = format!("(delete) {ZERO} refs/heads/main {SHA}\n");
    let (code, err) = check(&g.grant_dir, URL, &text);
    assert_eq!(code, 0, "stderr: {err}");
}

#[test]
fn push_grant_cross_a_different_sha_is_refused() {
    let g = cross_issue(URL, "refs/heads/main", SHA);
    let (code, _) = check(&g.grant_dir, URL, &line(CROSS_OTHER_SHA, "refs/heads/main"));
    assert_eq!(code, 1);
}

#[test]
fn push_grant_cross_a_different_remote_url_is_refused() {
    let g = cross_issue(URL, "refs/heads/main", SHA);
    let (code, _) = check(
        &g.grant_dir,
        "https://example.invalid/org/other.git",
        &line(SHA, "refs/heads/main"),
    );
    assert_eq!(code, 1);
}

#[test]
fn push_grant_cross_a_main_grant_does_not_cover_another_main_sha_via_a_tag_line() {
    // a tag grant can no longer be issued; the checker must still refuse main
    // for a sha that only a (nonexistent) tag grant would have named
    let g = cross_issue(URL, "refs/heads/main", SHA);
    let (code, _) = check(&g.grant_dir, URL, &line(CROSS_OTHER_SHA, "refs/heads/main"));
    assert_eq!(code, 1);
}

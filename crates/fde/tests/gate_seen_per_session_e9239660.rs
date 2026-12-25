// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog e9239660: `<state_dir>/gate-seen.json` is shared by all sessions
//! (last writer wins), so an old session's gate makes a new session's
//! `fde ratify --delegated` fail with `gate-version-skew`.
//!
//! The old gate of session B is simulated: the old binary cannot be run, so
//! its marker is written directly, in the format it writes
//! (`{"version","seen_at"}` in `gate-seen.json`).

mod common;
mod fix1_support;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::json;

use common::{
    code, fde_bin, parse_resolved, pretooluse_payload, run_fde_with_env, show, snapshot_files,
    stderr, target_dir_of, Engagement, TempPlace, SESSION_ID_VAR,
};

const SESSION_A: &str = "fde-session-a-new";
const PREFIX: &str = "fde: gate-version-skew:";

fn as_a(e: &Engagement, args: &[&str]) -> Output {
    run_fde_with_env(
        e.root(),
        &e.state.path,
        args,
        &[(SESSION_ID_VAR, Path::new(SESSION_A))],
    )
}

/// One real `fde gate` evaluation belonging to session A.
fn gate_as_a(e: &Engagement) {
    let file = e.spec_dir.path.join("elsewhere.txt");
    let payload = pretooluse_payload(
        e.root(),
        "Write",
        json!({"file_path": file.to_str().unwrap(), "content": "x"}),
    )
    .replace("fde-hook-gate-test", SESSION_A);
    let mut c = Command::new(fde_bin());
    c.current_dir(&e.spec_dir.path)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.env(SESSION_ID_VAR, SESSION_A);
    let mut child = c.spawn().expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("wait fde gate");
    assert_eq!(code(&out), Some(0), "fixture gate: {}", show(&out));
}

#[test]
fn another_sessions_old_gate_does_not_skew_this_session() {
    // Delegated ratification accepts only a linked worktree as the target.
    let (main, _wt_holder, wt) = fix1_support::linked_worktree("e9239660-skew");
    let mut e = Engagement::new(&[("R1", "first")]);
    e.repo = main;
    e.repo.root = wt;
    e.begin();
    let (_, key) = parse_resolved(&as_a(&e, &["resolve"]));
    let target_state = target_dir_of(&e.state.path, &key);
    fs::create_dir_all(&target_state).unwrap();
    fs::write(
        target_state.join("target.toml"),
        "ratify = \"delegated-reversible\"\n",
    )
    .unwrap();
    let verdict = e.spec_dir.path.join("verdict.json");
    let body = json!({
        "decision": "ratify",
        "author": "model-author-x",
        "verifier": "model-verifier-y",
        "rationale": "all findings resolved; assumptions reversible",
        "findings": [
            {"id": "F1", "claim": "c", "evidence_quote": "q",
             "status": "CONFIRMED", "resolution": "fixed"}
        ],
    });
    fs::write(&verdict, body.to_string()).unwrap();

    gate_as_a(&e);
    let before = as_a(&e, &["skew"]);
    assert_eq!(code(&before), Some(0), "control: {}", show(&before));

    // Session B's old gate overwrites the shared marker.
    fs::write(
        e.state.path.join("gate-seen.json"),
        json!({"version": "0.0.1", "seen_at": 1_700_000_000u64}).to_string(),
    )
    .unwrap();

    let skew = as_a(&e, &["skew"]);
    let ratify = as_a(
        &e,
        &[
            "ratify",
            "--delegated",
            "--verdict",
            verdict.to_str().unwrap(),
        ],
    );
    assert!(
        !stderr(&ratify).contains(PREFIX),
        "session A's ratify is decided by session B's gate: {}\nskew: {}",
        show(&ratify),
        show(&skew)
    );
    assert_eq!(code(&skew), Some(0), "skew: {}", show(&skew));
    assert_eq!(code(&ratify), Some(0), "ratify: {}", show(&ratify));
}

// ---------------------------------------------------------------------------
// spec fde-e9239660 R1: the marker is <state_dir>/gate-seen/<session id>.json.
// ---------------------------------------------------------------------------

const SESSION_B: &str = "fde-session-b-other";
const SELF_VERSION: &str = env!("CARGO_PKG_VERSION");

fn own_marker(state: &Path, id: &str) -> PathBuf {
    state.join("gate-seen").join(format!("{id}.json"))
}

fn legacy_marker(state: &Path) -> PathBuf {
    state.join("gate-seen.json")
}

fn marker_body(version: &str) -> String {
    json!({"version": version, "seen_at": 1_700_000_000u64}).to_string()
}

fn put(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// `fde args` with CLAUDE_CODE_SESSION_ID set to `id`, or unset for `None`.
fn fde_as(cwd: &Path, state: &Path, id: Option<&str>, args: &[&str]) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd).args(args).env("FDE_STATE_DIR", state);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    match id {
        Some(id) => c.env(SESSION_ID_VAR, id),
        None => c.env_remove(SESSION_ID_VAR),
    };
    c.output().expect("spawn fde")
}

/// One real `fde gate` evaluation with the given env session id and raw stdin.
fn gate_raw(cwd: &Path, state: &Path, env_id: Option<&str>, stdin: &str) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", state)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    match env_id {
        Some(id) => c.env(SESSION_ID_VAR, id),
        None => c.env_remove(SESSION_ID_VAR),
    };
    let mut child = c.spawn().expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(stdin.as_bytes())
        .expect("write payload");
    child.wait_with_output().expect("wait fde gate")
}

/// A Write payload for `file`; `session_id` `None` removes the key.
fn write_payload(root: &Path, file: &Path, session_id: Option<&str>) -> String {
    let raw = pretooluse_payload(
        root,
        "Write",
        json!({"file_path": file.to_str().unwrap(), "content": "x"}),
    );
    let mut v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    match session_id {
        Some(id) => v["session_id"] = json!(id),
        None => {
            v.as_object_mut().unwrap().remove("session_id");
        }
    }
    v.to_string()
}

/// A real, current gate evaluation belonging to `id`.
fn gate_session(e: &Engagement, id: &str) {
    let file = e.spec_dir.path.join("elsewhere.txt");
    let payload = write_payload(e.root(), &file, Some(id));
    let out = gate_raw(&e.spec_dir.path, &e.state.path, Some(id), &payload);
    assert_eq!(code(&out), Some(0), "fixture gate: {}", show(&out));
}

fn assert_skew(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: want exit 2: {}", show(out));
    assert!(
        stderr(out).contains(PREFIX),
        "{what}: stderr must carry {PREFIX:?}: {}",
        show(out)
    );
}

/// A registered target with delegated ratification and a good verdict file.
fn delegated_engagement() -> (Engagement, PathBuf) {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let (_, key) = parse_resolved(&as_a(&e, &["resolve"]));
    let target_state = target_dir_of(&e.state.path, &key);
    put(
        &target_state.join("target.toml"),
        "ratify = \"delegated-reversible\"\n",
    );
    let verdict = e.spec_dir.path.join("verdict.json");
    let body = json!({
        "decision": "ratify",
        "author": "model-author-x",
        "verifier": "model-verifier-y",
        "rationale": "all findings resolved; assumptions reversible",
        "findings": [
            {"id": "F1", "claim": "c", "evidence_quote": "q",
             "status": "CONFIRMED", "resolution": "fixed"}
        ],
    });
    put(&verdict, &body.to_string());
    (e, verdict)
}

fn ratify_as_a(e: &Engagement, verdict: &Path) -> Output {
    let v = verdict.to_str().unwrap();
    as_a(e, &["ratify", "--delegated", "--verdict", v])
}

/// `skew` and `ratify --delegated` both refuse, and nothing is written.
fn assert_refused_and_writes_nothing(e: &Engagement, verdict: &Path, what: &str) {
    let before = snapshot_files(&e.state.path);
    assert_skew(&as_a(e, &["skew"]), what);
    assert_skew(&ratify_as_a(e, verdict), what);
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "{what}: nothing may be ratified"
    );
}

#[test]
fn skew_when_only_another_sessions_marker_file_exists() {
    let e = Engagement::new(&[("R1", "first")]);
    put(
        &own_marker(&e.state.path, SESSION_B),
        &marker_body(SELF_VERSION),
    );
    assert_skew(&as_a(&e, &["skew"]), "only B's marker");
}

#[test]
fn skew_when_only_another_sessions_real_gate_ran() {
    let e = Engagement::new(&[("R1", "first")]);
    gate_session(&e, SESSION_B);
    assert_skew(&as_a(&e, &["skew"]), "only B's gate ran");
}

#[test]
fn legacy_shared_marker_alone_is_skew_and_ratifies_nothing() {
    let (e, verdict) = delegated_engagement();
    put(&legacy_marker(&e.state.path), &marker_body(SELF_VERSION));
    assert_refused_and_writes_nothing(&e, &verdict, "legacy marker only");
}

#[test]
fn own_current_marker_file_is_ok() {
    let e = Engagement::new(&[("R1", "first")]);
    let longest = "a".repeat(200);
    for id in [SESSION_A, "a.b_c-D9", longest.as_str()] {
        put(&own_marker(&e.state.path, id), &marker_body(SELF_VERSION));
        let out = fde_as(e.root(), &e.state.path, Some(id), &["skew"]);
        assert_eq!(code(&out), Some(0), "own marker {id}: {}", show(&out));
    }
}

#[test]
fn cli_session_id_is_trimmed() {
    let e = Engagement::new(&[("R1", "first")]);
    put(
        &own_marker(&e.state.path, SESSION_A),
        &marker_body(SELF_VERSION),
    );
    let padded = format!("  {SESSION_A}\n");
    let out = fde_as(e.root(), &e.state.path, Some(&padded), &["skew"]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
}

#[test]
fn gate_writes_own_session_marker_and_leaves_legacy_untouched() {
    let e = Engagement::new(&[("R1", "first")]);
    let old = marker_body("0.0.1");
    put(&legacy_marker(&e.state.path), &old);
    gate_session(&e, SESSION_A);
    let raw = fs::read_to_string(own_marker(&e.state.path, SESSION_A))
        .expect("gate must write gate-seen/<session id>.json");
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["version"], json!(SELF_VERSION), "{raw}");
    assert!(v["seen_at"].is_u64(), "{raw}");
    let skew = as_a(&e, &["skew"]);
    assert_eq!(code(&skew), Some(0), "{}", show(&skew));
    assert_eq!(
        fs::read_to_string(legacy_marker(&e.state.path)).ok(),
        Some(old),
        "the legacy marker is neither written nor removed"
    );
}

#[test]
fn gate_writes_payload_session_marker_when_env_is_unset_or_empty() {
    for env_id in [None, Some("")] {
        let e = Engagement::new(&[("R1", "first")]);
        let file = e.spec_dir.path.join("elsewhere.txt");
        let payload = write_payload(e.root(), &file, Some(SESSION_A));
        let out = gate_raw(&e.spec_dir.path, &e.state.path, env_id, &payload);
        assert_eq!(code(&out), Some(0), "{env_id:?}: {}", show(&out));
        assert!(
            own_marker(&e.state.path, SESSION_A).is_file(),
            "{env_id:?}: marker under the payload session id: {}",
            show(&out)
        );
    }
}

#[test]
fn cli_without_session_id_is_skew_even_with_current_markers() {
    let e = Engagement::new(&[("R1", "first")]);
    put(&legacy_marker(&e.state.path), &marker_body(SELF_VERSION));
    put(
        &own_marker(&e.state.path, SESSION_A),
        &marker_body(SELF_VERSION),
    );
    assert_skew(
        &fde_as(e.root(), &e.state.path, None, &["skew"]),
        "session id unset",
    );
}

#[test]
fn cli_blank_session_id_is_skew_even_with_current_markers() {
    let e = Engagement::new(&[("R1", "first")]);
    put(&legacy_marker(&e.state.path), &marker_body(SELF_VERSION));
    for id in ["", "   ", " \t\n"] {
        put(&own_marker(&e.state.path, id), &marker_body(SELF_VERSION));
        let out = fde_as(e.root(), &e.state.path, Some(id), &["skew"]);
        assert_skew(&out, &format!("blank session id {id:?}"));
    }
}

#[test]
fn cli_unusable_session_id_is_skew_even_with_current_markers() {
    let e = Engagement::new(&[("R1", "first")]);
    put(&legacy_marker(&e.state.path), &marker_body(SELF_VERSION));
    put(
        &own_marker(&e.state.path, SESSION_A),
        &marker_body(SELF_VERSION),
    );
    let too_long = "a".repeat(201);
    for id in ["../x", ".hidden", "a b", "a/b", "é", too_long.as_str()] {
        // Plant a current marker exactly where an unchecked path would lead.
        put(&own_marker(&e.state.path, id), &marker_body(SELF_VERSION));
        let out = fde_as(e.root(), &e.state.path, Some(id), &["skew"]);
        assert_skew(&out, &format!("unusable session id {id:?}"));
    }
}

#[test]
fn broken_own_marker_is_skew_despite_other_current_markers() {
    let (e, verdict) = delegated_engagement();
    put(&legacy_marker(&e.state.path), &marker_body(SELF_VERSION));
    put(
        &own_marker(&e.state.path, SESSION_B),
        &marker_body(SELF_VERSION),
    );
    let mine = own_marker(&e.state.path, SESSION_A);
    for (what, content) in [
        ("empty", ""),
        ("not JSON", "{oops"),
        ("no version", "{\"seen_at\":1}"),
        ("not semver", "{\"version\":\"new\",\"seen_at\":1}"),
    ] {
        put(&mine, content);
        assert_refused_and_writes_nothing(&e, &verdict, what);
    }
    fs::remove_file(&mine).unwrap();
    fs::create_dir_all(&mine).unwrap();
    assert_refused_and_writes_nothing(&e, &verdict, "unreadable (a directory)");
}

#[test]
fn own_old_marker_is_skew_even_when_another_sessions_gate_is_current() {
    let e = Engagement::new(&[("R1", "first")]);
    put(&own_marker(&e.state.path, SESSION_A), &marker_body("0.0.1"));
    gate_session(&e, SESSION_B);
    let out = as_a(&e, &["skew"]);
    assert_skew(&out, "own marker 0.0.1");
    assert!(
        stderr(&out).contains("0.0.1"),
        "A's own version must be the one judged: {}",
        show(&out)
    );
}

/// Gate inputs whose session id may not name a marker: (label, env id, stdin).
fn bad_session_gates(
    root: &Path,
    file: &Path,
    absolute: &str,
) -> Vec<(String, Option<String>, String)> {
    let mut v = Vec::new();
    let too_long = "a".repeat(201);
    let ids = [
        None,
        Some(""),
        Some("   "),
        Some("../../x"),
        Some(".hidden"),
        Some("a/b"),
        Some(absolute),
        Some(too_long.as_str()),
    ];
    for id in ids {
        let payload = write_payload(root, file, id);
        v.push((format!("payload id {id:?}, env unset"), None, payload));
    }
    v.push((
        "env differs from payload".to_string(),
        Some(SESSION_B.to_string()),
        write_payload(root, file, Some(SESSION_A)),
    ));
    v
}

#[test]
fn gate_with_unusable_session_id_writes_no_marker() {
    let sandbox = TempPlace::new("fde-sandbox-");
    let state = sandbox.path.join("a/b/state");
    fs::create_dir_all(&state).unwrap();
    let e = Engagement::new(&[("R1", "first")]);
    let file = e.spec_dir.path.join("elsewhere.txt");
    let absolute = sandbox.path.join("escape");
    let mut cases = bad_session_gates(e.root(), &file, absolute.to_str().unwrap());
    cases.push(("payload not JSON".to_string(), None, "{oops".to_string()));
    for (what, env_id, stdin) in cases {
        let out = gate_raw(&e.spec_dir.path, &state, env_id.as_deref(), &stdin);
        assert!(
            !legacy_marker(&state).exists(),
            "{what}: legacy marker written: {}",
            show(&out)
        );
        let inside: Vec<_> = snapshot_files(&state)
            .into_keys()
            .filter(|p| p.starts_with("gate-seen") || p.ends_with("gate-seen.json"))
            .collect();
        assert!(inside.is_empty(), "{what}: marker written: {inside:?}");
        let outside: Vec<_> = snapshot_files(&sandbox.path)
            .into_keys()
            .filter(|p| !p.starts_with("a/b/state"))
            .collect();
        assert!(
            outside.is_empty(),
            "{what}: files outside state: {outside:?}"
        );
        assert!(
            !stderr(&out).trim().is_empty(),
            "{what}: the reason must be on stderr: {}",
            show(&out)
        );
    }
}

#[test]
fn gate_decision_does_not_depend_on_session_id() {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let inside = e.root().join("src.txt");
    let outside = e.spec_dir.path.join("elsewhere.txt");
    let cwd = &e.spec_dir.path;
    for (file, want) in [(&inside, 2), (&outside, 0)] {
        let good = write_payload(e.root(), file, Some(SESSION_A));
        let base = gate_raw(cwd, &e.state.path, Some(SESSION_A), &good);
        assert_eq!(code(&base), Some(want), "baseline: {}", show(&base));
        let absolute = e.spec_dir.path.join("escape");
        for (what, env_id, stdin) in bad_session_gates(e.root(), file, absolute.to_str().unwrap()) {
            let out = gate_raw(cwd, &e.state.path, env_id.as_deref(), &stdin);
            assert_eq!(code(&out), code(&base), "{what}: {}", show(&out));
            assert_eq!(out.stdout, base.stdout, "{what}: {}", show(&out));
        }
    }
}

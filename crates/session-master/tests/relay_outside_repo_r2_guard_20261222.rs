#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 regression guard (sm-relay-outside-repo): a SendMessage whose `to` cannot
//! be confirmed, or whose payload lacks a required field, stays DENIED, and the
//! in-repo SendMessage verdicts and the outside-repo Bash verdicts are unchanged.
//!
//! This is a guard (kind = "guard"): it must PASS on the current implementation
//! and keep passing after R1 (the outside-repo agentId exception) lands.
//!
//! DOES NOT PROVE: that R1's Allow path works (no positive agentId case here);
//! that a `.git` which exists but is unreadable / a broken gitfile is denied
//! (A1, only the NotFound case is exercised); that state / lock / clock
//! failures deny; that a transcript whose file name differs from session_id is
//! refused; or that the deny wording is stable beyond the two phrases asserted.

mod support;
use serde_json::{json, Value};
use std::path::Path;
use support::*;

const NOW: i64 = T0 + 5;
const SID: &str = "outsider-session";
const TARGET: &str = "agent-abc123";

fn outside() -> tempfile::TempDir {
    tempfile::TempDir::new().unwrap()
}

fn assert_undetermined_deny(o: &Out) {
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(is_deny(o), "must deny, stdout {}", o.stdout);
    let r = deny_reason(o);
    assert!(r.contains("判定不能"), "reason lacks 判定不能: {r}");
    assert!(
        r.contains("git repo が見つからない"),
        "reason lacks git repo が見つからない: {r}"
    );
}

/// Payload with an optional transcript_path.
fn payload(cwd: &Path, to: &str, transcript: Option<&Path>) -> Value {
    let mut p = send_payload(SID, cwd, to);
    if let Some(t) = transcript {
        p["transcript_path"] = json!(t.to_str().unwrap());
    }
    p
}

fn write_transcript(dir: &Path, lines: &[Value]) -> std::path::PathBuf {
    let path = dir.join(format!("{SID}.jsonl"));
    let body: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    std::fs::write(&path, body.join("\n") + "\n").unwrap();
    path
}

fn run(sb: &Sandbox, p: &Value) -> Out {
    sb.gate_payload(p, NOW)
}

#[test]
fn outside_repo_unrelated_transcript_denied() {
    let sb = Sandbox::new();
    let out = outside();
    let t = write_transcript(
        out.path(),
        &[json!({"type": "user", "message": {"content": "hello"}})],
    );
    let o = run(&sb, &payload(out.path(), TARGET, Some(&t)));
    assert_undetermined_deny(&o);
}

#[test]
fn outside_repo_no_transcript_path_denied() {
    let sb = Sandbox::new();
    let out = outside();
    let o = run(&sb, &payload(out.path(), TARGET, None));
    assert_undetermined_deny(&o);
}

#[test]
fn outside_repo_unreadable_transcript_denied() {
    let sb = Sandbox::new();
    let out = outside();
    // nonexistent file
    let missing = out.path().join(format!("{SID}.jsonl"));
    let o = run(&sb, &payload(out.path(), TARGET, Some(&missing)));
    assert_undetermined_deny(&o);
    // a directory where the file should be: opening/reading fails
    let dir = out.path().join("d");
    std::fs::create_dir(&dir).unwrap();
    let as_dir = dir.join(format!("{SID}.jsonl"));
    std::fs::create_dir(&as_dir).unwrap();
    let o2 = run(&sb, &payload(out.path(), TARGET, Some(&as_dir)));
    assert_undetermined_deny(&o2);
}

#[test]
fn outside_repo_to_only_in_text_or_non_agent_tool_use_denied() {
    let sb = Sandbox::new();
    let out = outside();
    let t = write_transcript(
        out.path(),
        &[
            json!({"type": "assistant", "message": {"content": [
                {"type": "text", "text": format!("spawned {TARGET} earlier")}
            ]}}),
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "toolu_1", "name": "Bash",
                 "input": {"name": TARGET, "command": "true"}}
            ]}}),
            json!({"type": "user", "message": {"content": format!("agentId: {TARGET}")}}),
        ],
    );
    let o = run(&sb, &payload(out.path(), TARGET, Some(&t)));
    assert_undetermined_deny(&o);
}

#[test]
fn outside_repo_case_variant_of_main_denied() {
    let sb = Sandbox::new();
    let out = outside();
    let t = write_transcript(
        out.path(),
        &[json!({"type": "user", "message": {"content": "hi"}})],
    );
    let o = run(&sb, &payload(out.path(), "Main", Some(&t)));
    assert!(is_deny(&o), "stdout {}", o.stdout);
    let o2 = run(&sb, &payload(out.path(), "Main", None));
    assert!(is_deny(&o2), "stdout {}", o2.stdout);
}

#[test]
fn missing_session_id_cwd_or_to_denied_even_with_matching_transcript() {
    let sb = Sandbox::new();
    let out = outside();
    let t = write_transcript(
        out.path(),
        &[
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "toolu_1", "name": "Agent", "input": {}}
            ]}}),
            json!({"type": "user", "toolUseResult": {"agentId": TARGET},
                   "message": {"content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"}
            ]}}),
        ],
    );
    let full = payload(out.path(), TARGET, Some(&t));

    let mut no_sid = full.clone();
    no_sid.as_object_mut().unwrap().remove("session_id");
    let o = run(&sb, &no_sid);
    assert!(is_deny(&o), "no session_id: stdout {}", o.stdout);

    let mut no_cwd = full.clone();
    no_cwd.as_object_mut().unwrap().remove("cwd");
    let o = run(&sb, &no_cwd);
    assert!(is_deny(&o), "no cwd: stdout {}", o.stdout);

    let mut no_to = full.clone();
    no_to["tool_input"].as_object_mut().unwrap().remove("to");
    let o = run(&sb, &no_to);
    assert!(is_deny(&o), "no to: stdout {}", o.stdout);
}

fn repo_setup() -> Sandbox {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register("B", T0 + 1).code, 0);
    assert_eq!(sb.register("C", T0 + 2).code, 0);
    assert_eq!(sb.sm(&["name", "C-name"], "C", T0 + 3).code, 0);
    assert_eq!(sb.sm(&["name", "A-name"], "A", T0 + 3).code, 0);
    sb
}

#[test]
fn in_repo_verdicts_unchanged() {
    let sb = repo_setup();
    // master -> member: Allow
    let o = sb.gate_send("A", &sb.repo, "C-name", NOW);
    assert!(!is_deny(&o), "master->member stdout {}", o.stdout);
    // member -> member: Deny
    let o = sb.gate_send("B", &sb.repo, "C-name", NOW);
    assert!(is_deny(&o), "member->member stdout {}", o.stdout);
    // member -> master and -> main: Allow
    let o = sb.gate_send("B", &sb.repo, "A-name", NOW);
    assert!(!is_deny(&o), "member->master stdout {}", o.stdout);
    let o = sb.gate_send("B", &sb.repo, "main", NOW);
    assert!(!is_deny(&o), "member->main stdout {}", o.stdout);
    // unknown target: Deny
    let o = sb.gate_send("B", &sb.repo, "nobody-knows", NOW);
    assert!(is_deny(&o), "unknown stdout {}", o.stdout);
}

#[test]
fn in_repo_unregistered_session_is_registered_then_judged() {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.sm(&["name", "A-name"], "A", T0 + 1).code, 0);
    // "Z" never registered: the gate registers it as a member, then judges.
    let o = sb.gate_send("Z", &sb.repo, "A-name", NOW);
    assert!(!is_deny(&o), "stdout {}", o.stdout);
    let o = sb.gate_send("Z", &sb.repo, "nobody-knows", NOW);
    assert!(is_deny(&o), "stdout {}", o.stdout);
    let st = sb.status("Z", NOW);
    let sessions = st.to_string();
    assert!(sessions.contains("\"Z\""), "Z not registered: {sessions}");
}

#[test]
fn outside_repo_bash_push_denied_and_plain_bash_allowed() {
    let sb = Sandbox::new();
    let out = outside();
    let o = sb.gate_bash("B", out.path(), "git push origin HEAD", NOW);
    assert!(is_deny(&o), "push stdout {} stderr {}", o.stdout, o.stderr);
    for cmd in ["echo hello", "ls -la", "git status"] {
        let o = sb.gate_bash("B", out.path(), cmd, NOW);
        assert_eq!(o.code, 0, "stderr {}", o.stderr);
        assert!(!is_deny(&o), "must allow {cmd:?}: {}", o.stdout);
    }
}

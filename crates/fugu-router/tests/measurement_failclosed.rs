#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Fail-closed measurement: an unreadable store or malformed data must be
//! VISIBLE, never read as empty history or as zero.
//!
//! Contract pinned here (what the implementer must follow):
//! * report commands (`delegation-stats`, `duration-outliers`) exit non-zero
//!   when the store cannot be read, and print a line containing `skipped`
//!   when store lines were malformed (store directory in place of the file =
//!   unreadable).
//! * routing paths (`route`) degrade but warn on stderr: `warning` plus
//!   `unreadable` for an unreadable store, `warning` plus `skipped` for
//!   malformed lines.
//! * `agent-record` leaves `tokens_*` ABSENT (or null) when the transcript
//!   has an unparseable line, or when an assistant message lacks usage while
//!   another has it. When only one counter is missing from one message, only
//!   that counter is absent; the others are still summed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const EXE: &str = env!("CARGO_BIN_EXE_fugu-router");

fn temp_home(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "fugu-failclosed-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn store_path(home: &Path) -> PathBuf {
    home.join(".fugu-router").join("episodes.jsonl")
}

fn run(home: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = harness_core::git_env::scrub(&mut Command::new(EXE))
        .args(args)
        .env("HOME", home)
        .env_remove("FUGU_ROUTER_MODE")
        .env_remove("FUGU_ROUTER_AUTO_MODEL")
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(stdin.as_bytes());
    }
    child.wait_with_output().unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn good_line() -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "ts": 1_700_000_000u64, "title": "T\nB", "touched_files": ["a.rs"],
            "class": "parallel", "model": "sonnet", "role": "worker", "pass": true,
            "duration_secs": 10.0, "delegation": "fork",
        })
    )
}

/// Store file replaced by a directory: reading it fails, it is not "empty".
fn unreadable_store(tag: &str) -> PathBuf {
    let home = temp_home(tag);
    std::fs::create_dir_all(store_path(&home)).unwrap();
    home
}

fn malformed_store(tag: &str) -> PathBuf {
    let home = temp_home(tag);
    std::fs::create_dir_all(home.join(".fugu-router")).unwrap();
    let body = format!("{}{{not json\n{}", good_line(), good_line());
    std::fs::write(store_path(&home), body).unwrap();
    home
}

// ------------------------------------------------------------ (a) reports

#[test]
fn delegation_stats_fails_on_unreadable_store() {
    let home = unreadable_store("ds-unread");
    let o = run(&home, &["delegation-stats"], "");
    assert_ne!(
        o.status.code(),
        Some(0),
        "unreadable store must not look like empty history; stdout={} stderr={}",
        text(&o.stdout),
        text(&o.stderr)
    );
}

#[test]
fn duration_outliers_fails_on_unreadable_store() {
    let home = unreadable_store("do-unread");
    let o = run(&home, &["duration-outliers"], "");
    assert_ne!(
        o.status.code(),
        Some(0),
        "unreadable store must not look like empty history; stdout={} stderr={}",
        text(&o.stdout),
        text(&o.stderr)
    );
}

#[test]
fn delegation_stats_prints_skipped_for_malformed_line() {
    let home = malformed_store("ds-skip");
    let o = run(&home, &["delegation-stats"], "");
    assert_eq!(o.status.code(), Some(0), "stderr={}", text(&o.stderr));
    assert!(
        text(&o.stdout).to_lowercase().contains("skipped"),
        "must say skipped: {}",
        text(&o.stdout)
    );
}

#[test]
fn duration_outliers_prints_skipped_for_malformed_line() {
    let home = malformed_store("do-skip");
    let o = run(&home, &["duration-outliers"], "");
    assert_eq!(o.status.code(), Some(0), "stderr={}", text(&o.stderr));
    assert!(
        text(&o.stdout).to_lowercase().contains("skipped"),
        "must say skipped: {}",
        text(&o.stdout)
    );
}

// ------------------------------------------------------------ (b) routing

fn route(home: &Path) -> Output {
    let decomp = serde_json::json!({
        "goal": "g",
        "tasks": [{"id": "t1", "title": "T", "class": "refactor", "touched_files": ["a.rs"]}],
    })
    .to_string();
    let f = home.join("decomp.json");
    std::fs::write(&f, decomp).unwrap();
    run(home, &["route", "--file", f.to_str().unwrap()], "")
}

#[test]
fn route_warns_on_unreadable_store() {
    let home = unreadable_store("route-unread");
    let o = route(&home);
    let err = text(&o.stderr).to_lowercase();
    assert!(
        err.contains("warning") && err.contains("unreadable"),
        "route must warn about an unreadable store on stderr; stderr={err} stdout={}",
        text(&o.stdout)
    );
}

#[test]
fn route_warns_on_skipped_lines() {
    let home = malformed_store("route-skip");
    let o = route(&home);
    let err = text(&o.stderr).to_lowercase();
    assert!(
        err.contains("warning") && err.contains("skipped"),
        "route must warn about skipped lines on stderr; stderr={err} stdout={}",
        text(&o.stdout)
    );
}

// ------------------------------------------------------------ (c) usage

const AGENT_ID: &str = "ab9f3a2ff61d54b06";
const KEYS: [&str; 4] = [
    "tokens_input",
    "tokens_output",
    "tokens_cache_read",
    "tokens_cache_creation",
];

fn record_subagent(tag: &str, transcript: &str) -> serde_json::Value {
    let home = temp_home(tag);
    let proj = home.join("t/proj");
    std::fs::create_dir_all(proj.join("S/subagents")).unwrap();
    let main_t = proj.join("S.jsonl");
    std::fs::write(&main_t, "").unwrap();
    let agent_t = proj.join(format!("S/subagents/agent-{AGENT_ID}.jsonl"));
    std::fs::write(&agent_t, transcript).unwrap();
    std::fs::write(
        proj.join(format!("S/subagents/agent-{AGENT_ID}.meta.json")),
        r#"{"agentType":"general-purpose","description":"D","toolUseId":"toolu_01ABC","model":"sonnet"}"#,
    )
    .unwrap();
    let payload = serde_json::json!({
        "session_id": "c82ed0c9-0000-0000-0000-000000000000",
        "transcript_path": main_t,
        "cwd": "/tmp",
        "agent_id": AGENT_ID,
        "agent_type": "general-purpose",
        "hook_event_name": "SubagentStop",
        "stop_hook_active": false,
        "agent_transcript_path": agent_t,
    })
    .to_string();
    let o = run(&home, &["agent-record"], &payload);
    assert_eq!(
        o.status.code(),
        Some(0),
        "agent-record: {}",
        text(&o.stderr)
    );
    let body = std::fs::read_to_string(store_path(&home)).unwrap_or_default();
    let lines: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "one episode expected: {lines:?}");
    serde_json::from_str(lines[0]).unwrap()
}

fn absent(e: &serde_json::Value, k: &str) -> bool {
    e.get(k).is_none_or(serde_json::Value::is_null)
}

const USER: &str = r#"{"type":"user","message":{"role":"user","content":"P"}}"#;
const M1: &str = r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"x"}],"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200}}}"#;

#[test]
fn unparseable_transcript_line_leaves_all_tokens_absent() {
    let tr = format!("{USER}\n{M1}\n{{truncated garbage\n");
    let e = record_subagent("garbage", &tr);
    for k in KEYS {
        assert!(
            absent(&e, k),
            "{k} must be absent when the transcript has an unparseable line; got {e}"
        );
    }
}

#[test]
fn assistant_message_without_usage_leaves_all_tokens_absent() {
    let no_usage = r#"{"type":"assistant","message":{"id":"m2","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"y"}]}}"#;
    let tr = format!("{USER}\n{M1}\n{no_usage}\n");
    let e = record_subagent("partial", &tr);
    for k in KEYS {
        assert!(
            absent(&e, k),
            "{k} must be absent when one message lacks usage; got {e}"
        );
    }
}

#[test]
fn one_missing_counter_makes_only_that_counter_absent() {
    // m2 has no cache_creation_input_tokens.
    let m2 = r#"{"type":"assistant","message":{"id":"m2","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"y"}],"usage":{"input_tokens":30,"output_tokens":20,"cache_read_input_tokens":500}}}"#;
    let tr = format!("{USER}\n{M1}\n{m2}\n");
    let e = record_subagent("onecounter", &tr);
    assert_eq!(e["tokens_input"], 130, "got {e}");
    assert_eq!(e["tokens_output"], 70, "got {e}");
    assert_eq!(e["tokens_cache_read"], 1500, "got {e}");
    assert!(
        absent(&e, "tokens_cache_creation"),
        "the counter missing from one message must be absent, not a partial sum; got {e}"
    );
}

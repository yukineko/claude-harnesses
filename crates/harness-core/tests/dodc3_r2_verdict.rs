#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! DoD-C3 R2 (spec harness-dodc3): a verdict-bearing hook writes EXACTLY ONE
//! verdict line per invocation (outcome allow|deny|ask|block, `rule` when the
//! gate has one), allow included, plus an `invoked` line; also on the panic /
//! bounded-allow / stdin-read-error paths. Test author is not the implementer.
//!
//! Command: `cargo test -p harness-core --test dodc3_r2_verdict`
//!
//! Real binaries: modelguard, blastguard, reviewgate. The shared run_guarded
//! panic / bounded-allow paths are driven by re-executing THIS test binary as a
//! child (same technique as tests/usage_entrypoints.rs).
//!
//! NOT covered here (stated, not hidden): propguard, askroute, precommit-audit
//! `--mode stop`, condukt editgate, parallelguard, answerlang ask,
//! context-governor and autoflow (autoflow is in R3's file) — their
//! block/clean fixtures need per-gate state this author did not reproduce;
//! they remain unproven by these tests and must be backlogged if the
//! implementation covers them.

mod dodc3_common;
use dodc3_common::*;

use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

const CHILD_ENV: &str = "DODC3_R2_CHILD";

// ---------- child: run_guarded with a deterministic body ----------

#[test]
fn gate_child() {
    let Ok(spec) = std::env::var(CHILD_ENV) else {
        return;
    };
    let (body, active) = spec.split_once(':').unwrap();
    let panics = body == "panic";
    harness_core::gate::run::run_guarded("dodc3-probe", false, active == "active", move || {
        if panics {
            panic!("deterministic body panic");
        }
    });
    std::process::exit(0);
}

fn run_child(sb: &Path, usage: &Path, spec: &str, session: Option<&str>) {
    std::fs::create_dir_all(sb.join("cwd")).unwrap();
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "gate_child", "--nocapture", "--test-threads=1"])
        .env_clear()
        .env(CHILD_ENV, spec)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", sb.join("home"))
        .env("XDG_STATE_HOME", sb.join("xdg/state"))
        .env("XDG_DATA_HOME", sb.join("xdg/data"))
        .env("XDG_CONFIG_HOME", sb.join("xdg/config"))
        .env("XDG_CACHE_HOME", sb.join("xdg/cache"))
        .env("HARNESS_USAGE_DIR", usage)
        .current_dir(sb.join("cwd"))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(s) = session {
        cmd.env("CLAUDE_CODE_SESSION_ID", s);
    }
    let _ = cmd.status().unwrap();
}

/// Run the child once with its own usage dir; return that call's lines.
fn child_call(sb: &Path, n: u32, spec: &str, session: Option<&str>) -> Vec<Value> {
    let usage = sb.join(format!("usage-{n}"));
    run_child(sb, &usage, spec, session);
    read_usage(&usage)
}

fn exactly_one_verdict<'a>(lines: &'a [Value], what: &str) -> &'a Value {
    let v: Vec<&Value> = lines.iter().filter(|l| is_verdict(l)).collect();
    assert_eq!(
        v.len(),
        1,
        "{what}: want exactly 1 verdict line, got {lines:?}"
    );
    v[0]
}

fn all_have_scope(lines: &[Value]) {
    assert!(!lines.is_empty(), "no lines at all (F1)");
    for l in lines {
        assert!(
            l.get("scope").is_some_and(|s| !s.is_null() && s != ""),
            "scope key missing/empty: {l}"
        );
    }
}

#[test]
fn panic_paths_record_block_then_bounded_allow_then_block_again() {
    let tmp = sandbox("r2p");
    let sb = tmp.path();
    let s = Some("dodc3-sess-panic");
    // 1st panic: fail-closed block.
    let l1 = child_call(sb, 1, "panic:fresh", s);
    assert!(
        l1.iter().any(|l| l["outcome"] == "invoked"),
        "invoked line: {l1:?}"
    );
    assert_eq!(
        l1.iter().filter(|l| l["outcome"] == "panic").count(),
        1,
        "{l1:?}"
    );
    assert_eq!(exactly_one_verdict(&l1, "1st panic")["outcome"], "block");
    all_have_scope(&l1);
    // 2nd consecutive panic in the same session, re-entry: bounded allow.
    let l2 = child_call(sb, 2, "panic:active", s);
    assert_eq!(
        l2.iter().filter(|l| l["outcome"] == "panic").count(),
        1,
        "{l2:?}"
    );
    let v2 = exactly_one_verdict(&l2, "2nd panic");
    assert_eq!(v2["outcome"], "allow", "{l2:?}");
    assert_eq!(v2["rule"], "panic-bounded", "{l2:?}");
    all_have_scope(&l2);
    // A non-panicking run between resets the streak: next panic blocks again.
    let l3 = child_call(sb, 3, "ok:fresh", s);
    assert_eq!(exactly_one_verdict(&l3, "ok run")["outcome"], "allow");
    all_have_scope(&l3);
    let l4 = child_call(sb, 4, "panic:active", s);
    assert_eq!(
        exactly_one_verdict(&l4, "panic after ok")["outcome"],
        "block",
        "{l4:?}"
    );
}

#[test]
fn reentry_without_session_id_is_allow_reentry_undetermined() {
    let tmp = sandbox("r2u");
    let l = child_call(tmp.path(), 1, "panic:active", None);
    let v = exactly_one_verdict(&l, "no-session re-entry");
    assert_eq!(v["outcome"], "allow", "{l:?}");
    assert_eq!(v["rule"], "reentry-undetermined", "{l:?}");
    all_have_scope(&l);
}

// ---------- modelguard (PreToolUse) ----------

#[test]
fn modelguard_allow_and_deny_each_record_exactly_one_verdict_line() {
    let a = sandbox("r2m1");
    let repo = mk_repo(a.path(), "repo");
    run_modelguard(a.path(), &repo, Some(repo.to_str().unwrap()), None);
    let lines = read_usage(&a.path().join("usage"));
    assert!(lines.iter().any(|l| l["outcome"] == "invoked"), "{lines:?}");
    let v = verdicts(&lines, "modelguard");
    assert_eq!(v.len(), 1, "allow: one verdict line expected: {lines:?}");
    assert_eq!(v[0]["outcome"], "allow");
    assert_eq!(v[0]["kind"], "pretooluse");

    let d = sandbox("r2m2");
    let r = run_modelguard(d.path(), &repo, Some(repo.to_str().unwrap()), Some("fable"));
    assert!(
        r.stdout().contains("deny"),
        "control: gate must deny: {}",
        r.stdout()
    );
    let lines = read_usage(&d.path().join("usage"));
    let v = verdicts(&lines, "modelguard");
    assert_eq!(v.len(), 1, "deny: one verdict line: {lines:?}");
    assert_eq!(v[0]["outcome"], "deny");
    assert!(
        !v.iter().any(|l| l["outcome"] == "allow"),
        "no allow beside deny"
    );
}

#[test]
fn modelguard_stdout_and_exit_unchanged_by_recording_or_unwritable_dir() {
    let sb = sandbox("r2m3");
    let repo = mk_repo(sb.path(), "repo");
    let exe = bin("modelguard", "modelguard");
    let rp = repo.to_str().unwrap();
    for model in [None, Some("fable")] {
        let payload = modelguard_payload(Some(rp), model);
        let with = run_in(sb.path(), &exe, &["gate"], &repo, &payload, Some("s"), &[]);
        // usage dir unset (debug build: records nothing)
        let mut cmd = Command::new(&exe);
        cmd.env_clear()
            .arg("gate")
            .current_dir(&repo)
            .env("HOME", sb.path().join("home2"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        std::fs::create_dir_all(sb.path().join("home2")).unwrap();
        let mut ch = cmd.spawn().unwrap();
        {
            use std::io::Write;
            ch.stdin
                .take()
                .unwrap()
                .write_all(payload.as_bytes())
                .unwrap();
        }
        let without = ch.wait_with_output().unwrap();
        assert_eq!(with.stdout(), String::from_utf8_lossy(&without.stdout));
        assert_eq!(with.code(), without.status.code());
        // unwritable: usage dir path is a regular file
        let file = sb.path().join("not-a-dir");
        std::fs::write(&file, "x").unwrap();
        let bad = run_in(
            sb.path(),
            &exe,
            &["gate"],
            &repo,
            &payload,
            Some("s"),
            &[("HARNESS_USAGE_DIR", file.to_str().unwrap())],
        );
        assert_eq!(
            with.stdout(),
            bad.stdout(),
            "verdict must not change when recording fails"
        );
        assert_eq!(with.code(), bad.code());
        assert!(
            !bad.stderr().is_empty(),
            "recording failure must be observable on stderr"
        );
    }
}

// ---------- blastguard ----------

fn run_blastguard(command: &str, outside_temp: bool) -> (Run, Vec<Value>) {
    let sb = sandbox("r2b");
    let repo = if outside_temp {
        // blastguard judges nothing inside temp or a linked worktree (spec blastguard-cmdstyle R2),
        // so a deny fixture must run from a cwd outside both.
        let home = std::env::var("HOME").unwrap();
        std::path::PathBuf::from(home).join(".cache")
    } else {
        mk_repo(sb.path(), "proj")
    };
    let exe = bin("blastguard", "blastguard");
    let payload = serde_json::json!({
        "session_id": "dodc3-bg",
        "cwd": repo,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    })
    .to_string();
    std::fs::create_dir_all(sb.path().join("store")).unwrap();
    let r = run_in(
        sb.path(),
        &exe,
        &[],
        &repo,
        &payload,
        Some("dodc3-bg"),
        &[
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
            ("CLAUDE_PROJECT_DIR", repo.to_str().unwrap()),
            (
                "BLASTGUARD_APPROVALS_DIR",
                sb.path().join("store").to_str().unwrap(),
            ),
        ],
    );
    let lines = read_usage(&sb.path().join("usage"));
    (r, lines)
}

#[test]
fn blastguard_safe_command_records_one_allow_deny_fixture_records_deny_with_rule() {
    let (r, lines) = run_blastguard("ls", false);
    assert_eq!(r.code(), Some(0));
    assert!(
        !r.stdout().contains("deny"),
        "control: ls must be allowed: {}",
        r.stdout()
    );
    let v = verdicts(&lines, "blastguard");
    assert_eq!(
        v.len(),
        1,
        "safe command: exactly one allow verdict line: {lines:?}"
    );
    assert_eq!(v[0]["outcome"], "allow");

    let (r, lines) = run_blastguard("true; true; true; true; true; true; true; true; true", true);
    assert!(
        r.stdout().contains("deny"),
        "control: must deny: {}",
        r.stdout()
    );
    let v = verdicts(&lines, "blastguard");
    assert_eq!(
        v.len(),
        1,
        "deny fixture: exactly one verdict line: {lines:?}"
    );
    assert_eq!(v[0]["outcome"], "deny");
    assert!(
        v[0]["rule"].as_str().is_some_and(|s| !s.is_empty()),
        "rule: {}",
        v[0]
    );
    assert_eq!(v.iter().filter(|l| l["outcome"] == "allow").count(), 0);
}

#[test]
fn every_blastguard_rule_id_is_a_valid_usage_token() {
    // F11: a rule id Token::new rejects makes record_verdict return Err before
    // writing, so the verdict line silently vanishes.
    let dir = workspace_root().join("crates/blastguard/rules");
    let re = regex::Regex::new(r#"(?m)^\s*id\s*=\s*"([^"]+)""#).unwrap();
    let mut ids = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) != Some("toml") {
            continue;
        }
        let t = std::fs::read_to_string(&p).unwrap();
        for c in re.captures_iter(&t) {
            ids.push(c[1].to_string());
        }
    }
    assert!(!ids.is_empty(), "no rule ids found under {}", dir.display());
    let bad: Vec<&String> = ids
        .iter()
        .filter(|i| harness_core::usage_log::Token::new(i).is_err())
        .collect();
    assert!(bad.is_empty(), "rule ids rejected by Token::new: {bad:?}");
}

// ---------- reviewgate (Stop) ----------

fn reviewgate_env(sb: &Path) -> std::path::PathBuf {
    let cfg = sb.join("home/.reviewgate");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "mode = \"inject\"\n").unwrap();
    let repo = sb.join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("seed.rs"), "fn seed() {}\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "seed"]);
    repo.canonicalize().unwrap()
}

fn stop_payload(repo: &Path, session: &str) -> String {
    serde_json::json!({
        "session_id": session,
        "transcript_path": "",
        "cwd": repo.to_string_lossy(),
        "hook_event_name": "Stop",
        "stop_hook_active": false,
    })
    .to_string()
}

#[test]
fn reviewgate_clean_records_one_allow_dirty_records_one_block() {
    let exe = bin("reviewgate", "reviewgate");
    // clean
    let c = sandbox("r2rc");
    let repo = reviewgate_env(c.path());
    let r = run_in(
        c.path(),
        &exe,
        &["review"],
        &repo,
        &stop_payload(&repo, "rg-clean"),
        Some("rg-clean"),
        &[],
    );
    assert!(
        !r.stdout().contains("\"block\""),
        "control: clean must not block: {}",
        r.stdout()
    );
    let lines = read_usage(&c.path().join("usage"));
    let v = verdicts(&lines, "reviewgate");
    assert_eq!(
        v.len(),
        1,
        "clean: exactly one allow verdict line: {lines:?}"
    );
    assert_eq!(v[0]["outcome"], "allow");
    assert!(lines.iter().any(|l| l["outcome"] == "invoked"));
    // dirty
    let d = sandbox("r2rd");
    let repo = reviewgate_env(d.path());
    std::fs::write(repo.join("changed.rs"), "fn c() {}\n").unwrap();
    let r = run_in(
        d.path(),
        &exe,
        &["review"],
        &repo,
        &stop_payload(&repo, "rg-dirty"),
        Some("rg-dirty"),
        &[],
    );
    assert!(
        r.stdout().contains("\"block\""),
        "control: dirty must block: {}",
        r.stdout()
    );
    let lines = read_usage(&d.path().join("usage"));
    let v = verdicts(&lines, "reviewgate");
    assert_eq!(
        v.len(),
        1,
        "dirty: exactly one block verdict line: {lines:?}"
    );
    assert_eq!(v[0]["outcome"], "block");
}

#[test]
fn reviewgate_stdin_read_error_block_then_read_error_bounded_allow_then_block() {
    let exe = bin("reviewgate", "reviewgate");
    let tmp = sandbox("r2re");
    let repo = reviewgate_env(tmp.path());
    let s = Some("rg-readerr");
    let mut prev = 0usize;
    let mut seen = Vec::new();
    for _ in 0..3 {
        let r = run_unreadable_stdin(tmp.path(), &exe, &["review"], &repo, s);
        seen.push(r.stdout().contains("\"block\""));
        let lines = read_usage(&tmp.path().join("usage"));
        let new = &lines[prev..];
        prev = lines.len();
        assert!(
            new.iter().any(|l| l["outcome"] == "invoked"),
            "this path must also write an invoked line: {new:?}"
        );
        all_have_scope(new);
        let v: Vec<&Value> = new.iter().filter(|l| is_verdict(l)).collect();
        assert_eq!(
            v.len(),
            1,
            "exactly one verdict line per invocation: {new:?}"
        );
        match seen.len() {
            1 | 3 => assert_eq!(v[0]["outcome"], "block", "{new:?}"),
            _ => {
                assert_eq!(v[0]["outcome"], "allow", "{new:?}");
                assert_eq!(v[0]["rule"], "read-error-bounded", "{new:?}");
            }
        }
    }
    assert_eq!(
        seen,
        vec![true, false, true],
        "block -> allow -> block streak contract"
    );
}

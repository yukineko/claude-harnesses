//! want a14a2095 / DESIGN-client-delivery B6: per-scope append-only hash-chained
//! audit log of every tool call + verdict (`harness_core::audit`).
//!
//! PINNED DESIGN (reversible; master design, see overwatch tests for the CLI):
//! - `harness_core::audit::append_in(root, &scope, &Record, now)` appends ONE
//!   JSON line to `audit_path(root, &scope)` = `scoped_dir(root, scope)/audit.jsonl`.
//! - audit root: env `HARNESS_AUDIT_DIR` (`AUDIT_DIR_ENV`), default `~/.harness/audit`
//!   (`default_dir()`, same shape as usage_log's `~/.harness/usage`).
//! - line fields: `seq` (u64, from 0), `prev` (hex sha256 of the previous line's
//!   exact bytes WITHOUT the trailing newline; the first line carries 64 zeros),
//!   `hash` (64 hex, sha256 over the line content excluding `hash`), `ts`, `tool`,
//!   `gate`, `outcome`, `rule` (string or null), `session` (usage_log::session_hash
//!   of the raw session id; the raw id is never written).
//! - appends serialize on a lock that also works across processes.
//!
//! RED on main: the `audit` module does not exist, so this file fails to compile.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::Utc;
use harness_core::audit::{append_in, audit_path, Record, AUDIT_DIR_ENV};
use harness_core::scope::{resolve_with, Scope, UserId};
use harness_core::verdict::Determination;
use sha2::Digest;

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .output()
        .expect("git runnable");
    assert!(out.status.success(), "git failed: {out:?}");
}

fn repo(parent: &Path, name: &str) -> PathBuf {
    let p = parent.join(name);
    std::fs::create_dir_all(&p).unwrap();
    git(&p, &["init", "-q"]);
    git(&p, &["commit", "-q", "--allow-empty", "-m", "init"]);
    p
}

fn scope_of(p: &Path) -> Scope {
    match resolve_with(|| Determination::Known(UserId::new("1000")), p) {
        Determination::Known(s) => s,
        Determination::Undetermined(w) => panic!("scope undetermined: {w:?}"),
    }
}

fn rec<'a>(tool: &'a str, outcome: &'a str, rule: Option<&'a str>) -> Record<'a> {
    Record {
        tool,
        gate: "blastguard",
        outcome,
        rule,
        session: "raw-session-id-xyz",
    }
}

fn sha_hex(bytes: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes))
}

fn lines_of(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

fn json(l: &str) -> serde_json::Value {
    serde_json::from_str(l).unwrap()
}

#[test]
fn two_appends_give_seq_0_1_and_prev_links_to_exact_previous_line() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let sc = scope_of(&r);
    let root = tmp.path().join("audit");
    append_in(&root, &sc, &rec("Bash", "deny", Some("rm-rf")), Utc::now()).unwrap();
    append_in(&root, &sc, &rec("Edit", "allow", None), Utc::now()).unwrap();

    let f = audit_path(&root, &sc);
    assert_eq!(f, harness_core::scope::scoped_dir(&root, &sc).join("audit.jsonl"));
    let ls = lines_of(&f);
    assert_eq!(ls.len(), 2, "one line per append: {ls:?}");
    let (a, b) = (json(&ls[0]), json(&ls[1]));
    assert_eq!(a["seq"], 0);
    assert_eq!(b["seq"], 1);
    assert_eq!(a["prev"], "0".repeat(64), "first line prev is 64 zeros");
    assert_eq!(b["prev"], sha_hex(ls[0].as_bytes()), "prev = sha256 of previous exact line");
    assert_eq!(a["tool"], "Bash");
    assert_eq!(a["gate"], "blastguard");
    assert_eq!(a["outcome"], "deny");
    assert_eq!(a["rule"], "rm-rf");
    assert!(b["rule"].is_null());
    for v in [&a, &b] {
        let h = v["hash"].as_str().unwrap();
        assert_eq!(h.len(), 64);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(v["ts"].is_string());
    }
    assert_ne!(a["hash"], b["hash"]);
}

#[test]
fn raw_session_id_is_never_written_only_its_hash() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let sc = scope_of(&r);
    let root = tmp.path().join("audit");
    append_in(&root, &sc, &rec("Bash", "allow", None), Utc::now()).unwrap();
    let text = std::fs::read_to_string(audit_path(&root, &sc)).unwrap();
    assert!(!text.contains("raw-session-id-xyz"));
    let v = json(text.lines().next().unwrap());
    assert_eq!(v["session"], harness_core::usage_log::session_hash("raw-session-id-xyz"));
}

#[test]
fn two_repos_write_to_separate_files_each_starting_at_seq_0() {
    let tmp = tempfile::tempdir().unwrap();
    let (r1, r2) = (repo(tmp.path(), "r1"), repo(tmp.path(), "r2"));
    let (s1, s2) = (scope_of(&r1), scope_of(&r2));
    let root = tmp.path().join("audit");
    append_in(&root, &s1, &rec("Bash", "allow", None), Utc::now()).unwrap();
    append_in(&root, &s1, &rec("Bash", "allow", None), Utc::now()).unwrap();
    append_in(&root, &s2, &rec("Edit", "deny", Some("x")), Utc::now()).unwrap();
    let (f1, f2) = (audit_path(&root, &s1), audit_path(&root, &s2));
    assert_ne!(f1, f2);
    let (l1, l2) = (lines_of(&f1), lines_of(&f2));
    assert_eq!(l1.len(), 2);
    assert_eq!(l2.len(), 1);
    assert_eq!(json(&l2[0])["seq"], 0, "a new scope has its own chain from seq 0");
    assert_eq!(json(&l2[0])["prev"], "0".repeat(64));
}

/// Child entry for the cross-process test: does nothing unless the parent set the env.
#[test]
fn concurrent_child_appender() {
    let (Some(root), Some(repo_dir)) = (
        std::env::var_os("B6_CHILD_ROOT"),
        std::env::var_os("B6_CHILD_REPO"),
    ) else {
        return;
    };
    let sc = scope_of(Path::new(&repo_dir));
    for i in 0..25 {
        append_in(Path::new(&root), &sc, &rec(&format!("T{i}"), "allow", None), Utc::now()).unwrap();
    }
}

fn assert_chain_intact(f: &Path, expect: usize) {
    let ls = lines_of(f);
    assert_eq!(ls.len(), expect, "no lost or torn appends");
    let mut prev = "0".repeat(64);
    for (i, l) in ls.iter().enumerate() {
        let v = json(l); // a torn/interleaved line fails to parse
        assert_eq!(v["seq"], i as u64, "seq must be dense and unique: line {i}");
        assert_eq!(v["prev"], prev.as_str(), "chain link broken at {i}");
        prev = sha_hex(l.as_bytes());
    }
}

#[test]
fn concurrent_threads_never_break_chain_or_duplicate_seq() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let sc = scope_of(&r);
    let root = tmp.path().join("audit");
    std::thread::scope(|s| {
        for t in 0..8 {
            let (root, sc) = (&root, &sc);
            s.spawn(move || {
                for i in 0..25 {
                    append_in(root, sc, &rec(&format!("T{t}-{i}"), "allow", None), Utc::now()).unwrap();
                }
            });
        }
    });
    assert_chain_intact(&audit_path(&root, &sc), 200);
}

#[test]
fn concurrent_processes_never_break_chain_or_duplicate_seq() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let sc = scope_of(&r);
    let root = tmp.path().join("audit");
    let exe = std::env::current_exe().unwrap();
    let mut kids = Vec::new();
    for _ in 0..4 {
        kids.push(
            Command::new(&exe)
                .args(["--exact", "concurrent_child_appender", "--test-threads=1"])
                .env("B6_CHILD_ROOT", &root)
                .env("B6_CHILD_REPO", &r)
                .spawn()
                .unwrap(),
        );
    }
    for mut k in kids {
        assert!(k.wait().unwrap().success());
    }
    assert_chain_intact(&audit_path(&root, &sc), 100);
}

/// C1 common entry wiring: a gate verdict recorded through the shared
/// `usage_log::record_gate_verdict` also lands in the audit chain.
#[test]
fn common_entry_verdict_is_appended_to_the_audit_chain() {
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let usage = tmp.path().join("usage");
    let root = tmp.path().join("audit");
    std::env::set_var(harness_core::usage_log::USAGE_DIR_ENV, &usage);
    std::env::set_var(AUDIT_DIR_ENV, &root);
    std::env::set_var("CLAUDE_CODE_SESSION_ID", "raw-session-id-xyz");
    harness_core::usage_log::begin_entry(harness_core::usage_log::Kind::Pretooluse, "blastguard");
    harness_core::usage_log::note_payload_cwd(r.to_str().unwrap());
    harness_core::usage_log::record_gate_verdict(harness_core::usage_log::Outcome::Deny, Some("rm-rf")).unwrap();

    // The real-uid scope the entry resolves (same default source as `scope::resolve`).
    let sc = match harness_core::scope::resolve(&r) {
        Determination::Known(s) => s,
        Determination::Undetermined(w) => panic!("{w:?}"),
    };
    let ls = lines_of(&audit_path(&root, &sc));
    assert_eq!(ls.len(), 1, "exactly one audit line for the verdict: {ls:?}");
    let v = json(&ls[0]);
    assert_eq!(v["seq"], 0);
    assert_eq!(v["gate"], "blastguard");
    assert_eq!(v["outcome"], "deny");
    assert_eq!(v["rule"], "rm-rf");
    assert!(v["tool"].is_string());
}

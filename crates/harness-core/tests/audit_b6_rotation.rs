//! want c7db6dae (review R49-2/R49-3): audit log rotation that keeps the hash
//! chain verifiable, and a scope-local record of dropped appends.
//!
//! PINNED DESIGN (reversible; test author's choices, noted for the master):
//! - `harness_core::audit::MAX_BYTES_ENV` = `"HARNESS_AUDIT_MAX_BYTES"`;
//!   `harness_core::audit::DEFAULT_MAX_BYTES` = 64 MiB. Unparseable or `0`
//!   falls back to the default (a bad value must neither disable the log nor
//!   rotate on every append).
//! - Rotation: an `append_in` that finds `audit.jsonl` LARGER than the limit
//!   (len > max) renames it to `audit.<n>.jsonl` (n = 1, 2, 3 ... increasing,
//!   decimal, no padding) before appending. The new `audit.jsonl`'s first
//!   line carries `seq` = previous seq + 1 (dense across segments) and `prev`
//!   = sha256 of the LAST line of the rotated segment (not 64 zeros).
//!   The chain is therefore one chain across segments in order
//!   `audit.1.jsonl, audit.2.jsonl, ..., audit.jsonl`.
//! - Failure record: `harness_core::audit::FAILURES_FILE` = `"audit-failures"`.
//!   When `usage_log`'s audit append fails and the scope is known, one JSON
//!   line is ALSO appended to `scoped_dir(root, scope)/audit-failures` (next
//!   to `audit.jsonl`), in addition to the existing `<usage dir>/audit-failures`.
//!
//! RED on main: the constants do not exist (compile error), nothing rotates,
//! and the failure path writes only to the usage dir.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use chrono::Utc;
use harness_core::audit::{
    append_in, audit_path, Record, AUDIT_DIR_ENV, DEFAULT_MAX_BYTES, FAILURES_FILE, MAX_BYTES_ENV,
};
use harness_core::scope::{resolve_with, scoped_dir, Scope, UserId};
use harness_core::verdict::Determination;
use sha2::Digest;

/// Env is process-global; every test serializes on this and sets what it needs.
static ENV: Mutex<()> = Mutex::new(());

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

fn repo(base: &Path, name: &str) -> PathBuf {
    let p = base.join(name);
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

fn append_n(root: &Path, sc: &Scope, n: usize) {
    for i in 0..n {
        let tool = format!("Tool{i}");
        append_in(
            root,
            sc,
            &Record { tool: &tool, gate: "blastguard", outcome: "allow", rule: None, session: "s" },
            Utc::now(),
        )
        .unwrap();
    }
}

fn sha_hex(bytes: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes))
}

fn lines_of(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p).unwrap().lines().map(str::to_string).collect()
}

fn json(l: &str) -> serde_json::Value {
    serde_json::from_str(l).unwrap()
}

/// `audit.<n>.jsonl` files in `dir`, sorted by numeric n.
fn segments(dir: &Path) -> Vec<(u64, PathBuf)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(mid) = name.strip_prefix("audit.").and_then(|s| s.strip_suffix(".jsonl")) {
            if let Ok(n) = mid.parse::<u64>() {
                v.push((n, e.path()));
            }
        }
    }
    v.sort();
    v
}

#[test]
fn pinned_constants() {
    assert_eq!(MAX_BYTES_ENV, "HARNESS_AUDIT_MAX_BYTES");
    assert_eq!(DEFAULT_MAX_BYTES, 64 * 1024 * 1024);
    assert_eq!(FAILURES_FILE, "audit-failures");
}

#[test]
fn exceeding_the_limit_rotates_and_the_chain_continues_across_segments() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let sc = scope_of(&r);
    let root = tmp.path().join("audit");
    // limit 1 byte: any non-empty log is "larger than the limit", so every
    // append after the first rotates -> one line per segment, deterministic.
    std::env::set_var(MAX_BYTES_ENV, "1");
    append_n(&root, &sc, 4);
    std::env::remove_var(MAX_BYTES_ENV);

    let live = audit_path(&root, &sc);
    let dir = live.parent().unwrap().to_path_buf();
    let segs = segments(&dir);
    assert_eq!(
        segs.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        vec![1, 2, 3],
        "3 rotated segments audit.1..3.jsonl expected, found {segs:?}"
    );

    // All lines in segment order, then the live file.
    let mut all: Vec<String> = Vec::new();
    for (_, p) in &segs {
        all.extend(lines_of(p));
    }
    all.extend(lines_of(&live));
    assert_eq!(all.len(), 4, "no line lost or duplicated by rotation: {all:?}");
    for (i, l) in all.iter().enumerate() {
        let v = json(l);
        assert_eq!(v["seq"], i as u64, "seq stays dense across segments");
        let want_prev = if i == 0 {
            "0".repeat(64)
        } else {
            sha_hex(all[i - 1].as_bytes())
        };
        assert_eq!(v["prev"], want_prev, "line {i}: prev must link to the previous line, even across a rotation (not 64 zeros)");
    }
    // Explicitly: the live file starts mid-chain.
    assert_ne!(json(&lines_of(&live)[0])["prev"], "0".repeat(64));
}

#[test]
fn under_the_limit_nothing_rotates() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let sc = scope_of(&r);
    let root = tmp.path().join("audit");
    std::env::set_var(MAX_BYTES_ENV, "10000000");
    append_n(&root, &sc, 4);
    std::env::remove_var(MAX_BYTES_ENV);
    let live = audit_path(&root, &sc);
    assert!(segments(live.parent().unwrap()).is_empty());
    assert_eq!(lines_of(&live).len(), 4);
}

#[test]
fn zero_or_garbage_limit_falls_back_to_the_default_and_does_not_rotate_small_logs() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    for bad in ["0", "abc", ""] {
        let tmp = tempfile::tempdir().unwrap();
        let r = repo(tmp.path(), "r1");
        let sc = scope_of(&r);
        let root = tmp.path().join("audit");
        std::env::set_var(MAX_BYTES_ENV, bad);
        append_n(&root, &sc, 3);
        std::env::remove_var(MAX_BYTES_ENV);
        let live = audit_path(&root, &sc);
        assert!(
            segments(live.parent().unwrap()).is_empty(),
            "limit {bad:?} must fall back to the 64 MiB default, not rotate every append"
        );
        assert_eq!(lines_of(&live).len(), 3, "limit {bad:?}");
    }
}

/// R49-3: a dropped append leaves a record NEXT TO the log, so `verify` (which
/// only gets the audit dir) can see it. Today it goes only to the usage dir.
#[test]
fn a_failed_audit_append_is_recorded_in_the_scope_local_failures_file() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    let r = repo(tmp.path(), "r1");
    let usage = tmp.path().join("usage");
    let root = tmp.path().join("audit");
    std::env::set_var(harness_core::usage_log::USAGE_DIR_ENV, &usage);
    std::env::set_var(AUDIT_DIR_ENV, &root);
    std::env::set_var("CLAUDE_CODE_SESSION_ID", "raw-session-id-xyz");
    let sc = match harness_core::scope::resolve(&r) {
        Determination::Known(s) => s,
        Determination::Undetermined(w) => panic!("{w:?}"),
    };
    // Make the append fail: an unparseable tail line is AuditError::BadTail.
    let live = audit_path(&root, &sc);
    std::fs::create_dir_all(live.parent().unwrap()).unwrap();
    std::fs::write(&live, b"this is not json\n").unwrap();

    harness_core::usage_log::begin_entry(harness_core::usage_log::Kind::Pretooluse, "blastguard");
    harness_core::usage_log::note_payload_cwd(r.to_str().unwrap());
    harness_core::usage_log::record_gate_verdict(harness_core::usage_log::Outcome::Deny, Some("rm-rf")).unwrap();

    let local = scoped_dir(&root, &sc).join(FAILURES_FILE);
    let body = std::fs::read_to_string(&local).unwrap_or_else(|e| {
        panic!("scope-local {} must exist after a dropped append: {e}", local.display())
    });
    assert_eq!(body.lines().count(), 1, "one line per dropped append: {body:?}");
    let v = json(body.lines().next().unwrap());
    assert_eq!(v["gate"], "blastguard");
    assert!(v["error"].is_string());
    // The existing usage-dir record is kept (additive, not a move).
    assert!(usage.join("audit-failures").exists());
}

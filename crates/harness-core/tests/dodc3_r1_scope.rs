#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! DoD-C3 R1 (spec harness-dodc3): every usage line a hook invocation writes
//! carries one `scope` — Known `{"user":"<uid>","repo":"<64 hex>"}` or the
//! string `"undetermined"` — resolved from the PAYLOAD cwd first, process cwd
//! only when the payload has none. Test author is not the implementer.
//!
//! Command: `cargo test -p harness-core --test dodc3_r1_scope`
//!
//! Real gate: `modelguard gate` (an in-scope PreToolUse gate), built from the
//! workspace. Not covered here (R2's file covers the panic path): the
//! body-panic scope. NOT proven here: the exact hash domain string, because
//! the spec gives no public API for it; instead the repo value is checked as
//! 64 hex, stable across main tree / linked worktree, different for another
//! repo, and different from the plain SHA-256 of the repo key / path.

mod dodc3_common;
use dodc3_common::*;

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// One modelguard invocation in a fresh sandbox; returns its usage lines.
fn one_run(proc_cwd: &Path, payload_cwd: Option<&str>, model: Option<&str>) -> Vec<Value> {
    let sb = sandbox("r1");
    run_modelguard(sb.path(), proc_cwd, payload_cwd, model);
    let lines = read_usage(&sb.path().join("usage"));
    assert!(!lines.is_empty(), "no usage line at all (F1: >=1 required)");
    lines
}

fn repo_of(lines: &[Value]) -> String {
    let first = &lines[0]["scope"];
    first["repo"]
        .as_str()
        .unwrap_or_else(|| panic!("scope not Known: {first}"))
        .to_string()
}

#[test]
fn known_scope_on_every_line_user_is_uid_repo_is_hex64() {
    let sb = sandbox("r1a");
    let a = mk_repo(sb.path(), "repoA");
    let ap = a.to_str().unwrap();
    let r = run_modelguard(sb.path(), &a, Some(ap), None);
    let _ = r;
    let lines = read_usage(&sb.path().join("usage"));
    assert!(
        lines.len() >= 2,
        "need invoked + verdict line, got {lines:?}"
    );
    let want_uid = uid();
    for l in &lines {
        let s = &l["scope"];
        assert_eq!(s["user"], Value::String(want_uid.clone()), "line {l}");
        let repo = s["repo"]
            .as_str()
            .unwrap_or_else(|| panic!("repo missing: {l}"));
        assert!(is_hex64(repo), "repo not ^[0-9a-f]{{64}}$: {l}");
    }
    // Not the raw key, not plain sha256 of key/path (domain separation).
    let key = harness_core::scope::resolve(&a);
    let key_str = match &key {
        harness_core::verdict::Determination::Known(s) => s.repo().as_str().to_string(),
        other => panic!("scope::resolve({}) not Known: {other:?}", a.display()),
    };
    let repo = lines[0]["scope"]["repo"].as_str().unwrap();
    for cand in [key_str.as_str(), ap] {
        let plain = format!("{:x}", Sha256::digest(cand.as_bytes()));
        assert_ne!(
            repo, plain,
            "repo must be a domain-separated hash, not plain sha256({cand})"
        );
        assert_ne!(repo, cand);
    }
}

#[test]
fn linked_worktree_same_repo_other_repo_differs() {
    let sb = sandbox("r1b");
    let a = mk_repo(sb.path(), "repoA");
    let wt = sb.path().join("wt");
    git(&a, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    let wt = wt.canonicalize().unwrap();
    let b = mk_repo(sb.path(), "repoB");
    let ra = repo_of(&one_run(&a, Some(a.to_str().unwrap()), None));
    let rw = repo_of(&one_run(&wt, Some(wt.to_str().unwrap()), None));
    let rb = repo_of(&one_run(&b, Some(b.to_str().unwrap()), None));
    assert_eq!(
        ra, rw,
        "main tree and linked worktree must share one repo value"
    );
    assert_ne!(ra, rb, "different repos must differ");
}

#[test]
fn basename_and_path_never_logged_and_repo_length_is_constant() {
    let sb = sandbox("r1c");
    let uniq = format!("zq-repo-probe-{}", std::process::id());
    let a = mk_repo(sb.path(), &uniq);
    let deep = sb.path().join("d1/d2/d3/d4/d5/d6/d7/d8");
    std::fs::create_dir_all(&deep).unwrap();
    let b = mk_repo(
        &deep,
        "a-much-much-much-longer-repository-directory-name-for-b",
    );
    let sb2 = sandbox("r1c2");
    run_modelguard(sb2.path(), &a, Some(a.to_str().unwrap()), None);
    let raw = raw_usage(&sb2.path().join("usage"));
    assert!(!raw.trim().is_empty(), "log must be non-empty");
    assert!(
        !raw.contains(&uniq),
        "basename leaked into usage log: {raw}"
    );
    assert!(
        !raw.contains(a.to_str().unwrap()),
        "absolute path leaked: {raw}"
    );
    for l in raw.lines() {
        assert!(l.len() < 512, "line >= 512 bytes: {l}");
    }
    let lines = read_usage(&sb2.path().join("usage"));
    let la = repo_of(&lines).len();
    let lb = repo_of(&one_run(&b, Some(b.to_str().unwrap()), None)).len();
    assert_eq!(la, 64);
    assert_eq!(la, lb, "repo value length must not depend on path length");
}

#[test]
fn payload_cwd_wins_over_process_cwd() {
    let sb = sandbox("r1d");
    let a = mk_repo(sb.path(), "repoA");
    let b = mk_repo(sb.path(), "repoB");
    let x = mk_nongit(sb.path(), "plain");
    let ra = repo_of(&one_run(&a, Some(a.to_str().unwrap()), None));
    let rb = repo_of(&one_run(&b, Some(b.to_str().unwrap()), None));
    // process cwd non-git, payload cwd = A -> A
    assert_eq!(repo_of(&one_run(&x, Some(a.to_str().unwrap()), None)), ra);
    // process cwd = A, payload cwd = B -> B
    assert_eq!(repo_of(&one_run(&a, Some(b.to_str().unwrap()), None)), rb);
    // payload without cwd -> process cwd
    assert_eq!(repo_of(&one_run(&a, None, None)), ra);
    // payload with empty cwd -> process cwd
    assert_eq!(repo_of(&one_run(&a, Some(""), None)), ra);
}

#[test]
fn removed_worktree_payload_cwd_is_undetermined_not_process_cwd_repo() {
    let sb = sandbox("r1e");
    let a = mk_repo(sb.path(), "repoA");
    let wt = sb.path().join("wt-gone");
    git(&a, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    let wt_s = wt.canonicalize().unwrap().to_str().unwrap().to_string();
    git(&a, &["worktree", "remove", "--force", wt.to_str().unwrap()]);
    assert!(!Path::new(&wt_s).exists());
    let lines = one_run(&a, Some(&wt_s), None);
    for l in &lines {
        assert_eq!(
            l["scope"],
            Value::String("undetermined".into()),
            "must not fall to process cwd repo: {l}"
        );
    }
}

#[test]
fn unresolvable_scope_is_explicit_undetermined_on_every_line() {
    let sb = sandbox("r1f");
    let x = mk_nongit(sb.path(), "plain1");
    let y = mk_nongit(sb.path(), "plain2");
    for model in [None, Some("fable")] {
        let lines = one_run(&x, Some(y.to_str().unwrap()), model);
        assert!(lines.len() >= 2, "need invoked + verdict: {lines:?}");
        for l in &lines {
            let s = l
                .get("scope")
                .unwrap_or_else(|| panic!("scope key missing: {l}"));
            assert_eq!(s, &Value::String("undetermined".into()), "line {l}");
        }
    }
}

#[test]
fn all_lines_of_one_invocation_share_one_scope_and_groups_do_not_mix() {
    let sb = sandbox("r1g");
    let a = mk_repo(sb.path(), "repoA");
    let b = mk_repo(sb.path(), "repoB");
    let x = mk_nongit(sb.path(), "plain");
    let mut groups = std::collections::BTreeSet::new();
    for (proc_cwd, payload_cwd) in [(&a, &a), (&b, &b), (&x, &x)] {
        let lines = one_run(proc_cwd, Some(payload_cwd.to_str().unwrap()), None);
        assert!(lines.len() >= 2);
        let first = lines[0]["scope"].clone();
        assert!(!first.is_null(), "scope missing: {}", lines[0]);
        for l in &lines {
            assert_eq!(l["scope"], first, "one invocation, one scope: {lines:?}");
        }
        groups.insert(first.to_string());
    }
    assert_eq!(
        groups.len(),
        3,
        "A, B and undetermined must be 3 distinct groups: {groups:?}"
    );
    assert!(groups.contains("\"undetermined\""));
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! DoD-C3 R4 (spec harness-dodc3): an unresolvable scope is logged as the
//! explicit string "undetermined" and is its own bucket; scope never changes a
//! verdict except through blastguard's profile layer, which stays restrictive.
//! Test author is not the implementer.
//!
//! Command: `cargo test -p harness-core --test dodc3_r4_undetermined`
//!
//! Coverage statement (what this does NOT prove): scope-independence
//! (git repo vs non-git dir, same payload -> same stdout/exit) is driven only
//! for modelguard (allow + deny) and fde prompt-submit (block + allow).
//! Every other in-scope (a) gate is listed in NOT_DRIVEN below as UNPROVEN, not
//! silently passed; gates whose behaviour legitimately reads git state
//! (reviewgate, precommit-audit, ...) cannot be compared git-vs-non-git with a
//! one-size input and are in that list.

mod dodc3_common;
use dodc3_common::table::IN_SCOPE_A;
use dodc3_common::*;

use serde_json::Value;
use std::collections::BTreeSet;

const DRIVEN: &[(&str, &str)] = &[("modelguard", "gate"), ("fde", "prompt-submit")];
const PROFILE_LAYER: &[(&str, &str)] = &[("blastguard", "")];

#[test]
fn scope_independence_table_is_exhaustive_and_unproven_gates_are_named() {
    let table: BTreeSet<(&str, &str)> = IN_SCOPE_A.iter().map(|e| (e.1, e.2)).collect();
    for k in DRIVEN.iter().chain(PROFILE_LAYER) {
        assert!(table.contains(k), "{k:?} is not in the in-scope (a) table");
    }
    let not_driven: Vec<_> = table
        .iter()
        .filter(|k| !DRIVEN.contains(k) && !PROFILE_LAYER.contains(k))
        .collect();
    // Printed on purpose: these are UNPROVEN by this file (visible in --nocapture).
    eprintln!("NOT_DRIVEN (unproven scope-independence): {not_driven:?}");
    assert!(!DRIVEN.is_empty());
}

fn two_dirs() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let sb = sandbox("r4");
    let repo = mk_repo(sb.path(), "repo");
    let plain = mk_nongit(sb.path(), "plain");
    (sb, repo, plain)
}

#[test]
fn modelguard_verdict_is_identical_in_and_out_of_git() {
    let exe = bin("modelguard", "modelguard");
    for model in [None, Some("fable")] {
        let (sb, repo, plain) = two_dirs();
        let a = run_in(
            sb.path(),
            &exe,
            &["gate"],
            &repo,
            &modelguard_payload(Some(repo.to_str().unwrap()), model),
            Some("s"),
            &[],
        );
        let sb2 = sandbox("r4b");
        let b = run_in(
            sb2.path(),
            &exe,
            &["gate"],
            &plain,
            &modelguard_payload(Some(plain.to_str().unwrap()), model),
            Some("s"),
            &[],
        );
        assert_eq!(a.stdout(), b.stdout(), "model={model:?}");
        assert_eq!(a.code(), b.code(), "model={model:?}");
        if model.is_some() {
            assert!(
                a.stdout().contains("deny"),
                "control: deny expected: {}",
                a.stdout()
            );
        }
        // and the non-git log is explicitly undetermined on every line
        let lines = read_usage(&sb2.path().join("usage"));
        assert!(!lines.is_empty(), "F1: >=1 line");
        for l in &lines {
            assert_eq!(l["scope"], Value::String("undetermined".into()), "{l}");
        }
    }
}

#[test]
fn fde_prompt_submit_verdict_is_identical_in_and_out_of_git() {
    let exe = bin("fde", "fde");
    for prompt in ["/flow", "hello there"] {
        let (sb, repo, plain) = two_dirs();
        let mk = |cwd: &std::path::Path| {
            serde_json::json!({
                "session_id": "dodc3-fde", "cwd": cwd, "hook_event_name": "UserPromptSubmit",
                "permission_mode": "default", "prompt": prompt,
            })
            .to_string()
        };
        let a = run_in(
            sb.path(),
            &exe,
            &["prompt-submit"],
            &repo,
            &mk(&repo),
            Some("dodc3-fde"),
            &[],
        );
        let sb2 = sandbox("r4c");
        let b = run_in(
            sb2.path(),
            &exe,
            &["prompt-submit"],
            &plain,
            &mk(&plain),
            Some("dodc3-fde"),
            &[],
        );
        assert_eq!(a.stdout(), b.stdout(), "prompt={prompt}");
        assert_eq!(a.code(), b.code(), "prompt={prompt}");
        if prompt == "/flow" {
            assert!(
                a.stdout().contains("\"block\"") && b.stdout().contains("\"block\""),
                "control: /flow must block in and out of git: {:?} / {:?}",
                a.stdout(),
                b.stdout()
            );
        }
        let lines = read_usage(&sb2.path().join("usage"));
        assert!(!lines.is_empty(), "F1: >=1 line");
        for l in &lines {
            assert_eq!(l["scope"], Value::String("undetermined".into()), "{l}");
        }
    }
}

#[test]
fn usage_log_groups_by_user_repo_with_undetermined_as_its_own_bucket() {
    let sb = sandbox("r4g");
    let a = mk_repo(sb.path(), "repoA");
    let b = mk_repo(sb.path(), "repoB");
    let x = mk_nongit(sb.path(), "plain");
    // one shared usage dir for all three runs
    for cwd in [&a, &b, &x] {
        run_modelguard(sb.path(), cwd, Some(cwd.to_str().unwrap()), None);
    }
    let lines = read_usage(&sb.path().join("usage"));
    let mut groups: std::collections::BTreeMap<String, usize> = Default::default();
    for l in &lines {
        let key = match &l["scope"] {
            Value::String(s) if s == "undetermined" => "undetermined".to_string(),
            Value::Object(o) => format!("{}/{}", o["user"], o["repo"]),
            other => panic!("scope neither Known nor \"undetermined\": {other} in {l}"),
        };
        *groups.entry(key).or_default() += 1;
    }
    assert_eq!(groups.len(), 3, "A, B, undetermined: {groups:?}");
    assert!(groups.values().all(|n| *n >= 1));
    let und = groups.get("undetermined").copied().unwrap_or(0);
    assert!(und >= 1, "undetermined bucket missing: {groups:?}");
    assert!(
        groups
            .keys()
            .filter(|k| k.as_str() != "undetermined")
            .all(|k| k.contains('/') && !k.contains("undetermined")),
        "undetermined must not be mixed into a user/repo group: {groups:?}"
    );
}

// ---------- blastguard profile layer stays restrictive ----------

fn blastguard_denies(
    cwd: &std::path::Path,
    proc_cwd: &std::path::Path,
    sb: &std::path::Path,
    command: &str,
) -> (bool, String) {
    let exe = bin("blastguard", "blastguard");
    std::fs::create_dir_all(sb.join("store")).unwrap();
    let payload = serde_json::json!({
        "session_id": "dodc3-prof", "cwd": cwd, "hook_event_name": "PreToolUse",
        "tool_name": "Bash", "tool_input": {"command": command},
    })
    .to_string();
    let r = run_in(
        sb,
        &exe,
        &[],
        proc_cwd,
        &payload,
        Some("dodc3-prof"),
        &[
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
            ("CLAUDE_PROJECT_DIR", cwd.to_str().unwrap()),
            (
                "BLASTGUARD_APPROVALS_DIR",
                sb.join("store").to_str().unwrap(),
            ),
        ],
    );
    (r.stdout().contains("\"deny\""), r.stdout())
}

#[test]
fn profile_layer_undetermined_scope_inside_git_work_tree_does_not_allow() {
    // No baseline/user profile enabling prod_destructive: a healthy repo / a
    // non-git dir ALLOW `kubectl delete`; a work tree whose scope cannot be
    // resolved (broken `.git`) must NOT (restrictive), per profile_layer.rs.
    let cmd = "kubectl delete pod web-1";
    let sb = sandbox("r4p1");
    let healthy = mk_repo(sb.path(), "healthy");
    let (denied, out) = blastguard_denies(&healthy, &healthy, sb.path(), cmd);
    assert!(
        !denied,
        "control (healthy repo, no layers) must allow: {out}"
    );

    let sb = sandbox("r4p2");
    let plain = mk_nongit(sb.path(), "plain");
    let (denied, out) = blastguard_denies(&plain, &plain, sb.path(), cmd);
    assert!(!denied, "control (non-git, no layers) must allow: {out}");

    let sb = sandbox("r4p3");
    // Scope undetermined INSIDE a git work tree by a black-box means (no
    // resolve_with seam): payload cwd is a path that no longer exists under a
    // live repo (like a removed worktree dir); process cwd is the repo.
    let repo = mk_repo(sb.path(), "repo");
    let gone = repo.join("gone/sub");
    assert!(!gone.exists());
    let (denied, out) = blastguard_denies(&gone, &repo, sb.path(), cmd);
    assert!(
        denied,
        "scope undetermined inside a git work tree must resolve restrictive (deny), got: {out}"
    );
}

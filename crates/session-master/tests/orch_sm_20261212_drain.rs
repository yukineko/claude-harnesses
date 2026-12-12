#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (orch-sm, 2026-12-12): member merge allow, automatic coalesced drain,
//! hook wiring, coalesced rollout, failover. Test author != implementer.
//!
//! # Contracts fixed by these tests
//!
//! `session-master drain [--session S] [--cwd D]` (master-only, serial, coalescing):
//!   * Refuses (exit 1, no side effect) when `S` is not the master after election.
//!   * State unreadable / undeterminable -> exit 2, no push, no rollout (fail-closed).
//!   * Otherwise exit 0 and stdout is a JSON object. It processes the pending
//!     queue of the group:
//!       - kind `push` items are COALESCED: if the main tree (the repo root
//!         checkout, branch `main`) is clean (no tracked modification, no
//!         MERGE_HEAD) and `main` is ahead of `origin/main`, exactly ONE
//!         `git push origin main` runs and every pending push item is completed
//!         (status `done`, outcome ok). If `main == origin/main`, zero pushes and
//!         the items are completed as "nothing to push" (status `done`).
//!         If the tree is dirty or MERGE_HEAD exists, zero pushes and the items
//!         stay `pending` (exit 0; deferred, not failed).
//!       - kind `rollout` items are COALESCED: the command named by env
//!         `SESSION_MASTER_ROLLOUT_CMD` (a path to an executable, run with the
//!         main tree as cwd; default `scripts/rollout-plugins.sh`) runs ONCE for N
//!         pending rollout items, which are then completed `done`.
//!   * The master may be promoted by election inside `drain` (failover): the
//!     drain of a promoted member processes items the old master left pending.
//!
//! `session-master hook drain` (stdin = hook payload with `session_id`, `cwd`):
//!   runs the same drain when the payload session is the master, does nothing
//!   (exit 0, no push, queue untouched) otherwise. `hooks/hooks.json` registers
//!   it under `Stop` and/or `PostToolUse`.
//!
//! Gate (SM1): a MEMBER is allowed `git merge <branch>` in the main tree,
//! `condukt worktree merge ...` and `backlog add ...`; member `git push` and
//! `scripts/rollout-plugins.sh` stay denied AND queued.
mod support;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use support::*;

const NOW: i64 = T0 + 5;
const RED: &str = "RED(orch-sm)";

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@e"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

struct Env {
    sb: Sandbox,
    origin: PathBuf,
    pushes: PathBuf,
}

impl Env {
    /// Sandbox with master A, member B, a tracked file, a local bare origin
    /// (inside the temp dir) already in sync, and a post-receive counter hook.
    fn new() -> Env {
        let sb = Sandbox::new();
        sb.master_and_member();
        let root = sb.tmp.path().canonicalize().unwrap();
        let origin = root.join("origin.git");
        git(&root, &["init", "--bare", "-b", "main", origin.to_str().unwrap()]);
        std::fs::write(sb.repo.join("file.txt"), "base\n").unwrap();
        git(&sb.repo, &["add", "file.txt"]);
        git(&sb.repo, &["commit", "-m", "base"]);
        git(&sb.repo, &["remote", "add", "origin", origin.to_str().unwrap()]);
        git(&sb.repo, &["push", "-u", "origin", "main"]);
        let pushes = root.join("pushes.log");
        let hook = origin.join("hooks").join("post-receive");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(
            &hook,
            format!("#!/bin/sh\necho push >> {}\n", pushes.display()),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env { sb, origin, pushes }
    }

    fn commit_ahead(&self) {
        git(&self.sb.repo, &["commit", "--allow-empty", "-m", "ahead"]);
    }

    fn push_count(&self) -> usize {
        std::fs::read_to_string(&self.pushes)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    fn main_sha(&self) -> String {
        git(&self.sb.repo, &["rev-parse", "main"])
    }

    fn origin_sha(&self) -> String {
        git(&self.origin, &["rev-parse", "main"])
    }

    fn request(&self, who: &str, kind: &str, cmd: &str) -> String {
        let o = self
            .sb
            .sm(&["request", "--kind", kind, "--command", cmd], who, NOW);
        assert_eq!(o.code, 0, "request failed: {}", o.stderr);
        o.json()["id"].as_str().unwrap().to_string()
    }

    fn three_push_requests(&self) -> Vec<String> {
        vec![
            self.request("B", "push", "git push origin main"),
            self.request("B", "push", "git push origin HEAD:main"),
            self.request("B", "push", "git push"),
        ]
    }

    fn statuses(&self, ids: &[String], at: i64) -> Vec<String> {
        let st = self.sb.status("A", at);
        ids.iter()
            .map(|id| {
                st["queue"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["id"] == id.as_str())
                    .map(|i| i["status"].as_str().unwrap().to_string())
                    .unwrap_or_else(|| "missing".into())
            })
            .collect()
    }

    fn hook_drain(&self, who: &str, now: i64) -> Out {
        let payload = json!({
            "session_id": who,
            "cwd": self.sb.repo.to_str().unwrap(),
            "hook_event_name": "Stop",
        });
        self.sb.run_with(
            &["hook", "drain"],
            &now.to_string(),
            &[],
            Some(&payload.to_string()),
        )
    }
}

fn all(v: &[String], s: &str) -> bool {
    v.iter().all(|x| x == s)
}

// ---------------------------------------------------------------- SM1

fn member_allowed_in_main(cmd: &str) {
    let sb = Sandbox::new();
    let _wt = sb.worktree("wt-feature", "feature");
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, cmd, NOW);
    assert_eq!(o.code, 0, "{cmd:?}: stderr {}", o.stderr);
    assert!(
        !is_deny(&o),
        "member must be ALLOWED {cmd:?} in the main tree: {:?}",
        o.stdout
    );
}

#[test]
#[ignore = "RED(orch-sm): SM1 member `git merge <branch>` in the main tree must be allowed (currently denied+queued with no drain)"]
fn sm1_member_git_merge_allowed() {
    member_allowed_in_main("git merge feature");
}

#[test]
#[ignore = "RED(orch-sm): SM1 member `condukt worktree merge` must be allowed"]
fn sm1_member_condukt_worktree_merge_allowed() {
    member_allowed_in_main("condukt worktree merge feature");
}

#[test]
fn sm1_control_member_backlog_add_allowed() {
    member_allowed_in_main("backlog add --title x");
}

#[test]
fn sm1_control_member_push_denied_and_queued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "git push origin main", NOW);
    assert!(is_deny(&o), "member push must deny: {}", o.stdout);
    let st = sb.status("A", NOW + 1);
    let q = st["queue"].as_array().unwrap();
    assert_eq!(q.len(), 1, "denied push must be queued: {q:?}");
    assert_eq!(q[0]["kind"], "push");
    assert_eq!(q[0]["status"], "pending");
}

#[test]
fn sm1_control_member_rollout_denied_and_queued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "scripts/rollout-plugins.sh", NOW);
    assert!(is_deny(&o), "member rollout must deny: {}", o.stdout);
    let st = sb.status("A", NOW + 1);
    let q = st["queue"].as_array().unwrap();
    assert_eq!(q.len(), 1, "denied rollout must be queued: {q:?}");
    assert_eq!(q[0]["kind"], "rollout");
}

#[test]
fn sm1_control_master_push_allowed() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("A", &sb.repo, "git push origin main", NOW);
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_deny(&o), "master push must allow: {}", o.stdout);
}

// ---------------------------------------------------------------- SM2

#[test]
#[ignore = "RED(orch-sm): SM2a `drain` subcommand missing; 3 pending pushes must coalesce into exactly one push"]
fn sm2a_three_requests_one_push() {
    let e = Env::new();
    e.commit_ahead();
    let before = e.push_count();
    let ids = e.three_push_requests();
    assert_ne!(e.main_sha(), e.origin_sha(), "fixture: main must be ahead");
    let o = e.sb.sm(&["drain"], "A", NOW + 1);
    assert_eq!(o.code, 0, "drain stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(e.origin_sha(), e.main_sha(), "origin/main must equal main");
    assert_eq!(e.push_count() - before, 1, "exactly one push");
    assert!(all(&e.statuses(&ids, NOW + 2), "done"), "all 3 completed");
}

#[test]
#[ignore = "RED(orch-sm): SM2b `drain` subcommand missing; in-sync main must complete requests with zero pushes"]
fn sm2b_nothing_to_push_zero_pushes() {
    let e = Env::new();
    let ids = e.three_push_requests();
    let before = e.push_count();
    let o = e.sb.sm(&["drain"], "A", NOW + 1);
    assert_eq!(o.code, 0, "drain stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(e.push_count(), before, "zero pushes");
    assert!(
        all(&e.statuses(&ids, NOW + 2), "done"),
        "completed as nothing-to-push"
    );
}

#[test]
#[ignore = "RED(orch-sm): SM2c `drain` subcommand missing; dirty main tree must not push and leave requests pending"]
fn sm2c_dirty_tree_no_push_pending() {
    let e = Env::new();
    e.commit_ahead();
    std::fs::write(e.sb.repo.join("file.txt"), "dirty\n").unwrap();
    let ids = e.three_push_requests();
    let before = e.push_count();
    let o = e.sb.sm(&["drain"], "A", NOW + 1);
    assert_eq!(o.code, 0, "drain stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(e.push_count(), before, "no push while dirty");
    assert_ne!(e.origin_sha(), e.main_sha());
    assert!(all(&e.statuses(&ids, NOW + 2), "pending"), "stay pending");
}

#[test]
#[ignore = "RED(orch-sm): SM2c `drain` subcommand missing; MERGE_HEAD present must not push and leave requests pending"]
fn sm2c_merge_head_no_push_pending() {
    let e = Env::new();
    e.commit_ahead();
    let head = e.main_sha();
    std::fs::write(e.sb.repo.join(".git").join("MERGE_HEAD"), format!("{head}\n")).unwrap();
    let ids = e.three_push_requests();
    let before = e.push_count();
    let o = e.sb.sm(&["drain"], "A", NOW + 1);
    assert_eq!(o.code, 0, "drain stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(e.push_count(), before, "no push mid-merge");
    assert!(all(&e.statuses(&ids, NOW + 2), "pending"), "stay pending");
}

#[test]
#[ignore = "RED(orch-sm): SM2d `drain` subcommand missing; non-master drain must refuse with non-zero and not push"]
fn sm2d_member_drain_refused() {
    let e = Env::new();
    e.commit_ahead();
    let ids = e.three_push_requests();
    let before = e.push_count();
    let o = e.sb.sm(&["drain"], "B", NOW + 1);
    assert_eq!(o.code, 1, "member drain must exit 1 (refused): {}", o.stderr);
    assert!(
        !o.stderr.contains("usage") && !o.stderr.contains("不明"),
        "must be a role refusal, not a usage error: {}",
        o.stderr
    );
    assert_eq!(e.push_count(), before, "no push");
    assert_ne!(e.origin_sha(), e.main_sha());
    assert!(all(&e.statuses(&ids, NOW + 2), "pending"));
}

#[test]
#[ignore = "RED(orch-sm): SM2e `drain` subcommand missing; unreadable state must fail closed (exit 2, no push)"]
fn sm2e_unreadable_state_fail_closed() {
    let e = Env::new();
    e.commit_ahead();
    let _ids = e.three_push_requests();
    let before = e.push_count();
    let file = e.sb.home.join("blocker");
    std::fs::write(&file, "x").unwrap();
    let bad = file.join("sub");
    let cwd = e.sb.repo.to_str().unwrap();
    let o = e.sb.run_with(
        &["drain", "--session", "A", "--cwd", cwd],
        &(NOW + 1).to_string(),
        &[("SESSION_MASTER_HOME", bad.to_str().unwrap())],
        None,
    );
    assert_eq!(o.code, 2, "stdout {} stderr {}", o.stdout, o.stderr);
    assert!(
        !o.stderr.contains("usage"),
        "must be a state failure, not a usage error: {}",
        o.stderr
    );
    assert_eq!(e.push_count(), before, "no push");
    assert_ne!(e.origin_sha(), e.main_sha());
}

// ---------------------------------------------------------------- SM3

#[test]
#[ignore = "RED(orch-sm): SM3 hooks.json must register the drain hook under Stop and/or PostToolUse"]
fn sm3_hooks_json_registers_drain() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut found = false;
    for ev in ["Stop", "PostToolUse"] {
        for entry in v["hooks"][ev].as_array().cloned().unwrap_or_default() {
            for h in entry["hooks"].as_array().cloned().unwrap_or_default() {
                let c = h["command"].as_str().unwrap_or("");
                if c.ends_with("session-master hook drain") {
                    found = true;
                }
            }
        }
    }
    assert!(
        found,
        "no `session-master hook drain` command under Stop/PostToolUse"
    );
}

#[test]
#[ignore = "RED(orch-sm): SM3 `hook drain` missing; as master with pending requests it must drain (one push)"]
fn sm3_hook_as_master_drains() {
    let e = Env::new();
    e.commit_ahead();
    let ids = e.three_push_requests();
    let before = e.push_count();
    let o = e.hook_drain("A", NOW + 1);
    assert_eq!(o.code, 0, "stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(e.push_count() - before, 1, "exactly one push");
    assert_eq!(e.origin_sha(), e.main_sha());
    assert!(all(&e.statuses(&ids, NOW + 2), "done"));
}

#[test]
#[ignore = "RED(orch-sm): SM3 `hook drain` missing; as member it must exit 0 and do nothing"]
fn sm3_hook_as_member_does_nothing() {
    let e = Env::new();
    e.commit_ahead();
    let ids = e.three_push_requests();
    let before = e.push_count();
    let o = e.hook_drain("B", NOW + 1);
    assert_eq!(o.code, 0, "stderr {} stdout {}", o.stderr, o.stdout);
    assert!(
        !o.stderr.contains("hook の種類") && !o.stderr.contains("不明"),
        "hook kind must be known: {}",
        o.stderr
    );
    assert_eq!(e.push_count(), before, "no push by member");
    assert_ne!(e.origin_sha(), e.main_sha());
    assert!(all(&e.statuses(&ids, NOW + 2), "pending"));
}

// ---------------------------------------------------------------- SM4

fn rollout_script(e: &Env) -> (PathBuf, PathBuf) {
    let root = e.sb.tmp.path().canonicalize().unwrap();
    let script = root.join("fake-rollout.sh");
    let log = root.join("rollouts.log");
    std::fs::write(&script, format!("#!/bin/sh\necho run >> {}\n", log.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

fn drain_with_rollout(e: &Env, who: &str, script: &Path, now: i64) -> Out {
    let cwd = e.sb.repo.to_str().unwrap();
    e.sb.run_with(
        &["drain", "--session", who, "--cwd", cwd],
        &now.to_string(),
        &[("SESSION_MASTER_ROLLOUT_CMD", script.to_str().unwrap())],
        None,
    )
}

fn runs(log: &Path) -> usize {
    std::fs::read_to_string(log)
        .map(|s| s.lines().count())
        .unwrap_or(0)
}

#[test]
#[ignore = "RED(orch-sm): SM4 `drain` missing; 3 pending rollout requests must run the rollout command exactly once"]
fn sm4_three_rollouts_run_once() {
    let e = Env::new();
    let (script, log) = rollout_script(&e);
    let ids = vec![
        e.request("B", "rollout", "scripts/rollout-plugins.sh"),
        e.request("B", "rollout", "scripts/rollout-plugins.sh --all"),
        e.request("B", "rollout", "bash scripts/rollout-plugins.sh"),
    ];
    let o = drain_with_rollout(&e, "A", &script, NOW + 1);
    assert_eq!(o.code, 0, "stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(runs(&log), 1, "rollout command runs once");
    assert!(all(&e.statuses(&ids, NOW + 2), "done"));
}

#[test]
#[ignore = "RED(orch-sm): SM4 `drain` missing; member drain must not run the rollout command"]
fn sm4_member_never_rolls_out() {
    let e = Env::new();
    let (script, log) = rollout_script(&e);
    let ids = vec![e.request("B", "rollout", "scripts/rollout-plugins.sh")];
    let o = drain_with_rollout(&e, "B", &script, NOW + 1);
    assert_eq!(o.code, 1, "member drain must exit 1: {}", o.stderr);
    assert!(!o.stderr.contains("usage"), "role refusal expected: {}", o.stderr);
    assert_eq!(runs(&log), 0, "rollout must not run for a member");
    assert!(all(&e.statuses(&ids, NOW + 2), "pending"));
}

// ---------------------------------------------------------------- SM5

#[test]
#[ignore = "RED(orch-sm): SM5 `drain` missing; after master heartbeat expiry the promoted oldest live member drains the old master's queue"]
fn sm5_failover_promoted_member_drains() {
    let e = Env::new();
    e.commit_ahead();
    // The old master A queued these (its own requests, left pending).
    let ids = vec![
        e.request("A", "push", "git push origin main"),
        e.request("A", "push", "git push origin HEAD:main"),
    ];
    // B keeps heartbeating; A goes silent past the 60s TTL.
    assert_eq!(e.sb.register("B", T0 + 90).code, 0);
    let later = T0 + 100;
    let before = e.push_count();
    let o = e.sb.sm(&["drain"], "B", later);
    assert_eq!(o.code, 0, "promoted B must drain: {} {}", o.stderr, o.stdout);
    let st = e.sb.status("B", later + 1);
    assert_eq!(st["master"]["session"], "B", "B must be master: {st}");
    assert_eq!(e.push_count() - before, 1, "exactly one push");
    assert_eq!(e.origin_sha(), e.main_sha());
    assert!(all(&e.statuses(&ids, later + 1), "done"));
}

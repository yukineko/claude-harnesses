#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (orch-sm-slowpush, 2026-12-12): `hook drain` must not push synchronously.
//! Test author != implementer.
//!
//! Defect: this repo's real pre-push hook takes ~225s (observed 2026-12-12),
//! but `hook drain` pushes synchronously under a 40s cap (hook timeout 60s), so
//! every auto-drain push is killed and never lands. Existing drain tests use
//! repos without a pre-push hook and missed it.
//!
//! # Contract fixed by these tests
//!
//! Env `SESSION_MASTER_PUSH_BUDGET_MS` (test override; integer milliseconds) is
//! the hook's wall-clock budget: `session-master hook drain` as master must
//! return within that budget (plus process overhead), never waiting on the
//! push. The push itself runs in a DETACHED background process (own process
//! group, no inherited stdio, like the rollout) which:
//!   * is serialised by `drain.lock` (a second drain while it runs starts no
//!     second push);
//!   * completes the pending push requests (`done`) only AFTER the push
//!     actually landed (origin/main == main);
//!   * on push failure (pre-push exits non-zero) leaves the requests `pending`
//!     (not completed) with the failure recorded in the item's `result`.
mod support;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use support::*;

const NOW: i64 = T0 + 5;
const RED: &str = "RED(orch-sm-slowpush)";
/// Hook budget given to the binary in these tests.
const BUDGET_MS: &str = "1500";
/// The pre-push hook runs far longer than the budget.
const SLOW_SECS: u64 = 5;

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
    started: PathBuf,
    finished: PathBuf,
}

impl Env {
    /// `pre_push_exit`: exit status of the slow pre-push hook.
    fn new(pre_push_exit: i32) -> Env {
        let sb = Sandbox::new();
        sb.master_and_member();
        let root = sb.tmp.path().canonicalize().unwrap();
        let origin = root.join("origin.git");
        git(
            &root,
            &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
        );
        std::fs::write(sb.repo.join("file.txt"), "base\n").unwrap();
        git(&sb.repo, &["add", "file.txt"]);
        git(&sb.repo, &["commit", "-m", "base"]);
        git(
            &sb.repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(&sb.repo, &["push", "-u", "origin", "main"]);
        // Slow pre-push installed AFTER the initial sync push.
        let started = root.join("prepush.started");
        let finished = root.join("prepush.finished");
        let hook = sb.repo.join(".git").join("hooks").join("pre-push");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\necho s >> {}\nsleep {}\necho f >> {}\nexit {}\n",
                started.display(),
                SLOW_SECS,
                finished.display(),
                pre_push_exit
            ),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            sb,
            origin,
            started,
            finished,
        }
    }

    fn commit_ahead(&self) {
        git(&self.sb.repo, &["commit", "--allow-empty", "-m", "ahead"]);
    }

    fn main_sha(&self) -> String {
        git(&self.sb.repo, &["rev-parse", "main"])
    }

    fn origin_sha(&self) -> String {
        git(&self.origin, &["rev-parse", "main"])
    }

    fn lines(p: &Path) -> usize {
        std::fs::read_to_string(p)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    fn request(&self, kind: &str, cmd: &str) -> String {
        let o = self
            .sb
            .sm(&["request", "--kind", kind, "--command", cmd], "B", NOW);
        assert_eq!(o.code, 0, "request failed: {}", o.stderr);
        o.json()["id"].as_str().unwrap().to_string()
    }

    fn items(&self, ids: &[String]) -> Vec<Value> {
        let st = self.sb.status("A", NOW + 1);
        ids.iter()
            .map(|id| {
                st["queue"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["id"] == id.as_str())
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect()
    }

    fn statuses(&self, ids: &[String]) -> Vec<String> {
        self.items(ids)
            .iter()
            .map(|i| i["status"].as_str().unwrap_or("missing").to_string())
            .collect()
    }

    /// `hook drain` as master A with the test push budget; returns (out, elapsed).
    fn hook_drain(&self) -> (Out, Duration) {
        let payload = json!({
            "session_id": "A",
            "cwd": self.sb.repo.to_str().unwrap(),
            "hook_event_name": "Stop",
        });
        let t = Instant::now();
        let o = self.sb.run_with(
            &["hook", "drain"],
            &NOW.to_string(),
            &[("SESSION_MASTER_PUSH_BUDGET_MS", BUDGET_MS)],
            Some(&payload.to_string()),
        );
        (o, t.elapsed())
    }
}

fn wait_until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if f() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn setup_ok() -> (Env, Vec<String>) {
    let e = Env::new(0);
    e.commit_ahead();
    let ids = vec![
        e.request("push", "git push origin main"),
        e.request("push", "git push"),
    ];
    (e, ids)
}

#[test]
#[ignore = "RED(orch-sm-slowpush): hook drain blocks on a slow pre-push instead of detaching the push"]
fn sp_a_hook_returns_within_budget() {
    let (e, ids) = setup_ok();
    let (o, el) = e.hook_drain();
    assert_eq!(o.code, 0, "{RED} hook exit: {} {}", o.stderr, o.stdout);
    assert!(
        el < Duration::from_millis(3000),
        "{RED} hook drain took {el:?}; must return within the push budget \
         ({BUDGET_MS}ms), the pre-push takes {SLOW_SECS}s"
    );
    // Do not leave the background push racing the temp dir teardown.
    wait_until(Duration::from_secs(20), || {
        e.origin_sha() == e.main_sha() && Env::lines(&e.finished) >= 1
    });
    let _ = ids;
}

#[test]
#[ignore = "RED(orch-sm-slowpush): the push never lands when the hook cannot wait for it"]
fn sp_b_push_lands_in_background() {
    let (e, _ids) = setup_ok();
    let (_o, el) = e.hook_drain();
    assert!(
        el < Duration::from_millis(3000),
        "{RED} hook drain took {el:?}; the push must land AFTER the hook returned in budget"
    );
    let landed = wait_until(Duration::from_secs(30), || e.origin_sha() == e.main_sha());
    assert!(
        landed,
        "{RED} origin/main never reached main within 30s: origin={} main={}",
        e.origin_sha(),
        e.main_sha()
    );
}

#[test]
#[ignore = "RED(orch-sm-slowpush): completion must follow the landed push"]
fn sp_c_completed_only_after_push_landed() {
    let (e, ids) = setup_ok();
    let (_o, el) = e.hook_drain();
    assert!(
        el < Duration::from_millis(3000),
        "{RED} hook drain took {el:?}; must return within budget"
    );
    // Immediately after the hook returned the push (5s) cannot have landed.
    let st0 = e.statuses(&ids);
    let landed0 = e.origin_sha() == e.main_sha();
    assert!(
        landed0 || st0.iter().all(|s| s == "pending"),
        "{RED} requests {st0:?} completed before push landed (hook took {el:?})"
    );
    let mut done = false;
    let ok = wait_until(Duration::from_secs(30), || {
        let st = e.statuses(&ids);
        let landed = e.origin_sha() == e.main_sha();
        if st.iter().all(|s| s == "done") {
            assert!(landed, "{RED} done before origin == main");
            done = true;
        }
        done
    });
    assert!(ok, "{RED} requests never completed: {:?}", e.statuses(&ids));
    assert_eq!(e.origin_sha(), e.main_sha());
}

#[test]
#[ignore = "RED(orch-sm-slowpush): drain.lock must serialise the background push"]
fn sp_d_second_drain_starts_no_second_push() {
    let (e, ids) = setup_ok();
    let (_o, _el) = e.hook_drain();
    let running = wait_until(Duration::from_secs(10), || Env::lines(&e.started) >= 1);
    assert!(running, "{RED} background push (pre-push) never started");
    assert_ne!(e.origin_sha(), e.main_sha(), "push must still be running");
    let (o2, _) = e.hook_drain();
    assert_eq!(
        o2.code, 0,
        "{RED} second drain: {} {}",
        o2.stderr, o2.stdout
    );
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(
        Env::lines(&e.started),
        1,
        "{RED} a second push started while the first held drain.lock"
    );
    let landed = wait_until(Duration::from_secs(30), || e.origin_sha() == e.main_sha());
    assert!(landed, "{RED} first push never landed");
    assert_eq!(Env::lines(&e.started), 1, "{RED} exactly one push overall");
    let _ = ids;
}

#[test]
#[ignore = "RED(orch-sm-slowpush): failed background push must leave requests pending with the failure recorded"]
fn sp_e_failed_push_stays_pending_with_failure_recorded() {
    let e = Env::new(1);
    e.commit_ahead();
    let ids = vec![
        e.request("push", "git push origin main"),
        e.request("push", "git push"),
    ];
    let (_o, el) = e.hook_drain();
    assert!(
        el < Duration::from_millis(3000),
        "{RED} hook drain took {el:?}; must not wait for the push"
    );
    let ran = wait_until(Duration::from_secs(30), || Env::lines(&e.finished) >= 1);
    assert!(ran, "{RED} pre-push never ran/finished");
    // Let the background process record the outcome.
    std::thread::sleep(Duration::from_secs(2));
    assert_ne!(e.origin_sha(), e.main_sha(), "push must have been rejected");
    let items = e.items(&ids);
    for i in &items {
        assert_eq!(
            i["status"], "pending",
            "{RED} failed push must not complete the request: {i}"
        );
        let rec = i["result"].as_str().unwrap_or("");
        let note = i["note"].as_str().unwrap_or("");
        assert!(
            !rec.is_empty() || !note.is_empty(),
            "{RED} failure must be recorded on the item (result/note): {i}"
        );
    }
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (orch-sm-backoff, 2026-12-12): a failed background push must back off.
//! Test author != implementer.
//!
//! Defect: when the detached `drain --push-only` fails (pre-push exits
//! non-zero) the requests stay `pending`, and EVERY later master `hook drain`
//! (PostToolUse(Bash) + Stop) spawns a new push. With a ~225s pre-push that
//! re-runs the check after every Bash call.
//!
//! # Contract fixed by these tests (contract items in brackets)
//! * [1] after a failed push, `hook drain` must not spawn another push while
//!   main's HEAD is unchanged AND < retry window has passed (clock =
//!   SESSION_MASTER_NOW). The reply's push fragment carries `"backoff"` (a
//!   reason string); pending items keep their failure `result`.
//! * [2] retry as soon as HEAD changed OR the window elapsed.
//! * [3] window = env SESSION_MASTER_PUSH_RETRY_SECS, default 1800, clamped
//!   to [60, 86400]; unparsable -> default.
//! * [4] explicit CLI `drain` is not subject to backoff.
//! * [5] a successful push clears the backoff record.
//! * [7] a failing `git rev-parse` in the push phase leaves the items pending
//!   with a `result` and counts as a failure for backoff.
//!
//! NOT covered black-box: [6] (corrupt backoff record: its file path/format
//! is an implementation choice) and [8] (budget clamp at 50s: would need a
//! >50s test).
mod support;
use serde_json::{json, Value};
use std::cell::Cell;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use support::*;

const NOW: i64 = T0 + 5;
const RED: &str = "RED(orch-sm-backoff)";
const BUDGET_MS: &str = "1500";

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
    counter: PathBuf,
    ok_flag: PathBuf,
    base: String,
    clock: Cell<i64>,
}

impl Env {
    /// Pre-push hook: appends a line to the counter file, then exits 0 iff the
    /// `ok` flag file exists, else 1.
    fn new() -> Env {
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
        let base = git(&sb.repo, &["rev-parse", "main"]);
        let counter = root.join("prepush.counter");
        let ok_flag = root.join("prepush.ok");
        let hook = sb.repo.join(".git").join("hooks").join("pre-push");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\necho x >> {}\n[ -e {} ] && exit 0\nexit 1\n",
                counter.display(),
                ok_flag.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            sb,
            origin,
            counter,
            ok_flag,
            base,
            clock: Cell::new(NOW),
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
    fn pushes(&self) -> usize {
        std::fs::read_to_string(&self.counter)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    fn request(&self) -> String {
        let o = self.sb.sm(
            &[
                "request",
                "--kind",
                "push",
                "--command",
                "git push origin main",
            ],
            "B",
            NOW,
        );
        assert_eq!(o.code, 0, "request failed: {}", o.stderr);
        o.json()["id"].as_str().unwrap().to_string()
    }

    fn item(&self, id: &str) -> Value {
        let st = self.sb.status("A", self.clock.get());
        st["queue"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// Re-register A (master) and B at `now` (TTL is 60s in the sandbox).
    fn at(&self, now: i64) {
        self.clock.set(now);
        assert_eq!(self.sb.register("A", now).code, 0);
        assert_eq!(self.sb.register("B", now).code, 0);
    }

    /// `hook drain` as master A at `now` with extra env; returns the parsed
    /// `{"push":..,"rollout":..}` object from the systemMessage (Null if none).
    fn hook_drain(&self, now: i64, extra: &[(&str, &str)]) -> Value {
        self.at(now);
        let payload = json!({
            "session_id": "A",
            "cwd": self.sb.repo.to_str().unwrap(),
            "hook_event_name": "Stop",
        });
        let mut env: Vec<(&str, &str)> = vec![("SESSION_MASTER_PUSH_BUDGET_MS", BUDGET_MS)];
        env.extend_from_slice(extra);
        let o = self.sb.run_with(
            &["hook", "drain"],
            &now.to_string(),
            &env,
            Some(&payload.to_string()),
        );
        assert_eq!(o.code, 0, "hook drain: {} {}", o.stderr, o.stdout);
        let Ok(v) = serde_json::from_str::<Value>(o.stdout.trim()) else {
            return Value::Null;
        };
        let msg = v["systemMessage"].as_str().unwrap_or("");
        let body = msg.split_once("session-master drain: ").map_or("", |x| x.1);
        serde_json::from_str(body).unwrap_or(Value::Null)
    }

    /// Establish the baseline: one commit ahead, one pending push request, the
    /// first hook drain at NOW fails in the background (counter == 1, item
    /// result recorded). Returns the request id.
    fn first_failure(&self) -> String {
        self.commit_ahead();
        let id = self.request();
        self.hook_drain(NOW, &[]);
        self.settle_first_failure(&id);
        id
    }

    fn settle_first_failure(&self, id: &str) {
        let ran = wait_until(Duration::from_secs(30), || self.pushes() >= 1);
        assert!(
            ran,
            "control: pre-push never ran (counter hook not invoked)"
        );
        let rec = wait_until(Duration::from_secs(30), || {
            self.item(id)["result"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        });
        assert!(rec, "control: failure never recorded on the item");
        // The backoff record is written by the same child; give it a moment.
        std::thread::sleep(Duration::from_millis(700));
    }

    /// Assert that a drain reply backed off and that no new push started.
    fn assert_backed_off(&self, reply: &Value, before: usize, what: &str) {
        let b = &reply["push"]["backoff"];
        assert!(
            b.as_str().is_some_and(|s| !s.is_empty()),
            "{RED} {what}: reply must carry push.backoff reason: {reply}"
        );
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(
            self.pushes(),
            before,
            "{RED} {what}: a new push was spawned during backoff"
        );
    }

    /// Assert a new push started (counter grows past `before`).
    fn assert_retried(&self, before: usize, what: &str) {
        let ok = wait_until(Duration::from_secs(20), || self.pushes() > before);
        assert!(
            ok,
            "{RED} {what}: expected a retry push, counter stayed {before}"
        );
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

/// Control (passes on current code): the counter hook runs on the first
/// failing background push, items stay pending with a recorded failure.
#[test]
fn pb_control_first_failing_push_runs_hook_and_records_failure() {
    let e = Env::new();
    let id = e.first_failure();
    assert_eq!(
        e.pushes(),
        1,
        "exactly one pre-push run for the first drain"
    );
    assert_ne!(e.origin_sha(), e.main_sha(), "push must have been rejected");
    let it = e.item(&id);
    assert_eq!(it["status"], "pending", "{it}");
    assert!(!it["result"].as_str().unwrap_or("").is_empty(), "{it}");
}

/// [1] same HEAD, inside the window: no new push, reply says backoff, failure kept.
#[test]
fn pb_1_same_head_within_window_backs_off() {
    let e = Env::new();
    let id = e.first_failure();
    let before_result = e.item(&id)["result"].clone();
    let r = e.hook_drain(NOW + 10, &[]);
    e.assert_backed_off(&r, 1, "same head, +10s");
    let it = e.item(&id);
    assert_eq!(it["status"], "pending", "{it}");
    assert_eq!(
        it["result"], before_result,
        "{RED} failure record must be kept"
    );
}

/// [2a] a new commit on main retries immediately even inside the window.
#[test]
fn pb_2a_new_commit_retries_within_window() {
    let e = Env::new();
    let _id = e.first_failure();
    e.commit_ahead();
    e.hook_drain(NOW + 10, &[]);
    e.assert_retried(1, "new commit");
}

/// [2b]+[3] default window 1800s: still backed off at +1799, retries at +1801.
/// (Fails today at the first step: no backoff at all.)
#[test]
fn pb_2b_3_default_window_1800_elapses() {
    let e = Env::new();
    let _id = e.first_failure();
    let r = e.hook_drain(NOW + 1799, &[]);
    e.assert_backed_off(&r, 1, "default window, +1799s");
    e.hook_drain(NOW + 1801, &[]);
    e.assert_retried(1, "default window, +1801s");
}

/// [3] RETRY_SECS=1 is clamped up to 60: +30s backs off, +61s retries.
#[test]
fn pb_3_floor_clamp_to_60() {
    let e = Env::new();
    let _id = e.first_failure();
    let env = [("SESSION_MASTER_PUSH_RETRY_SECS", "1")];
    let r = e.hook_drain(NOW + 30, &env);
    e.assert_backed_off(&r, 1, "RETRY_SECS=1 -> 60, +30s");
    e.hook_drain(NOW + 61, &env);
    e.assert_retried(1, "RETRY_SECS=1 -> 60, +61s");
}

/// [3] an in-range override is honoured: 100s -> +99 backs off, +101 retries.
#[test]
fn pb_3_override_in_range() {
    let e = Env::new();
    let _id = e.first_failure();
    let env = [("SESSION_MASTER_PUSH_RETRY_SECS", "100")];
    let r = e.hook_drain(NOW + 99, &env);
    e.assert_backed_off(&r, 1, "RETRY_SECS=100, +99s");
    e.hook_drain(NOW + 101, &env);
    e.assert_retried(1, "RETRY_SECS=100, +101s");
}

/// [3] unparsable -> default 1800.
#[test]
fn pb_3_unparsable_uses_default() {
    let e = Env::new();
    let _id = e.first_failure();
    let env = [("SESSION_MASTER_PUSH_RETRY_SECS", "abc")];
    let r = e.hook_drain(NOW + 1000, &env);
    e.assert_backed_off(&r, 1, "unparsable, +1000s");
    e.hook_drain(NOW + 1801, &env);
    e.assert_retried(1, "unparsable, +1801s");
}

/// [3] upper clamp 86400: a huge value does not back off beyond a day.
#[test]
fn pb_3_ceiling_clamp_to_86400() {
    let e = Env::new();
    let _id = e.first_failure();
    let env = [("SESSION_MASTER_PUSH_RETRY_SECS", "999999999")];
    let r = e.hook_drain(NOW + 80_000, &env);
    e.assert_backed_off(&r, 1, "huge window, +80000s");
    e.hook_drain(NOW + 86_401, &env);
    e.assert_retried(1, "huge window, +86401s");
}

/// [4] explicit CLI `drain` ignores the backoff and pushes (synchronously).
#[test]
fn pb_4_cli_drain_not_subject_to_backoff() {
    let e = Env::new();
    let _id = e.first_failure();
    // Establish that backoff is active for the hook path first, so the CLI
    // assertion below is not vacuous.
    let r = e.hook_drain(NOW + 10, &[]);
    e.assert_backed_off(&r, 1, "hook path before CLI drain");
    e.at(NOW + 11);
    let o = e.sb.sm(&["drain"], "A", NOW + 11);
    assert_eq!(
        e.pushes(),
        2,
        "{RED} CLI drain must push: {} {}",
        o.stdout,
        o.stderr
    );
}

/// [5] a successful push clears the backoff: after rewinding origin to the
/// base, the SAME head failing again is retried inside the window.
#[test]
fn pb_5_success_clears_backoff() {
    let e = Env::new();
    let _id = e.first_failure();
    // Succeed via explicit CLI drain.
    std::fs::write(&e.ok_flag, "1").unwrap();
    e.at(NOW + 10);
    let o = e.sb.sm(&["drain"], "A", NOW + 10);
    assert_eq!(
        e.pushes(),
        2,
        "control: CLI drain pushes: {} {}",
        o.stdout,
        o.stderr
    );
    assert_eq!(e.origin_sha(), e.main_sha(), "control: push landed");
    // Rewind origin and the tracking ref so the same HEAD is ahead again.
    git(&e.origin, &["update-ref", "refs/heads/main", &e.base]);
    git(
        &e.sb.repo,
        &["update-ref", "refs/remotes/origin/main", &e.base],
    );
    std::fs::remove_file(&e.ok_flag).unwrap();
    let _id2 = e.request();
    e.hook_drain(NOW + 20, &[]);
    e.assert_retried(2, "same head after a successful push (backoff cleared)");
}

/// [7] `git rev-parse origin/<branch>` failing: items stay pending with a
/// recorded `result`, and that counts as a failure for backoff.
#[test]
fn pb_7_rev_parse_failure_recorded_and_backs_off() {
    let e = Env::new();
    e.commit_ahead();
    git(
        &e.sb.repo,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let id = e.request();
    e.hook_drain(NOW, &[]);
    let rec = wait_until(Duration::from_secs(15), || {
        e.item(&id)["result"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    });
    let it = e.item(&id);
    assert!(
        rec,
        "{RED} rev-parse failure not recorded on the item: {it}"
    );
    assert_eq!(it["status"], "pending", "{it}");
    std::thread::sleep(Duration::from_millis(700));
    let r = e.hook_drain(NOW + 10, &[]);
    e.assert_backed_off(&r, 0, "rev-parse failure counts for backoff");
}

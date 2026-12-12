#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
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

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()? {
        let p = e.ok()?.path();
        if p.is_dir() {
            if let Some(f) = find_file(&p, name) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n == name) {
            return Some(p);
        }
    }
    None
}

/// p2 #7: drain decides "nothing to push" from the LOCAL tracking ref
/// `origin/<branch>` without asking the remote. When the remote was rewound
/// behind a stale-but-equal tracking ref, the request is completed "ok:
/// nothing to push (main == origin/main)" while origin does NOT have main.
#[test]
#[ignore = "RED(4e484aa6): drain trusts a stale origin tracking ref"]
fn p2_7_stale_tracking_ref_completes_request_without_pushing() {
    let e = Env::new();
    e.commit_ahead();
    std::fs::write(&e.ok_flag, "1").unwrap();
    let _id = e.request();
    e.at(NOW + 10);
    let o = e.sb.sm(&["drain"], "A", NOW + 10);
    assert_eq!(
        e.origin_sha(),
        e.main_sha(),
        "control: first push landed: {} {}",
        o.stdout,
        o.stderr
    );
    // The remote moves behind us; the local tracking ref is NOT refreshed.
    git(&e.origin, &["update-ref", "refs/heads/main", &e.base]);
    let id2 = e.request();
    e.at(NOW + 20);
    let o = e.sb.sm(&["drain"], "A", NOW + 20);
    let it = e.item(&id2);
    assert_eq!(
        e.origin_sha(),
        e.main_sha(),
        "origin lacks main but drain judged 'nothing to push' from a stale origin/main: {} {} item={it}",
        o.stdout,
        o.stderr
    );
}

/// p2 #8: the detached child's `write_backoff` failure is lost. The pre-push
/// hook (running inside the child's `git push`) plants a DIRECTORY at the
/// child's backoff tmp path (`push-backoff.tmp<childpid>`), so `fs::write`
/// fails after the failure was already recorded on the item. No backoff record
/// exists, so the next hook drain spawns another push (the original defect).
#[test]
#[ignore = "RED(91408b14): write_backoff failure reopens the retry loop"]
fn p2_8_write_backoff_failure_must_not_reopen_the_retry_loop() {
    let e = Env::new();
    let state = find_file(&e.sb.home, "state.json").expect("group state.json");
    let dir = state.parent().unwrap().to_path_buf();
    let hook = e.sb.repo.join(".git").join("hooks").join("pre-push");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho x >> {c}\nchild=$(ps -o ppid= -p $PPID | tr -d ' ')\nmkdir -p {d}/push-backoff.tmp$child\nexit 1\n",
            c = e.counter.display(),
            d = dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.commit_ahead();
    let id = e.request();
    e.hook_drain(NOW, &[]);
    e.settle_first_failure(&id);
    let r = e.hook_drain(NOW + 10, &[]);
    e.assert_backed_off(&r, 1, "write_backoff failed in the child");
}

/// p2 #9: success path runs `clear_backoff(..)?` BEFORE `complete(..)`. A
/// delete failure aborts with Err after the push landed, so the items stay
/// `pending` (still showing the old failure) although origin has the commit.
#[test]
#[ignore = "RED(9691aca5): clear_backoff failure leaves a landed push pending"]
fn p2_9_clear_backoff_failure_must_not_leave_a_landed_push_pending() {
    let e = Env::new();
    let id = e.first_failure();
    let rec = find_file(&e.sb.home, "push-backoff.json").expect("backoff record exists");
    std::fs::remove_file(&rec).unwrap();
    std::fs::create_dir_all(rec.join("keep")).unwrap(); // remove_file(dir) -> Err
    std::fs::write(&e.ok_flag, "1").unwrap();
    e.at(NOW + 10);
    let o = e.sb.sm(&["drain"], "A", NOW + 10);
    assert_eq!(
        e.origin_sha(),
        e.main_sha(),
        "control: the push landed: {} {}",
        o.stdout,
        o.stderr
    );
    let it = e.item(&id);
    assert_eq!(
        it["status"], "done",
        "push landed but the request is not completed (clear_backoff? ran first): {} {} item={it}",
        o.stdout, o.stderr
    );
}

/// p2 #10: `tree_state` errors (here `git status` on a corrupt index) are
/// returned with `?` from push_phase: no `result` recorded on the items and no
/// backoff, unlike the rev-parse failures ([7] in the backoff suite).
#[test]
#[ignore = "RED(39c13263): tree_state error not recorded on the item"]
fn p2_10_tree_state_error_is_recorded_on_the_item() {
    let e = Env::new();
    e.commit_ahead();
    std::fs::write(e.sb.repo.join(".git").join("index"), "garbage").unwrap();
    let id = e.request();
    e.hook_drain(NOW, &[]);
    let rec = wait_until(Duration::from_secs(15), || {
        e.item(&id)["result"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    });
    let it = e.item(&id);
    assert!(rec, "tree_state failure not recorded on the item: {it}");
    assert_eq!(it["status"], "pending", "{it}");
}

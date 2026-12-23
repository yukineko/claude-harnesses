#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 8816fb1c (un-ignored copy of the F-rolloutlock RED, plus plain
//! `next` controls). F-rolloutlock: while A's background rollout is running (holding
//! `rollout.lock`), a takeover must not let the new master be handed the same
//! item. Either refusing the takeover or withholding the item satisfies this.
//!
//! DOES NOT PROVE: that B really would execute what `next` returns (that is
//! the master skill's procedure), nor anything about pushes.
mod support;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use support::*;

const NOW: i64 = T0 + 5;
const REASON: &str = "user asked: background master cannot be opened";

/// A's `drain --rollout-only` with a fake script that logs `start` and then
/// blocks until the `go` file appears.
struct Running {
    sb: Sandbox,
    log: PathBuf,
    go: PathBuf,
    script: PathBuf,
    id: String,
    child: Option<Child>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Release the script first so it does not outlive the test.
        let _ = std::fs::write(&self.go, "");
        if let Some(c) = self.child.as_mut() {
            let _ = c.wait();
        }
    }
}

fn starts(log: &Path) -> usize {
    std::fs::read_to_string(log).map_or(0, |s| s.lines().count())
}

impl Running {
    fn start() -> Running {
        let sb = Sandbox::new();
        sb.master_and_member();
        let root = sb.tmp.path().canonicalize().unwrap();
        let (log, go, script) = (
            root.join("rollout.log"),
            root.join("go"),
            root.join("fake-rollout.sh"),
        );
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho start >> {}\ni=0\nwhile [ ! -e {} ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done\n",
                log.display(),
                go.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let o = sb.sm(
            &[
                "request",
                "--kind",
                "rollout",
                "--command",
                "scripts/rollout-plugins.sh",
            ],
            "A",
            NOW,
        );
        assert_eq!(o.code, 0, "request failed: {}", o.stderr);
        let id = o.json()["id"].as_str().unwrap().to_string();
        let mut r = Running {
            sb,
            log,
            go,
            script,
            id,
            child: None,
        };
        r.child = Some(r.drain_cmd("A").spawn().expect("spawn drain"));
        let end = Instant::now() + Duration::from_secs(20);
        while starts(&r.log) == 0 {
            assert!(Instant::now() < end, "fixture: rollout never started");
            std::thread::sleep(Duration::from_millis(10));
        }
        r
    }

    fn drain_cmd(&self, session: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_session-master"));
        c.args(["drain", "--rollout-only", "--session", session, "--cwd"])
            .arg(&self.sb.repo)
            .current_dir(&self.sb.repo)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &self.sb.home)
            .env("SESSION_MASTER_HOME", self.sb.home.join("sm"))
            .env("SESSION_MASTER_NOW", NOW.to_string())
            .env("SESSION_MASTER_TTL_SECS", "60")
            .env("SESSION_MASTER_OWNER_PID", "0")
            .env("SESSION_MASTER_ROLLOUT_CMD", &self.script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    fn takeover_by_b(&self) -> Out {
        self.sb.sm(&["takeover", "--reason", REASON], "B", NOW)
    }
}

#[test]
fn f_inflight_rollout_item_is_not_reissued_to_new_master_after_takeover() {
    let r = Running::start();
    let t = r.takeover_by_b();
    if t.code == 1 {
        // Refused: that closes the path.
        assert_eq!(r.sb.role("A", NOW + 1).code, 0);
        return;
    }
    assert_eq!(t.code, 0, "takeover: {} {}", t.stdout, t.stderr);
    let n = r.sb.sm(&["next"], "B", NOW + 1);
    assert_eq!(n.code, 0, "next: {} {}", n.stdout, n.stderr);
    assert_ne!(
        n.json()["item"]["id"],
        r.id.as_str(),
        "A's rollout of this item is still running, yet B was handed it: {}",
        n.stdout
    );
}

fn plain_in_flight() -> (Sandbox, String) {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.sm(
        &["request", "--kind", "push", "--command", "git push"],
        "A",
        NOW,
    );
    assert_eq!(o.code, 0, "request: {}", o.stderr);
    let id = o.json()["id"].as_str().unwrap().to_string();
    let n = sb.sm(&["next"], "A", NOW);
    assert_eq!(n.code, 0, "A next: {} {}", n.stdout, n.stderr);
    assert_eq!(n.json()["item"]["id"], id.as_str());
    (sb, id)
}

/// A claimed the item via `next` and has not completed it: B must not be
/// handed it (refusing the takeover also satisfies this).
#[test]
fn f_inflight_plain_next_item_not_reissued_after_takeover() {
    let (sb, id) = plain_in_flight();
    let t = sb.sm(&["takeover", "--reason", REASON], "B", NOW + 1);
    if t.code == 1 {
        return;
    }
    assert_eq!(t.code, 0, "takeover: {} {}", t.stdout, t.stderr);
    let n = sb.sm(&["next"], "B", NOW + 2);
    assert_ne!(
        n.json()["item"]["id"],
        id.as_str(),
        "in-flight item re-issued to B: {}",
        n.stdout
    );
}

/// Control: once A completes the item, B never gets it.
#[test]
fn f_inflight_control_completed_item_never_reaches_b() {
    let (sb, id) = plain_in_flight();
    let c = sb.sm(&["complete", &id, "--outcome", "ok"], "A", NOW + 1);
    assert_eq!(c.code, 0, "complete: {} {}", c.stdout, c.stderr);
    let t = sb.sm(&["takeover", "--reason", REASON], "B", NOW + 2);
    assert!(t.code == 0 || t.code == 1, "takeover: {} {}", t.stdout, t.stderr);
    let n = sb.sm(&["next"], "B", NOW + 3);
    assert_ne!(n.json()["item"]["id"], id.as_str(), "{}", n.stdout);
}

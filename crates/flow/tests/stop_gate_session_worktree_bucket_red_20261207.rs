//! RED: `flow stop-gate` treats a session as a /flow driver merely because a
//! record exists in the `session-worktrees` bucket of the driver registry.
//!
//! Mechanism (read from source, then pinned here by observation):
//! - `flow::probes::scan_registry` (crates/flow/src/probes.rs) collects
//!   `<drivers_root>/*/<fnv1a64(session)>.driver` from EVERY bucket.
//! - `scripts/session-worktree-init.py` writes
//!   `~/.backlog/drivers/session-worktrees/<slug>.driver` for every session
//!   (bucket name = `SESSION_WORKTREE_BUCKET` in crates/condukt/src/wt_reap.rs;
//!   it is a worktree-reap registration, unrelated to /flow).
//! - So a session that never started /flow is judged a driver, the gate probes
//!   `backlog driver status --project <session worktree>`, and once that
//!   worktree is deleted the probe fails with ENOENT and the gate blocks every
//!   stop. Observed 2026-12-07, verbatim: "cannot run .../backlog driver status
//!   --project /home/hiroyuki_nakayama/src/.harness-worktrees/session-a532292d:
//!   No such file or directory (os error 2)".
//!
//! Spec pinned: a record that exists ONLY in the `session-worktrees` bucket is
//! not a /flow driver registration; the gate must not block on it. The control
//! uses the identical record (same deleted project path) in the project-slug
//! bucket, which must still be treated as a driver (and, being undeterminable,
//! block) — so the RED cannot be satisfied by making the gate ignore all
//! records.
//!
//! The crate is binary-only (`flow::probes` is not importable), so the test
//! drives the `flow stop-gate` binary under a hermetic HOME with no `backlog`
//! on PATH or in the plugin cache.
//!
//! DOES NOT PROVE: that a real /flow driver with a live project still blocks
//! correctly (covered by tests/stop_gate.rs); that the fix is in the gate
//! rather than in session-worktree-init.py (either satisfies this test, and
//! the script itself is not exercised here); behaviour when both buckets hold a
//! record for one session; the real Claude Code hook environment.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const SESSION: &str = "sess-flow-session-worktree-bucket-20261207";
const WT_BUCKET: &str = "session-worktrees";

struct Fx {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    cwd: PathBuf,
    gone_project: String,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

impl Fx {
    fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let cwd = root.join("cwd");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        // A session worktree that has been deleted: the path does not exist.
        let gone_project = root.join("session-gone").to_string_lossy().into_owned();
        Fx {
            _tmp: tmp,
            home,
            cwd,
            gone_project,
        }
    }

    /// Write this session's driver record into `<drivers>/<bucket>/`.
    fn register(&self, bucket: &str) {
        let dir = self.home.join(".backlog").join("drivers").join(bucket);
        fs::create_dir_all(&dir).unwrap();
        let t = now();
        let rec = json!({
            "session_id": SESSION,
            "pid": std::process::id(),
            "project": self.gone_project,
            "registered_at": t,
            "heartbeat_at": t,
        });
        let slug = format!("{:016x}", harness_core::hash::fnv1a64(SESSION.as_bytes()));
        fs::write(dir.join(format!("{slug}.driver")), rec.to_string()).unwrap();
    }

    fn project_bucket(&self) -> String {
        format!(
            "{:016x}",
            harness_core::hash::fnv1a64(self.gone_project.as_bytes())
        )
    }

    fn run(&self) -> (Option<i32>, String, String) {
        let payload = json!({
            "session_id": SESSION,
            "cwd": self.cwd.to_string_lossy(),
            "stop_hook_active": false,
            "hook_event_name": "Stop",
        });
        let mut child = Command::new(env!("CARGO_BIN_EXE_flow"))
            .arg("stop-gate")
            .current_dir(&self.cwd)
            .env_clear()
            .env("HOME", &self.home)
            .env("HARNESS_SANDBOX_HOME", &self.home)
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("CLAUDE_CONFIG_DIR", self.home.join(".claude"))
            .env("CLAUDE_CODE_SESSION_ID", SESSION)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn flow stop-gate");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().expect("wait flow stop-gate");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

fn is_block(stdout: &str) -> bool {
    serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .and_then(|v| v.get("decision").and_then(Value::as_str).map(str::to_owned))
        .as_deref()
        == Some("block")
}

/// A record only in the `session-worktrees` bucket is not a /flow driver: the
/// gate must not block this session's stop.
///
/// Does not prove: that the gate decided "not a driver" by looking at the
/// bucket name (any non-block outcome passes); see the module comment.
#[test]
fn session_worktrees_bucket_record_is_not_a_flow_driver() {
    let fx = Fx::new();
    fx.register(WT_BUCKET);
    let (code, out, err) = fx.run();
    let dbg = format!("exit={code:?}\nstdout={out}\nstderr={err}");
    assert_eq!(code, Some(0), "hook mode must exit 0\n{dbg}");
    assert!(
        !is_block(&out),
        "a session-worktrees-only record must not make this a /flow driver; the gate blocked\n{dbg}"
    );
}

/// Control: the same record (same deleted project) in the project-slug bucket is
/// a genuine driver registration; liveness cannot be determined (no `backlog`
/// available) so the gate allows UNCHECKED naming the liveness probe (it used to
/// block; ruling 2026-12-08).
///
/// Does not prove: the content of the block reason beyond it being a block.
#[test]
fn control_project_bucket_record_is_still_a_driver() {
    let fx = Fx::new();
    fx.register(&fx.project_bucket());
    let (code, out, err) = fx.run();
    let dbg = format!("exit={code:?}\nstdout={out}\nstderr={err}");
    assert_eq!(code, Some(0), "hook mode must exit 0\n{dbg}");
    // Ruling 2026-12-08: undeterminable liveness allows (unchecked) instead of
    // blocking. The control still proves the record IS treated as a driver: the
    // gate probed driver liveness, which a non-driver never reaches.
    assert!(!is_block(&out), "undetermined must not block\n{dbg}");
    assert!(
        out.contains("driver liveness"),
        "a project-bucket record is a real driver registration; expected the liveness probe to be named\n{dbg}"
    );
}

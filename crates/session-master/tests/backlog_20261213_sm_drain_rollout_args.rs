#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 2026-12-13): the master drain ignores a queued rollout's
//! requested flags and always runs the bare default script, so while a gate
//! crate has drift the rollout can never succeed ("refusing to roll out gate
//! crate(s) without a canary"). Test author != implementer.
//!
//! Decided contract (AI-decided detail):
//!   * the drain honours `--plugin <name>` (repeatable), `--canary`, `--dry-run`;
//!   * no flags -> the default rollout plus `--canary` (`--no-canary` is never
//!     added automatically);
//!   * an unknown flag or a non-rollout command fails the item with a reason;
//!     the script is NOT run and there is no silent fallback to the default.
mod support;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use support::*;

const NOW: i64 = T0 + 5;

struct Env {
    sb: Sandbox,
    script: PathBuf,
    log: PathBuf,
}

impl Env {
    fn new() -> Env {
        let sb = Sandbox::new();
        sb.master_and_member();
        let root = sb.tmp.path().canonicalize().unwrap();
        let script = root.join("fake-rollout.sh");
        let log = root.join("argv.log");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho \"ARGV:$*\" >> {}\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env { sb, script, log }
    }

    fn request(&self, cmd: &str) -> String {
        let o = self.sb.sm(
            &["request", "--kind", "rollout", "--command", cmd],
            "B",
            NOW,
        );
        assert_eq!(o.code, 0, "request failed: {}", o.stderr);
        o.json()["id"].as_str().unwrap().to_string()
    }

    fn drain(&self) -> Out {
        let cwd = self.sb.repo.to_str().unwrap();
        self.sb.run_with(
            &["drain", "--session", "A", "--cwd", cwd],
            &(NOW + 1).to_string(),
            &[("SESSION_MASTER_ROLLOUT_CMD", self.script.to_str().unwrap())],
            None,
        )
    }

    fn status(&self, id: &str) -> String {
        let st = self.sb.status("A", NOW + 2);
        st["queue"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .map(|i| i["status"].as_str().unwrap().to_string())
            .unwrap_or_else(|| "missing".into())
    }

    fn argv_lines(&self) -> Vec<String> {
        read_lines(&self.log)
    }
}

fn read_lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

#[test]
fn rollout_args_requested_plugin_and_canary_reach_script_argv() {
    let e = Env::new();
    let id = e.request("scripts/rollout-plugins.sh --plugin session-master --canary");
    let o = e.drain();
    assert_eq!(o.code, 0, "stderr {} stdout {}", o.stderr, o.stdout);
    let lines = e.argv_lines();
    assert_eq!(lines.len(), 1, "script runs once: {lines:?}");
    assert!(
        lines[0].contains("--plugin session-master"),
        "requested --plugin must reach argv: {lines:?}"
    );
    assert!(
        lines[0].contains("--canary"),
        "requested --canary must reach argv: {lines:?}"
    );
    assert!(
        !lines[0].contains("--no-canary"),
        "--no-canary is never added: {lines:?}"
    );
    assert_eq!(e.status(&id), "done");
}

#[test]
fn rollout_args_no_flags_runs_with_canary() {
    let e = Env::new();
    let id = e.request("scripts/rollout-plugins.sh");
    let o = e.drain();
    assert_eq!(o.code, 0, "stderr {} stdout {}", o.stderr, o.stdout);
    let lines = e.argv_lines();
    assert_eq!(lines.len(), 1, "script runs once: {lines:?}");
    assert!(
        lines[0].contains("--canary"),
        "default rollout must add --canary: {lines:?}"
    );
    assert!(!lines[0].contains("--no-canary"), "{lines:?}");
    assert_eq!(e.status(&id), "done");
}

#[test]
fn rollout_args_unknown_flag_fails_item_and_script_not_run() {
    let e = Env::new();
    let id = e.request("scripts/rollout-plugins.sh --plugin session-master --bogus");
    let _ = e.drain();
    assert_eq!(
        e.argv_lines().len(),
        0,
        "script must not run for an unknown flag"
    );
    assert_eq!(e.status(&id), "failed", "item must fail, not fall back");
}

#[test]
fn rollout_args_non_rollout_command_fails_item_and_script_not_run() {
    let e = Env::new();
    let id = e.request("echo hello");
    let _ = e.drain();
    assert_eq!(
        e.argv_lines().len(),
        0,
        "script must not run for a non-rollout command"
    );
    assert_eq!(e.status(&id), "failed", "item must fail, not fall back");
}

/// Control: passes today and must keep passing. A plain rollout request still
/// runs the (overridden) script exactly once and completes the item.
#[test]
fn rollout_args_control_default_request_runs_once_and_completes() {
    let e = Env::new();
    let id = e.request("scripts/rollout-plugins.sh");
    let o = e.drain();
    assert_eq!(o.code, 0, "stderr {} stdout {}", o.stderr, o.stdout);
    assert_eq!(e.argv_lines().len(), 1, "runs exactly once");
    assert_eq!(e.status(&id), "done");
}

// Shared fixture for the stage-3 piece-5 tests; each test binary uses only part of it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! Support for the stage-3 piece-5 tests (P-condukt: autoflow's Stop gate
//! A1/A2/A3/A4/A8 ported into `fde stop-gate`,
//! docs/DESIGN-fde-stage3-flow-integration.md, pieces 5a/5b).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//!
//! # Paths and env names (decision D-5: names are kept)
//!
//! The fde port of autoflow's Stop gate keeps autoflow's on-disk contract, so
//! the legacy `autoflow stop` hook and `fde stop-gate` agree on the same
//! session while both are registered during the overlap (D-8: the old hook is
//! removed only after the port has been rolled out). Everything below is under
//! the sandboxed `HOME` of the run:
//!
//! | what | path / name |
//! |---|---|
//! | per-session phase state | `~/.autoflow/state/<session>.json` (`{"phase": ..., "condukt_prev_pending": ..., "condukt_no_progress_streak": ...}`) |
//! | operator config | `~/.autoflow/config.toml` (`enabled`, `min_turns`, `min_tool_events`, `state_dir`, `stuck_threshold`) |
//! | bounded-allow log | `<state_dir>/log.jsonl` (`~/.autoflow/state/log.jsonl`) |
//! | operator escape | `AUTOFLOW_DISABLE=1` |
//! | condukt run-state (read, and flipped to `running`) | `~/.condukt/state/<project_key(main worktree root)>/run-*.json` |
//! | activity metrics for an Idle session | `~/.session-insights/state/<session>.json` (`turns`, `tool_events`) |
//! | autonomy wording | `HARNESS_AUTONOMOUS` / `CONDUKT_AUTONOMOUS` |
//! | driver liveness | `backlog lock status --project <p>` (stubbed) |
//!
//! # Hermeticity
//!
//! The run reuses the piece-4 [`Fixture`] (temp `HOME`, XDG dirs, `FDE_STATE_DIR`
//! pointing at an empty dir, `backlog`/`condukt` shell stubs first on `PATH`),
//! and additionally removes every `AUTOFLOW_*` and autonomy variable from the
//! child's environment unless a test sets it. The stub `backlog` is replaced by
//! one that also answers `backlog lock status ...` from `ctl/lock_status.out`
//! / `.code`; it defaults to the observation `none` (no driver), which is the
//! only bare output that means "free".

pub use crate::stage3_p4_support::*;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const STUB: &str = r#"#!/bin/sh
ctl='@CTL@'
tool=$(basename "$0")
printf '%s\t%s' "$tool" "$(pwd)" >> "$ctl/calls.log"
for a in "$@"; do printf '\t%s' "$a" >> "$ctl/calls.log"; done
printf '\n' >> "$ctl/calls.log"
key=""
case "$tool:$1:$2" in
  backlog:driver:status) key=driver_status ;;
  backlog:lock:status) key=lock_status ;;
  condukt:state:claims) key=claims ;;
  condukt:state:is-claimed) key=is_claimed ;;
  condukt:circuit:check) key=circuit ;;
esac
if [ -z "$key" ] && [ "$tool:$1" = "backlog:next" ]; then key=next; fi
[ -z "$key" ] && exit 0
[ -f "$ctl/$key.out" ] && cat "$ctl/$key.out"
code=0
[ -f "$ctl/$key.code" ] && code=$(cat "$ctl/$key.code")
exit "$code"
"#;

pub const RUN_FILE: &str = "run-20260101-000000-1.json";

/// A driver-presence answer of `backlog lock status`: someone else is driving.
pub const LIVE_OTHER_DRIVER: &str = r#"{"kind":"driver-presence","session_id":"other-session","pid":1,"project":"/p","acquired_at":0,"heartbeat_at":9,"driver_count":1,"drivers":[{"session_id":"other-session"}]}"#;

pub struct Env {
    pub f: Fixture,
    /// False when `backlog` is genuinely nowhere (not on `PATH`, not in the
    /// plugin cache): an observation that there is no driver registry to ask.
    has_backlog: bool,
}

impl Env {
    pub fn new() -> Self {
        Self::with(Fixture::new())
    }

    pub fn for_session(session: &str) -> Self {
        Self::with(Fixture::for_session(session))
    }

    /// `backlog` is installed nowhere.
    pub fn without_backlog() -> Self {
        Env {
            f: Fixture::nowhere(),
            has_backlog: false,
        }
    }

    fn with(f: Fixture) -> Self {
        let stub = f.root.join("path-stubs").join("backlog");
        fs::write(&stub, STUB.replace("@CTL@", &f.ctl.to_string_lossy())).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env {
            f,
            has_backlog: true,
        };
        env.lock_none();
        env
    }

    pub fn home(&self) -> &Path {
        &self.f.home
    }

    pub fn session(&self) -> &str {
        &self.f.session
    }

    // ---- driver liveness (`backlog lock status`)

    pub fn lock_none(&self) {
        self.f.set("lock_status", "none\n", 0);
    }

    pub fn lock_live_other(&self) {
        self.f
            .set("lock_status", &format!("{LIVE_OTHER_DRIVER}\n"), 0);
    }

    pub fn lock_raw(&self, out: &str, code: i32) {
        self.f.set("lock_status", out, code);
    }

    // ---- condukt run-state

    pub fn run_dir(&self) -> PathBuf {
        self.f
            .home
            .join(".condukt")
            .join("state")
            .join(harness_core::projkey::project_key(&self.f.project))
    }

    pub fn run_path(&self) -> PathBuf {
        self.run_dir().join(RUN_FILE)
    }

    pub fn write_run_state(&self, tasks: Value) {
        fs::create_dir_all(self.run_dir()).unwrap();
        let run = json!({"run_id": "run-20260101-000000-1", "goal": "g", "tasks": tasks});
        fs::write(self.run_path(), run.to_string()).unwrap();
    }

    pub fn write_run_state_raw(&self, body: &str) {
        fs::create_dir_all(self.run_dir()).unwrap();
        fs::write(self.run_path(), body).unwrap();
    }

    /// `n` pending tasks `t1..tn`.
    pub fn pending(&self, n: usize) {
        let tasks: Vec<Value> = (1..=n)
            .map(|i| json!({"id": format!("t{i}"), "status": "pending"}))
            .collect();
        self.write_run_state(Value::Array(tasks));
    }

    /// `(id, status)` of every task currently in the run file.
    pub fn statuses(&self) -> Vec<(String, String)> {
        let v: Value = serde_json::from_str(&fs::read_to_string(self.run_path()).unwrap()).unwrap();
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t["id"].as_str().unwrap().to_owned(),
                    t["status"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    // ---- autoflow session state

    pub fn autoflow_dir(&self) -> PathBuf {
        self.f.home.join(".autoflow")
    }

    pub fn state_path(&self) -> PathBuf {
        self.autoflow_dir()
            .join("state")
            .join(format!("{}.json", self.f.session))
    }

    pub fn log_path(&self) -> PathBuf {
        self.autoflow_dir().join("state").join("log.jsonl")
    }

    pub fn write_state_json(&self, v: Value) {
        let p = self.state_path();
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, v.to_string()).unwrap();
    }

    pub fn write_phase(&self, phase: &str) {
        self.write_state_json(json!({"phase": phase}));
    }

    /// A session already in the continuation branch, with the progress counters
    /// of the previous Stop.
    pub fn write_continuing(&self, prev: Option<u32>, streak: u32) {
        self.write_state_json(json!({
            "phase": "continuing",
            "condukt_prev_pending": prev,
            "condukt_no_progress_streak": streak,
        }));
    }

    pub fn state_value(&self) -> Option<Value> {
        let text = fs::read_to_string(self.state_path()).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn phase(&self) -> Option<String> {
        self.state_value()?
            .get("phase")?
            .as_str()
            .map(str::to_owned)
    }

    pub fn write_metrics(&self, turns: u64, tool_events: u64) {
        let dir = self.f.home.join(".session-insights").join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{}.json", self.f.session)),
            json!({"turns": turns, "tool_events": tool_events}).to_string(),
        )
        .unwrap();
    }

    pub fn write_config(&self, body: &str) {
        fs::create_dir_all(self.autoflow_dir()).unwrap();
        fs::write(self.autoflow_dir().join("config.toml"), body).unwrap();
    }

    pub fn log_lines(&self) -> Vec<Value> {
        fs::read_to_string(self.log_path())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    // ---- transcript

    pub fn user_line(text: &str) -> String {
        json!({
            "type": "user",
            "message": {"role": "user", "content": [{"type": "text", "text": text}]}
        })
        .to_string()
    }

    pub fn assistant_line(text: &str) -> String {
        json!({
            "type": "assistant",
            "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}
        })
        .to_string()
    }

    pub fn write_transcript(&self, lines: &[String]) {
        fs::write(&self.f.transcript, lines.join("\n") + "\n").unwrap();
    }

    // ---- running `fde stop-gate`

    fn path_env(&self) -> String {
        if !self.has_backlog {
            return BARE_PATH.to_owned();
        }
        format!(
            "{}:{BARE_PATH}",
            self.f.root.join("path-stubs").to_string_lossy()
        )
    }

    pub fn run(&self, stop_hook_active: bool) -> Outcome {
        self.run_env(stop_hook_active, &[])
    }

    pub fn run_env(&self, stop_hook_active: bool, extra: &[(&str, &str)]) -> Outcome {
        self.run_payload(self.f.payload(stop_hook_active), false, extra)
    }

    /// Run with an explicit payload. `without_session_env` also drops
    /// `CLAUDE_CODE_SESSION_ID` from the child, so a payload without
    /// `session_id` leaves the session genuinely unknown.
    pub fn run_payload(
        &self,
        payload: Value,
        without_session_env: bool,
        extra: &[(&str, &str)],
    ) -> Outcome {
        self.run_in(&self.f.project, payload, without_session_env, extra)
    }

    /// Like [`Env::run_payload`] but with `cwd` as the hook's cwd (payload
    /// `cwd` is the caller's business).
    pub fn run_in(
        &self,
        cwd: &Path,
        payload: Value,
        without_session_env: bool,
        extra: &[(&str, &str)],
    ) -> Outcome {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_fde"));
        cmd.arg("stop-gate")
            .current_dir(cwd)
            .env("HOME", &self.f.home)
            .env("HARNESS_SANDBOX_HOME", &self.f.home)
            .env("XDG_STATE_HOME", self.f.home.join(".local/state"))
            .env("XDG_CONFIG_HOME", self.f.home.join(".config"))
            .env("XDG_DATA_HOME", self.f.home.join(".local/share"))
            .env("XDG_CACHE_HOME", self.f.home.join(".cache"))
            .env("CLAUDE_CONFIG_DIR", self.f.home.join(".claude"))
            .env("FDE_STATE_DIR", &self.f.state)
            .env("PATH", self.path_env())
            .env_remove("CLAUDE_PLUGIN_ROOT")
            .env_remove("BACKLOG_DISABLE")
            .env_remove("AUTOFLOW_DISABLE")
            .env_remove("HARNESS_AUTONOMOUS")
            .env_remove("CONDUKT_AUTONOMOUS")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        if without_session_env {
            cmd.env_remove("CLAUDE_CODE_SESSION_ID");
        } else {
            cmd.env("CLAUDE_CODE_SESSION_ID", &self.f.session);
        }
        for (k, v) in extra {
            cmd.env(k, v);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fde stop-gate");
        {
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(payload.to_string().as_bytes()).unwrap();
        }
        let out = child.wait_with_output().expect("wait fde stop-gate");
        Outcome {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

/// An allow that is silent: empty stdout, exit 0 (what Claude Code reads as a
/// clean pass).
pub fn assert_silent(o: &Outcome) {
    o.assert_exit0();
    assert!(
        o.stdout.trim().is_empty(),
        "expected a silent allow (empty stdout)\n{}",
        o.dbg()
    );
}

/// The bounded allow of an undetermined P-condukt: no `decision`, one visible
/// `systemMessage` that says the check could not be determined (`判定不能`).
pub fn assert_bounded_allow(o: &Outcome) {
    o.assert_allow();
    assert!(
        o.json()
            .is_some_and(|v| v.get("decision").is_none() && v.get("systemMessage").is_some()),
        "bounded allow must be a JSON object with systemMessage and no decision\n{}",
        o.dbg()
    );
    assert!(
        o.system_message().contains("判定不能"),
        "bounded allow's systemMessage must say 判定不能 (could not determine)\n{}",
        o.dbg()
    );
}

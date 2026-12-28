// Shared fixture for the stage-3 piece-4 tests; each test binary uses only part of it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! Support for the stage-3 piece-4 tests (P-driver: flow's Stop gate F1/F2
//! ported into `fde stop-gate`, docs/DESIGN-fde-stage3-flow-integration.md).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)). The fixture
//! is the one of `crates/flow/tests/stop_gate.rs`, with two adaptations:
//!
//! 1. the binary under test is `fde stop-gate` (`CARGO_BIN_EXE_fde`), with
//!    `FDE_STATE_DIR` pointing at an empty temp dir (so P-report sees no owned
//!    target unless a test installs an engagement's state dir);
//! 2. the `backlog` / `condukt` shell stubs read their answers from ONE absolute
//!    `ctl/` dir (`@CTL@`) so the same answers can be served from `PATH` and
//!    from the plugin cache (`$HOME/.claude/plugins/cache/yukineko/<n>/<v>/bin/<n>`).
//!
//! # Hermeticity
//!
//! Every run gets a fresh temp `HOME` (also `HARNESS_SANDBOX_HOME` and the XDG
//! dirs) and an explicit `PATH`, so the real `~/.backlog`, `~/.condukt`,
//! `~/.claude` and any real `backlog` on the developer's `PATH` are never used.
//!
//! # Stub protocol
//!
//! | invocation                        | stdout file              | exit-code file            |
//! |-----------------------------------|--------------------------|---------------------------|
//! | `backlog driver status ...`       | `ctl/driver_status.out`  | `ctl/driver_status.code`  |
//! | `backlog next ...`                | `ctl/next.out`           | `ctl/next.code`           |
//! | `condukt state claims ...`        | `ctl/claims.out`         | `ctl/claims.code`         |
//! | `condukt state is-claimed ...`    | `ctl/is_claimed.out`     | `ctl/is_claimed.code`     |
//! | `condukt circuit check ...`       | `ctl/circuit.out`        | `ctl/circuit.code`        |
//!
//! A missing `.out` prints nothing; a missing `.code` exits 0. Any other
//! subcommand prints nothing and exits 0. Every invocation appends one line
//! `<tool>\t<cwd>\t<argv...>` to `ctl/calls.log`.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

pub const SESSION: &str = "sess-flow-driver-0001";
pub const OTHER_SESSION: &str = "sess-someone-else-9999";
pub const TASK_ID: &str = "a1b2c3d4";
pub const TASK_TITLE: &str = "fix the frobnicator";

/// Minimal PATH: no real harness plugin binary lives here.
pub const BARE_PATH: &str = "/usr/bin:/bin";

const STUB: &str = r#"#!/bin/sh
ctl='@CTL@'
tool=$(basename "$0")
printf '%s\t%s' "$tool" "$(pwd)" >> "$ctl/calls.log"
for a in "$@"; do printf '\t%s' "$a" >> "$ctl/calls.log"; done
printf '\n' >> "$ctl/calls.log"
key=""
case "$tool:$1:$2" in
  backlog:driver:status) key=driver_status ;;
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

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn write_stub(path: &Path, ctl: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, STUB.replace("@CTL@", &ctl.to_string_lossy())).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Where the `backlog` / `condukt` stubs are installed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Stubs {
    /// First on `PATH` only (how flow's tests/stop_gate.rs runs).
    OnPath,
    /// Only in the deployed plugin cache; `PATH` has none.
    CacheOnly,
    /// Nowhere: `backlog` / `condukt` cannot be found at all.
    Nowhere,
}

pub struct Fixture {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
    pub ctl: PathBuf,
    pub project: PathBuf,
    pub transcript: PathBuf,
    /// `FDE_STATE_DIR` of the run; empty temp dir unless a test overrides it.
    pub state: PathBuf,
    pub session: String,
    path: String,
}

impl Fixture {
    pub fn new() -> Self {
        Self::build(Stubs::OnPath, SESSION)
    }

    pub fn cache_only() -> Self {
        Self::build(Stubs::CacheOnly, SESSION)
    }

    pub fn nowhere() -> Self {
        Self::build(Stubs::Nowhere, SESSION)
    }

    /// Like [`Fixture::new`] but the driver session is `session`.
    pub fn for_session(session: &str) -> Self {
        Self::build(Stubs::OnPath, session)
    }

    pub fn build(stubs: Stubs, session: &str) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().canonicalize().expect("canonicalize tempdir");
        let home = root.join("home");
        let ctl = root.join("ctl");
        let path_stubs = root.join("path-stubs");
        let project = root.join("project");
        let state = root.join("fde-state");
        for d in [&home, &ctl, &path_stubs, &project, &state] {
            fs::create_dir_all(d).unwrap();
        }
        let mut path = BARE_PATH.to_owned();
        match stubs {
            Stubs::OnPath => {
                for name in ["backlog", "condukt"] {
                    write_stub(&path_stubs.join(name), &ctl);
                }
                path = format!("{}:{BARE_PATH}", path_stubs.display());
            }
            Stubs::CacheOnly => {
                let cache = home
                    .join(".claude")
                    .join("plugins")
                    .join("cache")
                    .join("yukineko");
                for (name, ver) in [("backlog", "0.3.145"), ("condukt", "0.9.1")] {
                    write_stub(&cache.join(name).join(ver).join("bin").join(name), &ctl);
                }
            }
            Stubs::Nowhere => {}
        }
        let transcript = root.join("transcript.jsonl");
        fs::write(&transcript, "").unwrap();
        Fixture {
            _tmp: tmp,
            root,
            home,
            ctl,
            project,
            transcript,
            state,
            session: session.to_owned(),
            path,
        }
    }

    pub fn project_str(&self) -> String {
        self.project.to_string_lossy().into_owned()
    }

    pub fn set(&self, key: &str, out: &str, code: i32) {
        fs::write(self.ctl.join(format!("{key}.out")), out).unwrap();
        fs::write(self.ctl.join(format!("{key}.code")), code.to_string()).unwrap();
    }

    pub fn calls(&self) -> String {
        fs::read_to_string(self.ctl.join("calls.log")).unwrap_or_default()
    }

    // ---- driver registry (`<HOME>/.backlog/drivers/<bucket>/<fnv(session)>.driver`)

    pub fn bucket_of(project: &str) -> String {
        format!("{:016x}", harness_core::hash::fnv1a64(project.as_bytes()))
    }

    pub fn drivers_bucket(&self) -> PathBuf {
        self.home
            .join(".backlog")
            .join("drivers")
            .join(Self::bucket_of(&self.project_str()))
    }

    pub fn driver_path(&self, session: &str) -> PathBuf {
        self.drivers_bucket().join(format!(
            "{:016x}.driver",
            harness_core::hash::fnv1a64(session.as_bytes())
        ))
    }

    /// Write `session`'s driver record for `project` into `<drivers>/<bucket>/`.
    pub fn register_record(&self, bucket: &str, project: &str, session: &str) {
        let dir = self.home.join(".backlog").join("drivers").join(bucket);
        fs::create_dir_all(&dir).unwrap();
        let now = unix_now();
        let rec = json!({
            "session_id": session,
            "pid": std::process::id(),
            "project": project,
            "registered_at": now,
            "heartbeat_at": now,
        });
        fs::write(
            dir.join(format!(
                "{:016x}.driver",
                harness_core::hash::fnv1a64(session.as_bytes())
            )),
            rec.to_string(),
        )
        .unwrap();
    }

    pub fn register(&self, session: &str) {
        self.register_record(
            &Self::bucket_of(&self.project_str()),
            &self.project_str(),
            session,
        );
    }

    // ---- stub answers

    /// `backlog driver status` reports `session` as a live driver.
    pub fn status_live(&self, session: &str) {
        let now = unix_now();
        let out = json!({
            "active": true,
            "count": 1,
            "drivers": [{
                "session_id": session,
                "pid": std::process::id(),
                "project": self.project_str(),
                "registered_at": now,
                "heartbeat_at": now,
            }],
            "stale": [],
            "project": self.project_str(),
            "undetermined": false,
        });
        self.set("driver_status", &out.to_string(), 0);
    }

    pub fn status_stale(&self, session: &str) {
        let old = unix_now() - 100_000;
        let out = json!({
            "active": false,
            "count": 0,
            "drivers": [],
            "stale": [{
                "session_id": session,
                "pid": std::process::id(),
                "project": self.project_str(),
                "registered_at": old,
                "heartbeat_at": old,
            }],
            "project": self.project_str(),
            "undetermined": false,
        });
        self.set("driver_status", &out.to_string(), 0);
    }

    pub fn status_undetermined(&self) {
        let out = json!({
            "active": false,
            "count": 0,
            "drivers": [],
            "stale": [],
            "project": self.project_str(),
            "undetermined": true,
        });
        self.set("driver_status", &out.to_string(), 0);
    }

    pub fn next_task_with(&self, id: &str, title: &str, hashkey: Option<&str>) {
        let mut out = json!({
            "id": id,
            "title": title,
            "status": "pending",
            "priority": 1,
        });
        if let Some(h) = hashkey {
            out["hashkey"] = json!(h);
        }
        self.set("next", &format!("{out}\n"), 0);
    }

    pub fn next_task(&self) {
        self.next_task_with(TASK_ID, TASK_TITLE, Some(&format!("hk-{TASK_ID}")));
    }

    /// A pending task whose `backlog next` JSON has no `hashkey`.
    pub fn next_task_no_hashkey(&self) {
        self.next_task_with(TASK_ID, TASK_TITLE, None);
    }

    pub fn is_claimed(&self, out: &str, code: i32) {
        self.set("is_claimed", out, code);
    }

    /// is-claimed: not claimed (exit 1, `"claimed": false`).
    pub fn is_claimed_unclaimed(&self) {
        self.is_claimed("{\"claimed\": false}\n", 1);
    }

    /// is-claimed: held by `holder` (exit 0, `"claimed": true`).
    pub fn is_claimed_by(&self, holder: &str) {
        let out = json!({"claimed": true, "holder_run": holder});
        self.is_claimed(&format!("{out}\n"), 0);
    }

    /// Live driver, pending task WITH hashkey, everything determinable except
    /// the is-claimed answer, which the caller sets.
    pub fn live_with_task_claim_unset(&self) {
        self.register(&self.session);
        self.status_live(&self.session);
        self.next_task();
        self.claims_empty();
        self.circuit_continue();
    }

    pub fn next_none(&self) {
        self.set("next", "no pending tasks\n", 0);
    }

    /// The empty-queue refill step was performed (2026-12-28 ruling): the driver's stop is no
    /// longer blocked by the charter-refill check.
    pub fn refill_done(&self) {
        let dir = self.state.join("charter-refill");
        std::fs::create_dir_all(&dir).unwrap();
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for n in ["tasks.toml", "wants.toml"] {
            if let Ok(b) = std::fs::read(self.project.join(".backlog").join(n)) {
                h.update(b);
            }
        }
        let fp: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        std::fs::write(
            dir.join(format!("{}.json", self.session)),
            format!(
                r#"{{"result":"nothing_to_refill","charter":"clear","store_fingerprint":"{fp}"}}"#
            ),
        )
        .unwrap();
    }

    pub fn next_unjudgeable(&self) {
        self.set("next", "", 1);
    }

    pub fn claims_empty(&self) {
        self.set("claims", "{}\n", 0);
    }

    pub fn claims_json(&self, v: Value) {
        self.set("claims", &format!("{v}\n"), 0);
    }

    pub fn circuit_continue(&self) {
        let out = json!({"verdict": "continue", "reason": null, "streak": 0});
        self.set("circuit", &format!("{out}\n"), 0);
    }

    pub fn circuit_trip(&self) {
        let out = json!({"verdict": "trip", "reason": "failure_streak", "streak": 5});
        self.set("circuit", &format!("{out}\n"), 1);
    }

    /// Fully determinable state with remaining work.
    pub fn live_with_task(&self) {
        self.live_with_task_claim_unset();
        // The task is nobody else's: is-claimed says unclaimed, so it is work.
        self.is_claimed_unclaimed();
    }

    // ---- running `fde stop-gate`

    pub fn payload(&self, stop_hook_active: bool) -> Value {
        json!({
            "session_id": self.session,
            "cwd": self.project_str(),
            "stop_hook_active": stop_hook_active,
            "hook_event_name": "Stop",
            "transcript_path": self.transcript.to_string_lossy(),
        })
    }

    pub fn run(&self, stop_hook_active: bool) -> Outcome {
        self.run_with_path(&self.path, stop_hook_active)
    }

    /// Run `fde stop-gate` with an explicit `PATH`.
    pub fn run_with_path(&self, path: &str, stop_hook_active: bool) -> Outcome {
        self.run_payload(path, &self.payload(stop_hook_active))
    }

    /// Run `fde stop-gate` with the default `PATH` and an arbitrary Stop payload.
    pub fn run_with_payload(&self, payload: &Value) -> Outcome {
        self.run_payload(&self.path, payload)
    }

    /// Run `fde stop-gate` with an explicit `PATH` and an arbitrary Stop payload.
    pub fn run_payload(&self, path: &str, payload: &Value) -> Outcome {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
            .arg("stop-gate")
            .current_dir(&self.project)
            .env("HOME", &self.home)
            .env("HARNESS_SANDBOX_HOME", &self.home)
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("XDG_CACHE_HOME", self.home.join(".cache"))
            .env("CLAUDE_CONFIG_DIR", self.home.join(".claude"))
            .env("CLAUDE_CODE_SESSION_ID", &self.session)
            .env("FDE_STATE_DIR", &self.state)
            .env("PATH", path)
            .env_remove("CLAUDE_PLUGIN_ROOT")
            .env_remove("BACKLOG_DISABLE")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn fde stop-gate");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().expect("wait fde stop-gate");
        Outcome {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }
}

pub struct Outcome {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    /// The stdout JSON object, if stdout carries one.
    pub fn json(&self) -> Option<Value> {
        let t = self.stdout.trim();
        if t.is_empty() {
            return None;
        }
        serde_json::from_str(t).ok()
    }

    pub fn blocked(&self) -> bool {
        self.json()
            .map(|v| v.get("decision").and_then(Value::as_str) == Some("block"))
            .unwrap_or(false)
    }

    pub fn reason(&self) -> String {
        self.json()
            .and_then(|v| v.get("reason").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default()
    }

    pub fn system_message(&self) -> String {
        self.json()
            .and_then(|v| {
                v.get("systemMessage")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_default()
    }

    pub fn dbg(&self) -> String {
        format!(
            "exit={:?}\nstdout={}\nstderr={}",
            self.code, self.stdout, self.stderr
        )
    }

    pub fn assert_exit0(&self) {
        assert_eq!(self.code, Some(0), "hook mode must exit 0\n{}", self.dbg());
    }

    pub fn assert_block(&self) {
        self.assert_exit0();
        assert!(
            self.blocked(),
            "expected {{\"decision\":\"block\"}}\n{}",
            self.dbg()
        );
        assert!(
            !self.reason().trim().is_empty(),
            "block must carry a non-empty reason\n{}",
            self.dbg()
        );
    }

    pub fn assert_allow(&self) {
        self.assert_exit0();
        assert!(
            !self.stdout.contains("\"block\""),
            "expected allow (no block decision)\n{}",
            self.dbg()
        );
        // Stdout is either empty or a JSON object (e.g. systemMessage), never
        // free text that the harness cannot parse.
        if !self.stdout.trim().is_empty() {
            assert!(
                self.json().is_some_and(|v| v.is_object()),
                "non-empty allow stdout must be a JSON object\n{}",
                self.dbg()
            );
        }
    }
}

/// An allow whose systemMessage says it could not determine and is UNCHECKED
/// (ruling 2026-12-08: undetermined never blocks, first stop or re-entry).
pub fn assert_undetermined_allow(o: &Outcome) {
    o.assert_allow();
    let m = o.system_message().to_lowercase();
    assert!(
        m.contains("determine") && m.contains("unchecked"),
        "undetermined allow must say via systemMessage it could not determine and is unchecked\n{}",
        o.dbg()
    );
}

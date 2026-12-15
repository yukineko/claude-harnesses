#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Shared black-box fixtures for the harness-stopwork fde tests (R1..R4).
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml
//!
//! Everything goes through the `askroute stop` binary. HOME and
//! HARNESS_SANDBOX_HOME are pinned to a temp dir; BACKLOG_* env is removed;
//! the process cwd is a neutral non-repo temp dir unless a test says otherwise.

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

/// A task id that is `pending` in every fixture store built by `Fx::new`.
pub const PEND: &str = "a1b2c3d4";
/// A task id that is `done` in every fixture store built by `Fx::new`.
pub const DONE: &str = "d0e1f2a3";
/// An 8-hex id that is in no store.
pub const GHOST: &str = "1234abcd";

pub const SID: &str = "s-stopwork";

/// A5 terminal marker. The last non-empty line of a final message must be one of
/// these when the project has an open backlog item.
pub const MARKER_DONE: &str = "[stop:done]";
pub const MARKER_HANDED_OFF: &str = "[stop:handed-off]";
pub const MARKER_ASKING: &str = "[stop:asking]";

/// `message` + a blank line + `[stop:done]`.
pub fn done(message: &str) -> String {
    format!("{message}\n\n{MARKER_DONE}")
}

pub struct Out {
    pub code: i32,
    pub stdout: String,
}

impl Out {
    pub fn json(&self) -> Option<Value> {
        serde_json::from_str::<Value>(self.stdout.trim()).ok()
    }
    pub fn is_block(&self) -> bool {
        self.json()
            .and_then(|v| {
                v.get("decision")
                    .and_then(Value::as_str)
                    .map(|d| d == "block")
            })
            .unwrap_or(false)
    }
    pub fn reason(&self) -> String {
        self.json()
            .and_then(|v| v.get("reason").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_default()
    }
    pub fn has_system_message(&self) -> bool {
        self.json()
            .and_then(|v| {
                v.get("systemMessage")
                    .and_then(Value::as_str)
                    .map(|s| !s.is_empty())
            })
            .unwrap_or(false)
    }
}

pub fn assert_block(o: &Out, why: &str) {
    assert_eq!(o.code, 0, "{why}; stdout: {}", o.stdout);
    assert!(o.is_block(), "{why}: must block; stdout: {}", o.stdout);
}
pub fn assert_allow(o: &Out, why: &str) {
    assert_eq!(o.code, 0, "{why}; stdout: {}", o.stdout);
    assert!(!o.is_block(), "{why}: must allow; stdout: {}", o.stdout);
}

// ------------------------------------------------------------ transcripts

pub fn user(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":text}]}})
}
pub fn assistant_text(text: &str) -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":text}]}})
}
pub fn assistant_ask() -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_ask","name":"AskUserQuestion","input":{"questions":[
            {"question":"どうしますか","header":"選択","multiSelect":false,
             "options":[{"label":"進む","description":"進む"},{"label":"止める","description":"止める"}]}]}}]}})
}
pub fn assistant_bash() -> Value {
    json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_bash","name":"Bash","input":{"command":"ls"}}]}})
}
pub fn tool_result(id: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":[
        {"type":"tool_result","tool_use_id":id,"content":"ok"}]}})
}

fn jsonl(entries: &[Value]) -> String {
    entries.iter().map(|e| format!("{e}\n")).collect()
}

// --------------------------------------------------------------- fixtures

pub fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

pub fn git_init(dir: &Path) {
    git(dir, &["init", "-q"]);
}

/// Write `<dir>/.backlog/tasks.toml` in the backlog CLI's `[[task]]` shape.
pub fn write_store(dir: &Path, tasks: &[(&str, &str)]) {
    let mut s = String::new();
    for (id, status) in tasks {
        s.push_str(&format!(
            "[[task]]\nid = \"{id}\"\ntitle = \"fixture {id}\"\nproject_unresolved = false\ntags = []\ntouched_files = []\nstatus = \"{status}\"\nnotes = \"\"\ncreated_at = 1796695427\nupdated_at = 1796695427\nweight = 0.0\nrev = 1\n\n"
        ));
    }
    let b = dir.join(".backlog");
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join("tasks.toml"), s).unwrap();
}

/// Same, directly into a pinned store dir (no `.backlog` component).
pub fn write_store_in(store_dir: &Path, tasks: &[(&str, &str)]) {
    let tmp = tempfile::tempdir().unwrap();
    write_store(tmp.path(), tasks);
    std::fs::create_dir_all(store_dir).unwrap();
    std::fs::copy(
        tmp.path().join(".backlog").join("tasks.toml"),
        store_dir.join("tasks.toml"),
    )
    .unwrap();
}

pub struct Fx {
    pub home: TempDir,
    /// A git repo whose `.backlog/tasks.toml` has PEND pending and DONE done.
    pub repo: TempDir,
    /// A neutral non-repo dir: process cwd, CLAUDE_PROJECT_DIR, transcript home.
    pub neutral: TempDir,
}

impl Fx {
    pub fn new() -> Fx {
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let neutral = tempfile::tempdir().unwrap();
        git_init(repo.path());
        write_store(repo.path(), &[(PEND, "pending"), (DONE, "done")]);
        Fx {
            home,
            repo,
            neutral,
        }
    }

    pub fn marker_path(&self) -> PathBuf {
        self.home
            .path()
            .join(".askroute")
            .join("state")
            .join(format!("{SID}.block"))
    }

    /// Pre-create the askroute re-entry marker (our own previous block).
    pub fn write_marker(&self, content: &str) {
        let p = self.marker_path();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    /// Default readable transcript: one user turn, the final assistant text.
    pub fn transcript_plain(&self, message: &str) -> Vec<Value> {
        vec![user("お願いします"), assistant_text(message)]
    }

    /// Run `askroute stop`.
    ///  * `cwd`: payload cwd (None = field absent)
    ///  * `entries`: transcript entries; None = transcript file absent
    ///  * `proc_cwd`: process cwd (default: the neutral dir)
    pub fn run(
        &self,
        message: &str,
        cwd: Option<&Path>,
        active: bool,
        entries: Option<Vec<Value>>,
        proc_cwd: Option<&Path>,
    ) -> Out {
        let t = self.neutral.path().join("t.jsonl");
        if let Some(e) = &entries {
            std::fs::write(&t, jsonl(e)).unwrap();
        }
        let mut p = json!({"session_id":SID,"hook_event_name":"Stop","stop_hook_active":active,
            "transcript_path":t.to_string_lossy(),"last_assistant_message":message});
        if let Some(c) = cwd {
            p["cwd"] = json!(c.to_string_lossy());
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_askroute"));
        cmd.arg("stop")
            .env("HOME", self.home.path())
            .env("HARNESS_SANDBOX_HOME", self.home.path())
            .env("CLAUDE_PROJECT_DIR", self.neutral.path())
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .current_dir(proc_cwd.unwrap_or(self.neutral.path()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, _) in std::env::vars() {
            if k.starts_with("BACKLOG_") {
                cmd.env_remove(k);
            }
        }
        let mut child = cmd.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(p.to_string().as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        Out {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        }
    }

    /// `stop` for a message that ends with the `[stop:done]` terminal marker.
    pub fn stop_done(&self, message: &str) -> Out {
        self.stop(&done(message))
    }

    /// The common case: payload cwd = the fixture repo, first stop, readable transcript.
    pub fn stop(&self, message: &str) -> Out {
        self.run(
            message,
            Some(self.repo.path()),
            false,
            Some(self.transcript_plain(message)),
            None,
        )
    }
}

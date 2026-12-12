#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Shared helpers for the DoD-C3 (spec harness-dodc3) tests. Written by the
//! test author, not the implementer (CLAUDE.md s2(a)).
//!
//! The tests drive REAL gate binaries built from the workspace (nested
//! `cargo build -p <pkg> --bin <bin>` into the same target dir as this test),
//! with a private HOME and `HARNESS_USAGE_DIR`, and read the usage jsonl back.

pub mod table;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;

use serde_json::Value;

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn target_dir() -> PathBuf {
    // <target>/debug/deps/<test-exe>
    let exe = std::env::current_exe().unwrap();
    exe.parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

static BUILT: Mutex<Option<BTreeMap<String, PathBuf>>> = Mutex::new(None);

/// Build (once per process) and return the path of binary `bin` of package `pkg`.
pub fn bin(pkg: &str, bin: &str) -> PathBuf {
    let mut g = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(BTreeMap::new);
    if let Some(p) = map.get(bin) {
        return p.clone();
    }
    let td = target_dir();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let out = Command::new(cargo)
        .current_dir(workspace_root())
        .args(["build", "-q", "-p", pkg, "--bin", bin, "--target-dir"])
        .arg(&td)
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "cargo build -p {pkg} --bin {bin} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let p = td.join("debug").join(bin);
    assert!(p.is_file(), "built binary missing: {}", p.display());
    map.insert(bin.to_string(), p.clone());
    p
}

pub fn git(dir: &Path, args: &[&str]) {
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(dir)
        .args([
            "-c",
            "user.email=t@t.com",
            "-c",
            "user.name=t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} in {} failed: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `git init` + one empty commit; returns the canonical path.
pub fn mk_repo(parent: &Path, name: &str) -> PathBuf {
    let d = parent.join(name);
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q"]);
    git(&d, &["commit", "-q", "--allow-empty", "-m", "init"]);
    d.canonicalize().unwrap()
}

/// A directory that is not inside any git work tree (asserted).
pub fn mk_nongit(parent: &Path, name: &str) -> PathBuf {
    let d = parent.join(name);
    std::fs::create_dir_all(&d).unwrap();
    let d = d.canonicalize().unwrap();
    let st = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(&d)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .unwrap();
    assert!(
        !st.status.success(),
        "test setup: {} unexpectedly inside a git work tree (TMPDIR under a repo?)",
        d.display()
    );
    d
}

pub fn uid() -> String {
    let o = Command::new("id").arg("-u").output().unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

pub fn sandbox(tag: &str) -> tempfile::TempDir {
    let d = tempfile::Builder::new()
        .prefix(&format!("dodc3-{tag}-"))
        .tempdir()
        .unwrap();
    std::fs::create_dir_all(d.path().join("home")).unwrap();
    std::fs::create_dir_all(d.path().join("usage")).unwrap();
    d
}

pub fn read_usage(dir: &Path) -> Vec<Value> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut files: Vec<PathBuf> = rd
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("jsonl"))
            .collect();
        files.sort();
        for f in files {
            for l in std::fs::read_to_string(&f).unwrap().lines() {
                v.push(serde_json::from_str(l).unwrap_or_else(|e| panic!("bad jsonl {l:?}: {e}")));
            }
        }
    }
    v
}

pub fn raw_usage(dir: &Path) -> String {
    let mut s = String::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd {
            let p = e.unwrap().path();
            if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                s.push_str(&std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    s
}

pub struct Run {
    pub out: Output,
}
impl Run {
    pub fn code(&self) -> Option<i32> {
        self.out.status.code()
    }
    pub fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.out.stdout).into_owned()
    }
    pub fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.out.stderr).into_owned()
    }
}

/// Run `exe args` with a clean env (HOME = `<sb>/home`, usage dir = `<sb>/usage`),
/// process cwd `cwd`, payload on stdin.
pub fn run_in(
    sb: &Path,
    exe: &Path,
    args: &[&str],
    cwd: &Path,
    stdin_payload: &str,
    session: Option<&str>,
    extra_env: &[(&str, &str)],
) -> Run {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .args(args)
        .current_dir(cwd)
        .env("HOME", sb.join("home"))
        .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
        .env("TMPDIR", std::env::temp_dir())
        .env("XDG_STATE_HOME", sb.join("xdg/state"))
        .env("XDG_DATA_HOME", sb.join("xdg/data"))
        .env("XDG_CONFIG_HOME", sb.join("xdg/config"))
        .env("XDG_CACHE_HOME", sb.join("xdg/cache"))
        .env("HARNESS_USAGE_DIR", sb.join("usage"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(s) = session {
        cmd.env("CLAUDE_CODE_SESSION_ID", s);
    }
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn gate");
    {
        use std::io::Write;
        let mut si = child.stdin.take().unwrap();
        let _ = si.write_all(stdin_payload.as_bytes());
    }
    Run {
        out: child.wait_with_output().unwrap(),
    }
}

/// Same, but fd 0 is a DIRECTORY so read(2) fails with EISDIR.
pub fn run_unreadable_stdin(
    sb: &Path,
    exe: &Path,
    args: &[&str],
    cwd: &Path,
    session: Option<&str>,
) -> Run {
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .args(args)
        .current_dir(cwd)
        .env("HOME", sb.join("home"))
        .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
        .env("TMPDIR", std::env::temp_dir())
        .env("XDG_STATE_HOME", sb.join("xdg/state"))
        .env("XDG_DATA_HOME", sb.join("xdg/data"))
        .env("XDG_CONFIG_HOME", sb.join("xdg/config"))
        .env("XDG_CACHE_HOME", sb.join("xdg/cache"))
        .env("HARNESS_USAGE_DIR", sb.join("usage"))
        .stdin(Stdio::from(std::fs::File::open(cwd).unwrap()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(s) = session {
        cmd.env("CLAUDE_CODE_SESSION_ID", s);
    }
    Run {
        out: cmd.spawn().unwrap().wait_with_output().unwrap(),
    }
}

pub const VERDICT_OUTCOMES: &[&str] = &["allow", "deny", "ask", "block"];

pub fn is_verdict(v: &Value) -> bool {
    v["outcome"]
        .as_str()
        .is_some_and(|o| VERDICT_OUTCOMES.contains(&o))
}

pub fn verdicts<'a>(lines: &'a [Value], name: &str) -> Vec<&'a Value> {
    lines
        .iter()
        .filter(|v| is_verdict(v) && v["name"] == name)
        .collect()
}

pub fn modelguard_payload(cwd: Option<&str>, model: Option<&str>) -> String {
    let mut ti = serde_json::json!({"subagent_type": "Explore"});
    if let Some(m) = model {
        ti["subagent_type"] = Value::String("general-purpose".into());
        ti["model"] = Value::String(m.into());
    }
    let mut p = serde_json::json!({
        "session_id": "dodc3-sess",
        "hook_event_name": "PreToolUse",
        "tool_name": "Agent",
        "tool_input": ti,
    });
    if let Some(c) = cwd {
        p["cwd"] = Value::String(c.into());
    }
    p.to_string()
}

/// Run `modelguard gate` once (allow-shaped payload unless `model` is set).
pub fn run_modelguard(
    sb: &Path,
    proc_cwd: &Path,
    payload_cwd: Option<&str>,
    model: Option<&str>,
) -> Run {
    let exe = bin("modelguard", "modelguard");
    let r = run_in(
        sb,
        &exe,
        &["gate"],
        proc_cwd,
        &modelguard_payload(payload_cwd, model),
        Some("dodc3-sess"),
        &[],
    );
    assert_eq!(
        r.code(),
        Some(0),
        "modelguard exit: {} / {}",
        r.stdout(),
        r.stderr()
    );
    r
}

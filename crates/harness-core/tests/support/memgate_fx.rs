#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Shared black-box fixture for the memgate acceptance tests (spec
//! harness-memgate, 2026-12-13). These tests are written by an agent other
//! than the memgate implementer (CLAUDE.md s2(a)).
//!
//! The `memgate` crate is built on demand with `cargo build -p memgate --bin
//! memgate`; a build failure (crate missing, compile error) PANICS, i.e. every
//! test using [`memgate_bin`] fails. That is the RED before implementation.
//!
//! DOES NOT PROVE: panic injection (no named seam exists), `HOME` unresolvable
//! (the `dirs` fallback is platform dependent), real Claude Code rewriting a
//! memory file (A4 / R12 live observation), docstring honesty (R11).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

pub const LIMIT: usize = 10240;

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("workspace root")
}

/// Build memgate once per test binary and return the executable path.
pub fn memgate_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let out = Command::new(cargo)
            .arg("build")
            .arg("--manifest-path")
            .arg(workspace_root().join("Cargo.toml"))
            .args(["-p", "memgate", "--bin", "memgate", "--message-format=json"])
            .stdin(Stdio::null())
            .output()
            .expect("spawn cargo build -p memgate");
        assert!(
            out.status.success(),
            "cargo build -p memgate --bin memgate FAILED ({:?}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let mut found: Option<PathBuf> = None;
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if v["reason"] == "compiler-artifact" && v["target"]["name"] == "memgate" {
                if let Some(e) = v["executable"].as_str() {
                    found = Some(PathBuf::from(e));
                }
            }
        }
        found.expect("cargo build produced no memgate executable")
    })
}

pub struct Fx {
    pub base: PathBuf,
    pub home: PathBuf,
    /// Main working tree of the fixture repo (slug source).
    pub repo: PathBuf,
    pub slug: String,
    /// `<home>/.claude/projects/<slug>/memory`
    pub mem: PathBuf,
    /// Usage-log dir handed to memgate via HARNESS_USAGE_DIR.
    pub usage: PathBuf,
    locked: RefCell<Vec<PathBuf>>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        for p in self.locked.borrow().iter() {
            let mode = if p.is_dir() { 0o755 } else { 0o644 };
            let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode));
        }
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

pub fn slug_of(p: &Path) -> String {
    p.to_string_lossy().replace(['/', '.'], "-")
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

pub fn write(p: &Path, s: &str) {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(p, s).unwrap();
}

impl Fx {
    /// A throwaway HOME, a git repo (with docs / crates / scripts / .backlog
    /// fixtures and one commit) and the matching empty memory dir.
    pub fn new(tag: &str) -> Fx {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let raw = std::env::temp_dir().join(format!(
            "memgate-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&raw);
        std::fs::create_dir_all(&raw).unwrap();
        let base = raw.canonicalize().unwrap();
        let home = base.join("home");
        let repo = base.join("repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        write(&repo.join("docs/GLOSSARY.md"), "# g\n");
        write(&repo.join("docs/x.md"), "# x\n");
        write(&repo.join("docs/rulings.md"), "# r\n");
        write(
            &repo.join("crates/modelguard/src/main.rs"),
            "l1\nl2\nl3\nl4\nl5\n",
        );
        write(&repo.join("scripts/check-worktree-isolation.py"), "#!x\n");
        write(
            &repo.join(".backlog/tasks.toml"),
            "[[task]]\nid = \"cf02732d\"\ntitle = \"t\"\n",
        );
        write(
            &repo.join(".backlog/tasks.done.toml"),
            "[[task]]\nid = \"d0de1234\"\ntitle = \"t\"\n",
        );
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        let slug = slug_of(&repo);
        let mem = home.join(".claude/projects").join(&slug).join("memory");
        std::fs::create_dir_all(&mem).unwrap();
        let usage = base.join("usage");
        Fx {
            base,
            home,
            repo,
            slug,
            mem,
            usage,
            locked: RefCell::new(Vec::new()),
        }
    }

    pub fn m(&self, name: &str) -> String {
        self.mem.join(name).to_string_lossy().into_owned()
    }

    /// Put a file into the memory dir (setup, not a gated write).
    pub fn seed(&self, name: &str, content: &str) {
        write(&self.mem.join(name), content);
    }

    /// Memory dir of a different project slug (for slug-mismatch cases).
    pub fn other_mem(&self) -> PathBuf {
        let d = self
            .home
            .join(".claude/projects/-some-other-project/memory");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Total bytes in the memory dir (files only; fixture has no symlinks).
    pub fn total(&self) -> usize {
        fn walk(d: &Path) -> usize {
            let mut t = 0;
            for e in std::fs::read_dir(d).unwrap() {
                let e = e.unwrap();
                let md = std::fs::symlink_metadata(e.path()).unwrap();
                if md.is_dir() {
                    t += walk(&e.path());
                } else {
                    t += md.len() as usize;
                }
            }
            t
        }
        walk(&self.mem)
    }

    pub fn chmod(&self, p: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        self.locked.borrow_mut().push(p.to_path_buf());
    }

    pub fn run_raw_env(
        &self,
        stdin: &str,
        cwd: &Path,
        usage: Option<&Path>,
    ) -> (Option<i32>, String, String) {
        use std::io::Write;
        let mut cmd = Command::new(memgate_bin());
        cmd.arg("gate")
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("CLAUDE_CODE_SESSION_ID", "memgate-acceptance")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(u) = usage {
            cmd.env("HARNESS_USAGE_DIR", u);
        }
        let mut child = cmd.spawn().expect("spawn memgate");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// Run the gate for `tool` / `input` with cwd = the fixture repo.
    pub fn run(&self, tool: &str, input: serde_json::Value) -> V {
        self.run_in(&self.repo, tool, input)
    }

    pub fn run_in(&self, cwd: &Path, tool: &str, input: serde_json::Value) -> V {
        let p = serde_json::json!({
            "session_id": "memgate-acceptance",
            "cwd": cwd,
            "hook_event_name": "PreToolUse",
            "tool_name": tool,
            "tool_input": input,
        });
        self.run_payload(cwd, &p.to_string(), Some(&self.usage))
    }

    pub fn run_payload(&self, cwd: &Path, stdin: &str, usage: Option<&Path>) -> V {
        let (code, stdout, stderr) = self.run_raw_env(stdin, cwd, usage);
        V::parse(code, &stdout, &stderr)
    }

    pub fn write(&self, path: &str, content: &str) -> V {
        self.run(
            "Write",
            serde_json::json!({"file_path": path, "content": content}),
        )
    }

    pub fn write_mem(&self, name: &str, content: &str) -> V {
        self.write(&self.m(name), content)
    }

    pub fn edit_mem(&self, name: &str, old: &str, new: &str) -> V {
        self.run(
            "Edit",
            serde_json::json!({"file_path": self.m(name), "old_string": old, "new_string": new}),
        )
    }

    /// Verdict lines memgate itself wrote to the usage log (allow/deny/ask).
    pub fn verdict_lines(&self) -> Vec<serde_json::Value> {
        verdict_lines_in(&self.usage)
    }
}

pub fn verdict_lines_in(dir: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        for l in text.lines() {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
                let oc = v["outcome"].as_str().unwrap_or("");
                if v["name"] == "memgate" && matches!(oc, "allow" | "deny" | "ask") {
                    out.push(v);
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone)]
pub enum V {
    /// exit 0, nothing on stdout (judged out of scope, or silent allow).
    Silent,
    Allow,
    Deny(String),
    Ask(String),
    /// exit 2 (the fail-closed panic barrier / explicit block).
    Exit2(String),
    Other(String),
}

impl V {
    pub fn parse(code: Option<i32>, stdout: &str, stderr: &str) -> V {
        if code == Some(2) {
            return V::Exit2(stderr.to_string());
        }
        if code != Some(0) {
            return V::Other(format!("exit {code:?} stdout={stdout} stderr={stderr}"));
        }
        if stdout.trim().is_empty() {
            return V::Silent;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(stdout.trim()) else {
            return V::Other(format!("non-JSON stdout: {stdout}"));
        };
        let h = &v["hookSpecificOutput"];
        let reason = h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string();
        match h["permissionDecision"].as_str() {
            Some("allow") => V::Allow,
            Some("deny") => V::Deny(reason),
            Some("ask") => V::Ask(reason),
            _ => V::Other(format!("unrecognised stdout: {stdout}")),
        }
    }

    pub fn is_allow(&self) -> bool {
        matches!(self, V::Silent | V::Allow)
    }
    pub fn is_deny(&self) -> bool {
        matches!(self, V::Deny(_))
    }
    pub fn is_ask(&self) -> bool {
        matches!(self, V::Ask(_))
    }
    /// deny, or exit 2 (both are restrictive blocks)
    pub fn is_block(&self) -> bool {
        matches!(self, V::Deny(_) | V::Exit2(_))
    }
    pub fn reason(&self) -> String {
        match self {
            V::Deny(r) | V::Ask(r) | V::Exit2(r) | V::Other(r) => r.clone(),
            _ => String::new(),
        }
    }
}

/// A conforming memory file whose single classification is `by`
/// (`enforced_by: <by>` under `metadata:`).
pub fn classified(by: &str) -> String {
    format!("---\nname: t\ndescription: d\nmetadata:\n  type: feedback\n  enforced_by: {by}\n---\nbody\n")
}

/// Frontmatter with arbitrary extra `metadata:` lines (each already indented
/// by two spaces and newline-terminated).
pub fn with_meta(meta_lines: &str) -> String {
    format!("---\nname: t\ndescription: d\nmetadata:\n  type: feedback\n{meta_lines}---\nbody\n")
}

/// `classified("doc docs/GLOSSARY.md")` padded with a trailing body so the
/// whole content is exactly `n` bytes.
pub fn classified_sized(n: usize) -> String {
    let base = classified("doc docs/GLOSSARY.md");
    assert!(n >= base.len(), "n too small for a classified file");
    let mut s = base;
    s.push_str(&"x".repeat(n - s.len()));
    assert_eq!(s.len(), n);
    s
}

pub fn assert_allow(v: &V, what: &str) {
    assert!(v.is_allow(), "{what}: want allow, got {v:?}");
}

pub fn assert_deny(v: &V, what: &str) {
    assert!(v.is_deny(), "{what}: want deny, got {v:?}");
}

pub fn assert_ask(v: &V, what: &str) {
    assert!(v.is_ask(), "{what}: want ask, got {v:?}");
}

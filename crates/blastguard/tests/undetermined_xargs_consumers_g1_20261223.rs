#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 2b40 G1 (CLAUDE.md section 3, fail-open): an undetermined feed
//! (`ls | ...`) into a recursive remover via parallel / `|&` / subshell /
//! group / absolute path / gxargs is Allow, although `ls | xargs rm -rf`
//! is Deny (ruling 2026-12-23).
//! Oracle: real hook stdout permissionDecision == deny per attack row.
//! Controls: harmless piped scripts stay allow.
//!
//! DOES NOT PROVE: reason text; other launchers; other shells/flags; that
//! mode (main vs subagent) matter beyond the two driven.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    tmp: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.base.join("src").join("proj")
    }
    fn tmpdir(&self) -> PathBuf {
        self.base.join("tmpdir")
    }
    fn git(&self, dir: &Path, args: &[&str]) {
        let mut cmd = git_env::pinned(dir);
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.home());
        let out =
            bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(
            out.status.success(),
            "fixture git {args:?} in {} failed: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("pipedstdin-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-pipedstdin-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home").join(".cache"),
        base.join("src").join("proj"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base, tmp };
    let repo = fx.repo();
    write(&repo.join("README.md"), "x\n");
    write(&repo.join(".claude").join("settings.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    fx
}

struct Out {
    stdout: String,
    code: Option<i32>,
    decision: String,
}

fn run_hook(fx: &Fx, command: &str, subagent: bool) -> Out {
    let mut p = serde_json::json!({
        "session_id": "pipedstdin-n1-20261223",
        "cwd": fx.repo(),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", fx.home())
        .env("TMPDIR", fx.tmpdir())
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", fx.repo())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(fx.repo())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let decision = if stdout.trim().is_empty() {
        "<EMPTY>".to_string()
    } else {
        let v: serde_json::Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("stdout for {command:?} not JSON ({e}): {stdout:?}"));
        v["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap_or("?")
            .to_string()
    };
    Out {
        stdout,
        code: out.status.code(),
        decision,
    }
}

fn denied(tag: &str, cmds: &[&str]) -> Vec<String> {
    let fx = fixture(tag);
    let mut bad = Vec::new();
    for c in cmds {
        for sub in [false, true] {
            let o = run_hook(&fx, c, sub);
            if o.decision != "deny" {
                bad.push(format!(
                    "{c:?} sub={sub}: {} code={:?} {:?}",
                    o.decision, o.code, o.stdout
                ));
            }
        }
    }
    bad
}

/// Anchor: the plain twin is Deny today (measured 2026-12-23).
#[test]
fn g1_anchor_plain_xargs_is_deny() {
    let bad = denied("anchor", &["ls | xargs rm -rf"]);
    assert!(bad.is_empty(), "anchor not deny:\n{}", bad.join("\n"));
}

/// G1 (ruling 2026-12-23 "target undetermined recursive delete only Deny"):
/// an undetermined feed into a recursive remover through another consumer
/// spelling is Allow (empty hook output) today.
#[test]
fn g1_undetermined_feed_into_recursive_remover_is_deny() {
    let bad = denied(
        "g1",
        &[
            "ls | parallel rm -rf",
            "ls |& xargs rm -rf",
            "ls | (xargs rm -rf)",
            "ls | { xargs rm -rf; }",
            "ls | /usr/bin/xargs rm -rf",
            "ls | gxargs rm -rf",
        ],
    );
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn g1_controls_stay_allow() {
    let fx = fixture("ctl");
    for c in ["ls | parallel wc -l", "echo a | xargs rm -rf"] {
        for sub in [false, true] {
            let o = run_hook(&fx, c, sub);
            assert!(
                o.decision == "allow" || o.decision == "<EMPTY>",
                "control {c:?} sub={sub}: {} {:?}",
                o.decision,
                o.stdout
            );
            assert_eq!(o.code, Some(0));
        }
    }
}

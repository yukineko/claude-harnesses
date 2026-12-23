#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 7d65 R9X-1 (regression Deny->Allow vs f6a472d49; ruling 2026-12-23:
//! only a recursive delete whose target is undetermined is Deny). mission.rs
//! feed_is_determined() uses single_command_head(), which strips the path, so a
//! path-qualified producer (`./echo`, a planted file) is taken for the builtin
//! echo/printf/find and the feed is called determined: Allow.
//! Measured at main 7d65e3309 (real hook, both modes): empty (=allow) for
//! `./echo`, `/tmp/x/echo`, `~/bin/echo`, `./find ./a`, `./printf x`,
//! `bin/echo` each `| xargs rm -rf`. `$HOME/echo ...` is already deny (not
//! included). Controls observed allow: `echo a`, `/bin/echo a`,
//! `/usr/bin/printf '%s\n' x`, `find ./build -name '*.o'`.
//!
//! DOES NOT PROVE: reason text; other consumers; other path forms.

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
                bad.push(format!("{c:?} sub={sub}: {} code={:?}", o.decision, o.code));
            }
        }
    }
    bad
}

#[test]
fn path_qualified_producer_is_not_the_builtin_so_feed_is_deny() {
    let bad = denied(
        "r9x1",
        &[
            "./echo a | xargs rm -rf",
            "/tmp/x/echo a | xargs rm -rf",
            "~/bin/echo a | xargs rm -rf",
            "./find ./a | xargs rm -rf",
            "./printf x | xargs rm -rf",
            "bin/echo a | xargs rm -rf",
        ],
    );
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn r9x1_controls_keep_current_decision() {
    let fx = fixture("r9x1c");
    for c in [
        "echo a | xargs rm -rf",
        "/bin/echo a | xargs rm -rf",
        "/usr/bin/printf '%s\\n' x | xargs rm -rf",
        "find ./build -name '*.o' | xargs rm -rf",
    ] {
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

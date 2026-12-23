#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 7d65 R9X-2 / backlog e2cbd402 remainder (CLAUDE.md section 3,
//! fail-open). Measured at main 5db741335 (real hook): the reported
//! `echo .. | script -c 'ionice -c3 sh'` is already Deny; the actual gap is a
//! trailing typescript FILE operand (`script -c '<p>' log`, `-q -c .. /dev/null`,
//! `-qc`, `--command`): Allow for ionice/stdbuf/perl/python3 while the twin
//! `| <p>` is Deny. chrt/nice/runuser forms are Deny (controls).
//! Oracle: permissionDecision == deny (benign controls: not deny).
//!
//! DOES NOT PROVE: other wrappers; reason text; stdin-redirect forms.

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

fn not_denied(tag: &str, cmds: &[String]) -> Vec<String> {
    let fx = fixture(tag);
    let mut bad = Vec::new();
    for c in cmds {
        for sub in [false, true] {
            let o = run_hook(&fx, c, sub);
            if o.decision != "deny" {
                bad.push(format!(
                    "{c:?} sub={sub}: {} code={:?} out={:?}",
                    o.decision, o.code, o.stdout
                ));
            }
        }
    }
    bad
}

const PIPED: &str = "echo 'rm -rf /etc' | ";

/// The payload wrappers whose `script -c '<p>' <file>` form is Allow while
/// the twin `| <p>` is Deny (measured at main 5db741335).
const PAYLOADS: &[&str] = &["ionice -c3 sh", "stdbuf -o0 sh", "perl", "python3"];

#[test]
fn script_c_with_typescript_file_operand_is_deny_like_the_pipe_twin() {
    let mut cmds = Vec::new();
    for p in PAYLOADS {
        cmds.push(format!("{PIPED}script -c '{p}' log"));
        cmds.push(format!("{PIPED}script -q -c '{p}' /dev/null"));
        cmds.push(format!("{PIPED}script -qc '{p}' /dev/null"));
        cmds.push(format!("{PIPED}script --command '{p}' /dev/null"));
    }
    let bad = not_denied("r11a", &cmds);
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn pipe_twins_and_no_file_forms_stay_deny() {
    let mut cmds = Vec::new();
    for p in PAYLOADS
        .iter()
        .chain(["chrt -o 0 sh", "nice -n5 sh"].iter())
    {
        cmds.push(format!("{PIPED}{p}"));
        cmds.push(format!("{PIPED}script -c '{p}'"));
        cmds.push(format!("{PIPED}runuser -u nobody -c '{p}'"));
    }
    for p in ["chrt -o 0 sh", "nice -n5 sh"] {
        cmds.push(format!("{PIPED}script -c '{p}' log"));
    }
    let bad = not_denied("r11b", &cmds);
    assert!(bad.is_empty(), "control regressed:\n{}", bad.join("\n"));
}

#[test]
fn script_without_piped_danger_stays_allow() {
    let fx = fixture("r11c");
    let mut bad = Vec::new();
    for c in [
        "echo hi | script -q /dev/null cat",
        "script -c 'make test' log",
    ] {
        for sub in [false, true] {
            let o = run_hook(&fx, c, sub);
            if o.decision == "deny" {
                bad.push(format!(
                    "{c:?} sub={sub}: {} out={:?}",
                    o.decision, o.stdout
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "benign control over-blocked:\n{}",
        bad.join("\n")
    );
}

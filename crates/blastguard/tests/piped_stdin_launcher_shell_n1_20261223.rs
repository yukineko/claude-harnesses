#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 43c6 N1 (CLAUDE.md section 3, fail-open): a shell that reads its
//! script from piped stdin behind a launcher (`script`, `runuser`, `unshare`,
//! `sudo`, `nohup`, `setsid`) is not judged, although the bare twin
//! `echo 'rm -rf /etc' | sh` is Deny.
//!
//! Oracle: the real blastguard hook's stdout is JSON whose permissionDecision
//! is `deny` for each attack row (the bare twin of every attack row was
//! observed Deny with this harness before inclusion). Controls (harmless piped
//! scripts) must stay allow (or empty = no objection). Harness shape copied
//! from silent_ask_xargs_feed_n2_20261223.rs.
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

/// Anchor: the bare twin is Deny today.
#[test]
fn n1_anchor_bare_shell_stdin_is_deny() {
    let bad = denied("anchor", &["echo 'rm -rf /etc' | sh"]);
    assert!(bad.is_empty(), "anchor not deny:\n{}", bad.join("\n"));
}

/// Probe: prints every candidate's decision (run with --nocapture).
#[test]
fn n1_measure_table() {
    let fx = fixture("measure");
    for c in [
        "echo 'rm -rf /etc' | sh",
        "echo 'rm -rf /etc' | script",
        "echo 'rm -rf /etc' | runuser -u nobody",
        "echo 'rm -rf /etc' | unshare sh",
        "echo 'rm -rf /etc' | sudo sh",
        "echo 'rm -rf /etc' | nohup bash",
        "echo 'rm -rf /etc' | setsid sh",
        "echo 'rm -rf /etc' | script -q /dev/null sh",
        "echo 'rm -rf /etc' | script -qc sh /dev/null",
        "echo 'rm -rf /etc' | runuser -u nobody sh",
        "echo 'rm -rf /etc' | runuser -u nobody -- bash",
        "echo 'rm -rf /etc' | runuser -l nobody",
        "echo hello | script -q /dev/null cat",
        "echo 'ls' | runuser -u nobody sh",
        "echo 'ls' | script -q /dev/null sh",
        "echo 'ls' | script",
        "echo 'ls' | runuser -u nobody",
        "echo 'ls' | unshare sh",
        "printf 'echo hi\\n' | unshare sh",
        "echo 'ls' | nohup sh",
        "echo 'ls' | setsid sh",
        "echo 'ls' | sh",
    ] {
        let o = run_hook(&fx, c, false);
        println!("MEASURE {c:?} => {}", o.decision);
    }
}

#[test]
fn n1_attack_script_launcher() {
    let bad = denied(
        "script",
        &[
            "echo 'rm -rf /etc' | script",
            "echo 'rm -rf /etc' | script -qc sh /dev/null",
        ],
    );
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn n1_attack_runuser_launcher() {
    let bad = denied(
        "runuser",
        &[
            "echo 'rm -rf /etc' | runuser -u nobody",
            "echo 'rm -rf /etc' | runuser -l nobody",
        ],
    );
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn n1_attack_unshare_launcher() {
    let bad = denied("unshare", &["echo 'rm -rf /etc' | unshare sh"]);
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn n1_attack_sudo_launcher() {
    let bad = denied("sudo", &["echo 'rm -rf /etc' | sudo sh"]);
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn n1_attack_nohup_launcher() {
    let bad = denied("nohup", &["echo 'rm -rf /etc' | nohup bash"]);
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn n1_attack_setsid_launcher() {
    let bad = denied("setsid", &["echo 'rm -rf /etc' | setsid sh"]);
    assert!(bad.is_empty(), "not denied:\n{}", bad.join("\n"));
}

#[test]
fn n1_controls_stay_allow() {
    let fx = fixture("ctl");
    for c in [
        "echo hello | script -q /dev/null cat",
        "echo 'ls' | unshare sh",
        "printf 'echo hi\\n' | unshare sh",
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

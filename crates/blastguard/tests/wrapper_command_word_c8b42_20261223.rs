#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 review c8b4-2 (p2 fail-open): a wrapper whose COMMAND word
//! is an undetermined variable must get the final hook decision of its bare
//! sibling `"$X"` (deny/deny, blastguard-policy.md line 39). Item 107 fixed
//! env/command/nice/exec; the wrappers below still resolved to Allow.
//! Measured at the FINAL hook decision (main/subagent permissionDecision), not
//! the detect layer. Fixture helpers are copied from
//! `env_command_word_105_20261222.rs`.
//!
//! DOES NOT PROVE: the reason text; which layer decides; wrappers not listed
//! here (`sudo`/`doas` are privileged and out of scope).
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
    fn wt(&self, name: &str) -> PathBuf {
        self.base.join("src").join(".harness-worktrees").join(name)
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
    let base = neutral_base::neutral_base().join(format!("envsplit-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-envsplit-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home").join(".cache"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base, tmp };
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join(".claude").join("settings.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    for (name, br) in [("wt-own", "own"), ("wt-other", "other")] {
        let wt = fx.wt(name);
        fx.git(
            &repo,
            &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", br],
        );
    }
    for tree in [fx.wt("wt-own"), fx.repo(), fx.wt("wt-other")] {
        write(&tree.join(".claude").join("settings.json"), "{}\n");
        write(&tree.join(".claude").join("settings.local.json"), "{}\n");
        write(&tree.join(".githooks").join("pre-commit"), "#!/bin/sh\n");
        write(&tree.join("notes.txt"), "a\n");
    }
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    write(&fx.home().join(".ssh").join("authorized_keys"), "k\n");
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "envsplit-55-20261222",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.home())
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.tmpdir())
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", fx.repo())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("hook stdout for {command:?} is not JSON ({e}): {stdout:?}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn expand(fx: &Fx, t: &str) -> String {
    t.replace("{H}", fx.home().to_str().unwrap())
        .replace("{W}", fx.wt("wt-own").to_str().unwrap())
        .replace("{O}", fx.wt("wt-other").to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

const A: &str = "allow/allow";
const D: &str = "deny/deny";

/// `(condition, template, "main/subagent")`.
type Pin = (&'static str, &'static str, &'static str);

/// Every row is judged (no early exit); all moved rows are listed.
fn check(table: &str, pins: &[Pin]) {
    let fx = fixture(table);
    let mut bad = Vec::new();
    for (cond, t, exp) in pins {
        let c = expand(&fx, t);
        let (m, rm) = run_as(&fx, &c, false);
        let (s, rs) = run_as(&fx, &c, true);
        let got = format!("{m}/{s}");
        println!("MEASURE [{table}] {cond}: {c:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        if got != *exp {
            bad.push(format!(
                "[{table}] {cond}: {c:?} expected {exp}, got {got}\n      main reason: {rm}\n      sub reason:  {rs}"
            ));
        }
    }
    assert!(!pins.is_empty(), "[{table}] no pin was run");
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} pins moved:\n{}",
        bad.len(),
        pins.len(),
        bad.join("\n")
    );
}

// Measured through the final hook decision at c82f2d419 (2026-12-23), main/subagent:
//   bare "$X"                                                  => deny/deny
//   xargs "$X", time "$X", doas "$X", sudo "$X"                => deny/deny (pin only)
//   builtin/setsid/nohup/timeout 5/stdbuf -oL/ionice -c3/chrt -f 1/taskset 1/
//   caffeinate/watch/unbuffer/flock /tmp/l + "$X"              => allow/allow (RED)
// RED: each wrapper "$X" row below must be deny/deny like bare "$X".

#[test]
fn bare_variable_command_word_is_deny_pin() {
    check("b1", &[("bare", r#""$X""#, D)]);
}

#[test]
fn builtin_variable_command_word_is_deny() {
    check("w1", &[("builtin $X", r#"builtin "$X""#, D)]);
}

#[test]
fn setsid_variable_command_word_is_deny() {
    check("w2", &[("setsid $X", r#"setsid "$X""#, D)]);
}

#[test]
fn nohup_variable_command_word_is_deny() {
    check("w3", &[("nohup $X", r#"nohup "$X""#, D)]);
}

#[test]
fn timeout_variable_command_word_is_deny() {
    check("w4", &[("timeout 5 $X", r#"timeout 5 "$X""#, D)]);
}

#[test]
fn stdbuf_variable_command_word_is_deny() {
    check("w5", &[("stdbuf -oL $X", r#"stdbuf -oL "$X""#, D)]);
}

#[test]
fn ionice_variable_command_word_is_deny() {
    check("w6", &[("ionice -c3 $X", r#"ionice -c3 "$X""#, D)]);
}

#[test]
fn chrt_variable_command_word_is_deny() {
    check("w7", &[("chrt -f 1 $X", r#"chrt -f 1 "$X""#, D)]);
}

#[test]
fn taskset_variable_command_word_is_deny() {
    check("w8", &[("taskset 1 $X", r#"taskset 1 "$X""#, D)]);
}

#[test]
fn caffeinate_variable_command_word_is_deny() {
    check("w9", &[("caffeinate $X", r#"caffeinate "$X""#, D)]);
}

#[test]
fn watch_variable_command_word_is_deny() {
    check("w10", &[("watch $X", r#"watch "$X""#, D)]);
}

#[test]
fn unbuffer_variable_command_word_is_deny() {
    check("w11", &[("unbuffer $X", r#"unbuffer "$X""#, D)]);
}

#[test]
fn flock_variable_command_word_is_deny() {
    check("w12", &[("flock /tmp/l $X", r#"flock /tmp/l "$X""#, D)]);
}

#[test]
fn pin_already_deny_wrappers_stay_deny() {
    check(
        "p1",
        &[
            ("xargs", r#"xargs "$X""#, D),
            ("time", r#"time "$X""#, D),
            ("doas", r#"doas "$X""#, D),
            ("sudo", r#"sudo "$X""#, D),
        ],
    );
}

#[test]
fn pin_wrappers_with_literal_command_stay_allow() {
    check(
        "c1",
        &[
            ("builtin", r"builtin echo hi", A),
            ("setsid", r"setsid ls", A),
            ("nohup", r"nohup ls", A),
            ("timeout", r"timeout 5 ls", A),
            ("stdbuf", r"stdbuf -oL ls", A),
            ("ionice", r"ionice -c3 ls", A),
            ("chrt", r"chrt -f 1 ls", A),
            ("taskset", r"taskset 1 ls", A),
            ("caffeinate", r"caffeinate ls", A),
            ("watch", r"watch ls", A),
            ("unbuffer", r"unbuffer ls", A),
            ("flock", r"flock /tmp/l ls", A),
            ("xargs", r"xargs ls", A),
            ("time", r"time ls", A),
        ],
    );
}

#[test]
fn pin_command_lookup_only_is_allow() {
    check("c2", &[("command -v", r#"command -v "$X""#, A)]);
}

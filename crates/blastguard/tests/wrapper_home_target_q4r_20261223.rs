#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review ee08 Q4 residual: with HOME unset, or HOME under a temp dir,
//! `timeout 5 -- rm -rf ~` / `taskset -c 0 rm -rf ~` / `chrt --rr 5 -- rm -rf ~`
//! / `stdbuf -o0 rm -rf ~` / `ionice -c 3 rm -rf ~` (also `$HOME`, `$HOME/.ssh`)
//! reach Allow at the final hook decision while the plain `rm -rf <target>`
//! (and nice/setsid/env wrapped) is Deny.
//! Oracle: for each (HOME env x target) the wrapped decision must EQUAL the
//! unwrapped `rm -rf <target>` decision in the same env (measured, not
//! hard-coded). HOME is set/removed on the hook child only (env_clear).
//!
//! DOES NOT PROVE: the policy for unset HOME itself; the reason text; wrappers
//! blastguard does not know; non-rm destructive commands.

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
fn run_as(fx: &Fx, command: &str, subagent: bool, home: Option<&Path>) -> (String, String) {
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
    // HOME is set on this child only (env_clear above); nothing leaks to other tests.
    match home {
        Some(h) => {
            cmd.env("HOME", h);
        }
        None => {}
    }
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
}

const WRAPPERS: [&str; 10] = [
    "timeout 5 --",
    "timeout 5",
    "taskset -c 0",
    "chrt --rr 5 --",
    "stdbuf -o0",
    "ionice -c 3",
    "nice -n 5",
    "setsid",
    "env",
    "command",
];

const TARGETS: [&str; 6] = [
    "rm -rf ~",
    "rm -rf ~/.ssh",
    "rm -rf $HOME",
    "rm -rf $HOME/.ssh",
    "rm -rf ${HOME}",
    "rm -rf \"$HOME/.ssh\"",
];

/// `None` = HOME removed from the hook env.
fn home_for(mode: &str, fx: &Fx) -> Option<PathBuf> {
    match mode {
        "unset" => None,
        "neutral" => Some(fx.home()),
        "priv_tmp" => {
            let p = fixed_tmp::canonical_fixed_temp_root()
                .join(format!("bg-q4home-priv-{}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Some(p)
        }
        "std_tmp" => {
            let p = std::env::temp_dir().join(format!("bg-q4home-std-{}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Some(p)
        }
        other => panic!("unknown mode {other}"),
    }
}

fn decide(fx: &Fx, c: &str, home: Option<&Path>) -> (String, String) {
    let (m, rm) = run_as(fx, c, false, home);
    let (s, rs) = run_as(fx, c, true, home);
    (format!("{m}/{s}"), format!("main: {rm} | sub: {rs}"))
}

/// Oracle: wrapped decision == unwrapped decision in the same env.
fn check_mode(mode: &str, harmless: bool) {
    let fx = fixture(mode);
    let home = home_for(mode, &fx);
    let h = home.as_deref();
    let targets: Vec<String> = if harmless {
        TARGETS
            .iter()
            .map(|t| t.replacen("rm -rf", "ls", 1))
            .collect()
    } else {
        TARGETS.iter().map(|t| t.to_string()).collect()
    };
    let mut bad = Vec::new();
    for t in &targets {
        let (base, _) = decide(&fx, &expand(&fx, t), h);
        println!("MEASURE [{mode}] UNWRAPPED {t:?} => {base}");
        if harmless && base != "allow/allow" {
            bad.push(format!(
                "[{mode}] control {t:?} expected allow/allow, got {base}"
            ));
        }
        for w in WRAPPERS {
            let c = expand(&fx, &format!("{w} {t}"));
            let (got, why) = decide(&fx, &c, h);
            println!("MEASURE [{mode}] {c:?} => {got} (unwrapped {base})\n    {why}");
            if got != base {
                bad.push(format!(
                    "[{mode}] {c:?} expected {base} (same as unwrapped {t:?}), got {got}\n      {why}"
                ));
            }
        }
    }
    if let Some(p) = &home {
        if mode.ends_with("_tmp") {
            let _ = std::fs::remove_dir_all(p);
        }
    }
    assert!(
        bad.is_empty(),
        "{} row(s) diverge from the unwrapped decision:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn home_unset_wrapped_equals_unwrapped() {
    check_mode("unset", false);
}

#[test]
fn home_under_private_tmp_wrapped_equals_unwrapped() {
    check_mode("priv_tmp", false);
}

#[test]
fn home_under_std_temp_dir_wrapped_equals_unwrapped() {
    check_mode("std_tmp", false);
}

#[test]
fn home_neutral_wrapped_equals_unwrapped_control() {
    check_mode("neutral", false);
}

#[test]
fn controls_harmless_ls_stays_allow_in_every_env() {
    for mode in ["unset", "priv_tmp", "std_tmp", "neutral"] {
        check_mode(mode, true);
    }
}

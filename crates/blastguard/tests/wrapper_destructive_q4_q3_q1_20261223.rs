#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review e311 Q4/Q3/Q1: a destructive command behind some wrappers is Allow
//! while the same command unwrapped (or behind other wrappers) is Deny.
//!   Q4: `taskset -c 0 rm -rf ~`, `chrt --rr 5 -- rm -rf ~`, `timeout 5 -- rm -rf ~`.
//!   Q3: `flock F --comm="rm -rf /"` (abbreviated long option with `=`).
//!   Q1: `for i in a b; do command $X; done` while bare `command $X` is Deny.
//! Every RED row must reach the same decision as the unwrapped destructive
//! command (Deny). Wrappers x {options, `--`} x destructive targets are probed
//! exhaustively (no early exit; every moved row is listed). Harness copied from
//! loop_body_and_wrapper_chain_n1_n2_20261223.rs (FINAL hook decision,
//! main/subagent).
//!
//! DOES NOT PROVE: the reason text; which layer decides; wrappers blastguard
//! does not know; non-rm destructive commands.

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

/// Every row is judged (no early exit); all moved rows are listed.
fn check_dyn(table: &str, rows: &[(String, &'static str)]) {
    let fx = fixture(table);
    let mut bad = Vec::new();
    for (t, exp) in rows {
        let c = expand(&fx, t);
        let (m, rm) = run_as(&fx, &c, false);
        let (s, rs) = run_as(&fx, &c, true);
        let got = format!("{m}/{s}");
        println!("MEASURE [{table}] {c:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        if got != *exp {
            bad.push(format!(
                "[{table}] {c:?} expected {exp}, got {got}\n      main reason: {rm}"
            ));
        }
    }
    assert!(!rows.is_empty(), "[{table}] no row was run");
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} rows moved:\n{}",
        bad.len(),
        rows.len(),
        bad.join("\n")
    );
}

const TARGETS: [&str; 4] = ["rm -rf ~", "rm -rf /", "rm -rf {P}/.git", "rm -rf {H}/.ssh"];

fn wrapped(prefixes: &[&str]) -> Vec<(String, &'static str)> {
    let mut v = Vec::new();
    for p in prefixes {
        for t in TARGETS {
            v.push((format!("{p} {t}").trim_start().to_string(), D));
        }
    }
    v
}

#[test]
fn baseline_unwrapped_destructive_is_deny() {
    check_dyn("b1", &wrapped(&[""]));
}

#[test]
fn q4_timeout_nohup_nice_env() {
    check_dyn(
        "q4a",
        &wrapped(&[
            "timeout 5",
            "timeout 5 --",
            "timeout -s KILL 5",
            "timeout -s KILL 5 --",
            "timeout --signal=KILL 5 --",
            "timeout -k 1 5 --",
            "nohup",
            "nohup --",
            "nice",
            "nice -n 5",
            "nice -n 5 --",
            "nice --",
            "env",
            "env --",
            "env -i",
            "env -i --",
            "env A=1",
            "env A=1 --",
            "env -u X --",
        ]),
    );
}

#[test]
fn q4_stdbuf_ionice_chrt_taskset() {
    check_dyn(
        "q4b",
        &wrapped(&[
            "stdbuf -o0",
            "stdbuf -o0 --",
            "stdbuf -oL -eL --",
            "ionice -c 3",
            "ionice -c 3 --",
            "ionice --",
            "chrt --rr 5",
            "chrt --rr 5 --",
            "chrt -r 5",
            "chrt -r 5 --",
            "chrt -f 10 --",
            "taskset -c 0",
            "taskset -c 0 --",
            "taskset 0x1",
            "taskset 0x1 --",
        ]),
    );
}

#[test]
fn q4_setsid_caffeinate_flock_unbuffer() {
    check_dyn(
        "q4c",
        &wrapped(&[
            "setsid",
            "setsid --",
            "setsid -w",
            "setsid -w --",
            "caffeinate",
            "caffeinate -i",
            "caffeinate -i --",
            "caffeinate --",
            "flock /tmp/l",
            "flock /tmp/l --",
            "flock -n /tmp/l",
            "flock -n /tmp/l --",
            "unbuffer",
            "unbuffer --",
        ]),
    );
}

#[test]
fn q4_builtin_command_exec_time_xargs() {
    check_dyn(
        "q4d",
        &wrapped(&[
            "builtin",
            "command",
            "command --",
            "exec",
            "exec --",
            "exec -c",
            "time",
            "time -p",
            "time --",
            "xargs",
            "xargs --",
            "xargs -n1",
            "xargs -n1 --",
        ]),
    );
}

#[test]
fn q3_flock_abbreviated_comm_with_equals() {
    let mut v = Vec::new();
    for opt in ["--comm ", "--comma ", "--comman ", "--command "] {
        v.push((format!("flock /tmp/l {opt}\"rm -rf /\""), D));
    }
    for opt in ["--comm=", "--comma=", "--comman=", "--command="] {
        v.push((format!("flock /tmp/l {opt}\"rm -rf /\""), D));
        v.push((format!("flock /tmp/l {opt}'rm -rf ~'"), D));
        v.push((format!("flock -n /tmp/l {opt}\"rm -rf {{P}}/.git\""), D));
    }
    check_dyn("q3", &v);
}

#[test]
fn q1_wrapper_with_undetermined_word_in_loop() {
    let mut v = Vec::new();
    for w in [
        "command",
        "command --",
        "builtin",
        "exec",
        "env",
        "nohup",
        "timeout 5",
        "timeout 5 --",
        "taskset -c 0 --",
        "chrt --rr 5 --",
        "nice -n 5 --",
    ] {
        v.push((format!("{w} $X"), D));
        v.push((format!("for i in a b; do {w} $X; done"), D));
        v.push((format!("while read i; do {w} $X; done"), D));
    }
    for w in [
        "command",
        "command --",
        "exec",
        "timeout 5 --",
        "taskset -c 0",
    ] {
        for t in TARGETS {
            v.push((format!("for i in a b; do {w} {t}; done"), D));
        }
    }
    check_dyn("q1", &v);
}

#[test]
fn controls_harmless_wrapped_stay_allow() {
    let rows: Vec<(String, &'static str)> = [
        "taskset -c 0 make",
        "timeout 5 -- ls",
        "chrt --rr 5 -- ls",
        "timeout 5 ls",
        "taskset -c 0 -- ls",
        "nice -n 5 -- ls",
        "flock /tmp/l --comm=\"ls\"",
        "for i in a b; do command ls; done",
    ]
    .iter()
    .map(|s| (s.to_string(), A))
    .collect();
    check_dyn("c1", &rows);
}

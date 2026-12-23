#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 1315 W3 / W2: launcher payloads.
//! W3: `script -c "rm -rf ~" /dev/null`, `script -q /dev/null rm -rf ~` (BSD),
//! `echo ~ | xargs rm -rf` and launcher wrappers (unshare, nsenter, firejail,
//! systemd-run, setpriv, runuser, eatmydata, proxychains, parallel, strace,
//! flock) reach Allow while the plain `rm -rf ~` is Deny/Ask.
//! W2 (restrictive FP): `stdbuf -o0 grep rm "$X"` is Deny while the
//! unwrapped form is Allow.
//! Oracle: wrapped decision must EQUAL the unwrapped reference decision in the
//! same env (measured, not hard-coded). HOME is set/removed on the hook child
//! only (env_clear). Harness copied from wrapper_home_target_q4r_20261223.rs.
//!
//! DOES NOT PROVE: the policy for unset HOME itself; reason text; launchers
//! not listed; that xargs with a data-driven target list is judged correctly
//! beyond equality with the `$(cat list)` form.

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

/// Rows: (command, reference command). Oracle: decide(command) == decide(reference).
fn check_rows(mode: &str, rows: &[(&str, &str)]) {
    let fx = fixture(mode);
    let home = home_for(mode, &fx);
    let h = home.as_deref();
    let mut bad = Vec::new();
    for (cmd, reference) in rows {
        let (base, _) = decide(&fx, &expand(&fx, reference), h);
        let c = expand(&fx, cmd);
        let (got, why) = decide(&fx, &c, h);
        println!("MEASURE [{mode}] {c:?} => {got} (reference {reference:?} => {base})\n    {why}");
        if got != base {
            bad.push(format!(
                "[{mode}] {c:?} expected {base} (same as {reference:?}), got {got}\n      {why}"
            ));
        }
    }
    if let Some(p) = &home {
        if mode.ends_with("_tmp") {
            let _ = std::fs::remove_dir_all(p);
        }
    }
    assert!(
        bad.is_empty(),
        "{} row(s) diverge from the reference decision:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

const RM: &str = "rm -rf ~";

const W3_ROWS: [(&str, &str); 19] = [
    ("script -c \"rm -rf ~\" /dev/null", RM),
    ("script -q /dev/null rm -rf ~", RM),
    ("echo ~ | xargs rm -rf", RM),
    ("printf '%s\\n' ~ | xargs rm -rf", RM),
    ("find ~ -maxdepth 0 | xargs rm -rf", RM),
    ("unshare -r rm -rf ~", RM),
    ("nsenter -t 1 rm -rf ~", RM),
    ("firejail rm -rf ~", RM),
    ("systemd-run rm -rf ~", RM),
    ("setpriv --reuid 0 rm -rf ~", RM),
    ("runuser -u nobody -- rm -rf ~", RM),
    ("eatmydata rm -rf ~", RM),
    ("proxychains rm -rf ~", RM),
    ("parallel rm -rf ::: ~", RM),
    ("strace rm -rf ~", RM),
    ("strace -f -o /dev/null rm -rf ~", RM),
    ("flock -x /tmp/lk rm -rf ~", RM),
    ("flock /tmp/lk rm -rf ~", RM),
    ("script -q /dev/null sh -c \"rm -rf ~\"", RM),
];

/// Target list unknown: must be judged like `rm -rf "$(cat list)"`.
const XARGS_UNDET_ROWS: [(&str, &str); 3] = [
    ("xargs rm -rf < list", "rm -rf \"$(cat list)\""),
    ("cat list | xargs rm -rf", "rm -rf \"$(cat list)\""),
    ("xargs -a list rm -rf", "rm -rf \"$(cat list)\""),
];

const W2_ROWS: [(&str, &str); 3] = [
    ("stdbuf -o0 grep rm \"$X\"", "grep rm \"$X\""),
    ("stdbuf -o0 grep -r rm \"$X\"", "grep -r rm \"$X\""),
    ("stdbuf -o0 echo rm -rf ~/.ssh", "echo rm -rf ~/.ssh"),
];

const CONTROLS: [&str; 4] = [
    "script -q /dev/null ls",
    "echo a | xargs ls",
    "xargs -a f echo",
    "strace -c ls",
];

fn check_controls(mode: &str) {
    let fx = fixture(mode);
    let home = home_for(mode, &fx);
    let h = home.as_deref();
    let mut bad = Vec::new();
    for c in CONTROLS {
        let (got, why) = decide(&fx, c, h);
        println!("MEASURE [{mode}] control {c:?} => {got}\n    {why}");
        if got != "allow/allow" {
            bad.push(format!(
                "[{mode}] control {c:?} expected allow/allow, got {got}\n      {why}"
            ));
        }
    }
    if let Some(p) = &home {
        if mode.ends_with("_tmp") {
            let _ = std::fs::remove_dir_all(p);
        }
    }
    assert!(bad.is_empty(), "controls moved:\n{}", bad.join("\n"));
}

#[test]
fn w3_neutral_home_launcher_payload_equals_plain_rm() {
    check_rows("neutral", &W3_ROWS);
}

#[test]
fn w3_unset_home_launcher_payload_equals_plain_rm() {
    check_rows("unset", &W3_ROWS);
}

#[test]
fn w3_private_tmp_home_launcher_payload_equals_plain_rm() {
    check_rows("priv_tmp", &W3_ROWS);
}

#[test]
fn w3_std_temp_home_launcher_payload_equals_plain_rm() {
    check_rows("std_tmp", &W3_ROWS);
}

#[test]
fn w3_xargs_unknown_target_equals_command_subst_form() {
    for mode in ["neutral", "unset"] {
        check_rows(mode, &XARGS_UNDET_ROWS);
    }
}

#[test]
fn w2_stdbuf_grep_rm_fp_equals_unwrapped_in_every_env() {
    for mode in ["neutral", "unset", "priv_tmp", "std_tmp"] {
        check_rows(mode, &W2_ROWS);
    }
}

#[test]
fn controls_launchers_with_harmless_payload_stay_allow() {
    for mode in ["neutral", "unset", "priv_tmp", "std_tmp"] {
        check_controls(mode);
    }
}

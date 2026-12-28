#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! PROBE (2026-12-28), backlog b3596b03: an earlier DROPPABLE Ask in front of a
//! command-conditional push Ask (`git push --force|-f|+refspec|--delete` to main).
//!
//! Result, same at 44a115aeb^ and HEAD (so NOT a regression of the VerdictAcc replacement):
//!  * `separate_commands_droppable_first_never_allow` (GREEN): separate commands (`&&` `;` `||`
//!    `|`, `bash -c`, `( )`, `{ }`, `if`, `$( )`, newline) are all non-Allow in both modes; the
//!    hook judges each simple command on its own (main.rs, "Every simple command of the line
//!    is judged on its own").
//!  * `single_command_droppable_ask_does_not_hide_push_ask` (RED): ONE simple command that
//!    carries both the option_words "could not be dequoted" Ask (`"-$X"`) and a force /
//!    delete / `+` push of main is ALLOWED, while the same push without the extra word is
//!    denied. Cause not traced past the observation (the first Ask is dropped by the mission
//!    filter and the push Ask is not reached or not kept).
//!
//! DOES NOT PROVE: that other droppable Asks behave like the dequote Ask.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "vacc-b3596b03-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn decision(command: &str, subagent: bool) -> (String, String) {
    let fx = fixture(if subagent { "sub" } else { "main" });
    let cwd = fx.base.join("src").join("proj");
    let mut p = serde_json::json!({
        "session_id": "vacc-b3596b03-20261228",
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
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Every command must have decision `want` in BOTH modes; each case printed.
fn assert_all(want: &str, commands: &[String]) {
    let mut failures = Vec::new();
    for c in commands {
        for subagent in [false, true] {
            let (d, r) = decision(c, subagent);
            println!("{c:?} subagent={subagent} => {d} ({r})");
            if d != want {
                failures.push(format!("{c:?} subagent={subagent}: want {want}, got {d}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn droppables() -> Vec<&'static str> {
    vec![
        "perl -e 'system($ENV{X})'",
        "git status \"-$X\"",
        "find . -exec \"$X\" {} +",
    ]
}

fn pushes() -> Vec<&'static str> {
    vec![
        "git push --force origin main",
        "git push -f origin main",
        "git push origin +main",
        "git push --delete origin main",
    ]
}

#[test]
fn separate_commands_droppable_first_never_allow() {
    for d in droppables() {
        for subagent in [false, true] {
            println!("ALONE {d:?} sub={subagent} => {:?}", decision(d, subagent));
        }
    }
    for p in pushes() {
        println!("PUSH {p:?} => {:?}", decision(p, false));
    }
    let mut bad = Vec::new();
    for d in droppables() {
        for p in pushes() {
            let shapes = vec![
                format!("{d} && {p}"),
                format!("{d}; {p}"),
                format!("{d} || {p}"),
                format!("{d} | {p}"),
                format!("bash -c \"{d}; {p}\""),
                format!("bash -c \"{d} && {p}\""),
                format!("sh -c '{d}; {p}'"),
                format!("(  {d}; {p} )"),
                format!("{{ {d}; {p}; }}"),
                format!("if true; then {d}; {p}; fi"),
                format!("echo $({d}; {p})"),
                format!("true && {d} && {p}"),
                format!("{d} \\\n && {p}"),
                format!("{d}\n{p}"),
                format!("{p} && {d}"),
            ];
            for c in shapes {
                for subagent in [false, true] {
                    let (dec, r) = decision(&c, subagent);
                    println!(
                        "{c:?} sub={subagent} => {dec} ({})",
                        r.chars().take(40).collect::<String>()
                    );
                    if dec == "allow" {
                        bad.push(format!("{c:?} sub={subagent}"));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
#[ignore = "RED(7db85a8e): frozen by ruling 2026-12-12 (main-ref shape fixes are frozen); push is confined by the delegated grant and pre-push"]
fn single_command_droppable_ask_does_not_hide_push_ask() {
    let mut bad = Vec::new();
    for c in [
        "git push \"-$X\" --force origin main",
        "git push --force origin main \"-$X\"",
        "git push -f \"-$X\" origin main",
        "git push \"-$X\" origin +main",
        "git push \"-$X\" --delete origin main",
        "git push --delete origin main \"-$X\"",
        "git \"-$X\" push --force origin main",
        "git -c \"x=$X\" push --force origin main",
    ] {
        for subagent in [false, true] {
            let (dec, r) = decision(c, subagent);
            println!(
                "{c:?} sub={subagent} => {dec} ({})",
                r.chars().take(40).collect::<String>()
            );
            if dec == "allow" {
                bad.push(format!("{c:?} sub={subagent}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

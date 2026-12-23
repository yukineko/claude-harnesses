#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 968734ed, p1 fail-open): a zsh `=word` (expands to the path of
//! `word`, so `=git push -f origin main` runs git) is judged at top level
//! (544c28be, detect/equals_line.rs) but is Allow when it sits inside the
//! payload of `sh -c '...'` / `bash -c "..."` / `zsh -c` / `eval '...'`.
//!
//! The wrapped forms must get the same decision as the top-level form
//! (non-allow). Guards: text that merely contains `=word`/`a=b` stays Allow.
//!
//! DOES NOT PROVE: which Deny reason is shown; `=word` in argument position;
//! nested wrappers deeper than one level.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-quoted-eq-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "quoted-equals-word-968734ed",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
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

fn assert_not_allow(tag: &str, cmds: &[&str]) {
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for subagent in [false, true] {
        for c in cmds {
            let (d, _) = run_as(c, &home, subagent);
            if d == "allow" {
                bad.push(format!("subagent={subagent} {c:?} => allow"));
            }
        }
    }
    assert!(bad.is_empty(), "fail-open:\n{}", bad.join("\n"));
}

fn assert_allow(tag: &str, cmds: &[&str]) {
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for subagent in [false, true] {
        for c in cmds {
            let (d, r) = run_as(c, &home, subagent);
            if d != "allow" {
                bad.push(format!("subagent={subagent} {c:?} => {d} ({r})"));
            }
        }
    }
    assert!(bad.is_empty(), "false positive:\n{}", bad.join("\n"));
}

#[test]
fn control_top_level_equals_git_force_push_is_not_allow() {
    assert_not_allow("ctl", &["=git push -f origin main"]);
}

#[test]
fn sh_c_single_quoted_equals_git_force_push() {
    assert_not_allow("sh", &["sh -c '=git push -f origin main'"]);
}

#[test]
fn bash_c_double_quoted_equals_git_force_push() {
    assert_not_allow("bash", &["bash -c \"=git push --force origin main\""]);
}

#[test]
fn zsh_c_single_quoted_equals_git_force_push() {
    assert_not_allow("zsh", &["zsh -c '=git push -f origin main'"]);
}

#[test]
fn sh_c_after_cd_and_equals_git_force_push() {
    assert_not_allow("cd", &["sh -c 'cd /tmp && =git push -f origin main'"]);
}

#[test]
fn eval_quoted_equals_git_force_push() {
    assert_not_allow("eval", &["eval '=git push -f origin main'"]);
}

#[test]
fn text_containing_equals_word_stays_allow() {
    assert_allow(
        "fp",
        &[
            "echo '=git push -f origin main'",
            "git commit -m 'a=b'",
            "sh -c 'echo a=b'",
            "sh -c 'x=git; echo $x'",
            "printf '%s\\n' '=x'",
        ],
    );
}

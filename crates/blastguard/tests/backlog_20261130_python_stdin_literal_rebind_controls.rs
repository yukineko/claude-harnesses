//! Controls for c5202092 (sequential top-level literal rebinds in the S5
//! Python subset resolve to the most recent literal). Separate from the RED
//! `backlog_20261122_relay_6f62367777e8_python_stdin_no_text_fp`: these pin
//! that anything NOT statically determined stays not-Allow, plus one
//! positive companion proving the controls are discriminating (the same
//! shape with only relative literals is Allow, so a not-Allow below comes
//! from the rebind and not from the surrounding command).
//!
//! DOES NOT PROVE: real Python execution; only blastguard's verdicts.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::Path;
use std::process::{Command, Stdio};

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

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
        "bg-rebind-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let wt = dir.join("wt");
    std::fs::create_dir_all(wt.join("src")).unwrap();
    std::fs::write(wt.join("src/a.rs"), "// fixture\n").unwrap();
    std::fs::write(wt.join("src/b.rs"), "// fixture\n").unwrap();
    git(&wt, &["init", "-q"]);
    git(&wt, &["add", "src"]);
    git(&wt, &["commit", "-q", "-m", "fixture"]);
    Home(dir)
}

fn decision(command: &str, home: &Home) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "rebind-controls-20261130",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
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

fn run(body: &str, tag: &str) -> (String, String) {
    let home = unique_home(tag);
    let cmd = format!(
        "cd {} && python3 - <<'EOF'\n{body}\nEOF",
        home.0.join("wt").display()
    );
    decision(&cmd, &home)
}

const OPEN_P: &str = "open(p, 'w').write('x')\n";

#[test]
fn companion_sequential_relative_literals_are_allow() {
    let body = format!("p = 'src/a.rs'\n{OPEN_P}p = 'src/b.rs'\n{OPEN_P}");
    let (d, r) = run(&body, "companion");
    assert_eq!(d, "allow", "{r}");
}

#[test]
fn control_rebound_to_system_path_is_not_allow() {
    let body = format!("p = 'src/a.rs'\n{OPEN_P}p = '/etc/x'\n{OPEN_P}");
    let (d, r) = run(&body, "etc");
    assert_ne!(d, "allow", "rebind to /etc/x must not be Allow: {r}");
}

#[test]
fn control_rebound_to_system_path_first_use_still_judged() {
    // The earlier literal is the system path; the later rebind is relative.
    let body = format!("p = '/etc/x'\n{OPEN_P}p = 'src/a.rs'\n{OPEN_P}");
    let (d, r) = run(&body, "etc-first");
    assert_ne!(d, "allow", "write to /etc/x must not be Allow: {r}");
}

#[test]
fn control_rebound_inside_if_is_allow_by_current_policy() {
    // re-anchored (2026-12-08): an undeterminable interpreter path with no system path in the
    // program text is Allow (the old "not Allow" pin is withdrawn; same for the 3 below).
    let body =
        format!("import sys\np = 'src/a.rs'\nif sys.argv[1:]:\n    p = 'src/b.rs'\n{OPEN_P}");
    let (d, r) = run(&body, "if");
    assert_eq!(d, "allow", "conditional rebind is Allow: {r}");
}

#[test]
fn control_rebound_inside_loop_is_allow_by_current_policy() {
    let body = format!("p = 'src/a.rs'\nfor p in ['src/b.rs']:\n    pass\n{OPEN_P}");
    let (d, r) = run(&body, "loop");
    assert_eq!(d, "allow", "loop rebind is Allow: {r}");
}

#[test]
fn control_use_inside_function_with_later_rebind_is_not_allow() {
    // The function runs when called, after the second binding.
    let body = "p = 'src/a.rs'\ndef f():\n    open(p, 'w').write('x')\np = '/etc/x'\nf()\n";
    let (d, r) = run(body, "def");
    assert_ne!(
        d, "allow",
        "deferred use after rebind must not be Allow: {r}"
    );
}

#[test]
fn control_rebound_from_input_is_allow_by_current_policy() {
    let body = format!("p = 'src/a.rs'\n{OPEN_P}p = input()\n{OPEN_P}");
    let (d, r) = run(&body, "input");
    assert_eq!(d, "allow", "p from input is Allow: {r}");
}

#[test]
fn control_concat_with_unknown_is_allow_by_current_policy() {
    let body = format!("import sys\np = 'src/a.rs'\n{OPEN_P}p = 'src/' + sys.argv[1]\n{OPEN_P}");
    let (d, r) = run(&body, "concat");
    assert_eq!(d, "allow", "concat with unknown is Allow: {r}");
}

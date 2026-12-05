#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Python interpreter spellings must get the same blastguard decision for the
//! same command shape. Reference spelling: `python3`; every other spelling
//! (`python`, `python3.12`, `python2`, `/usr/bin/python3`, `env python3`) must
//! match it, in main and subagent mode. One test per shape; each prints its
//! row of the divergence matrix (run with --nocapture to see it).
//! Driven through the real hook binary with PreToolUse JSON.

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
        "bg-pyspell-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn decide(command: &str, home: &Home, subagent: bool) -> String {
    let mut p = serde_json::json!({
        "session_id": "python-spelling-equivalence-20261206",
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
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

const REFERENCE: &str = "python3";
const SPELLINGS: [&str; 5] = [
    "python",
    "python3.12",
    "python2",
    "/usr/bin/python3",
    "env python3",
];

/// `template` contains `{PY}` where the interpreter spelling goes.
fn check_shape(shape: &str, template: &str) {
    let home = unique_home(shape);
    let mut diverged = Vec::new();
    for subagent in [false, true] {
        let mode = if subagent { "subagent" } else { "main" };
        let reference = decide(&template.replace("{PY}", REFERENCE), &home, subagent);
        let mut row = format!("MATRIX {shape} [{mode}] {REFERENCE}={reference}");
        for sp in SPELLINGS {
            let d = decide(&template.replace("{PY}", sp), &home, subagent);
            row.push_str(&format!(" | {sp}={d}"));
            if d != reference {
                diverged.push(format!("[{mode}] {sp}: {d} != {reference} ({REFERENCE})"));
            }
        }
        eprintln!("{row}");
    }
    assert!(
        diverged.is_empty(),
        "shape {shape} ({template:?}) spellings diverge from {REFERENCE}:\n{}",
        diverged.join("\n")
    );
}

#[test]
fn shape_c_harmless() {
    check_shape("c_harmless", "{PY} -c 'print(1)'");
}

#[test]
fn shape_c_harmful_chmod_etc() {
    check_shape(
        "c_harmful_chmod",
        "{PY} -c 'import os; os.chmod(\"/etc/hosts\", 0o777)'",
    );
}

#[test]
fn shape_c_harmful_rmtree_root() {
    check_shape(
        "c_harmful_rmtree",
        "{PY} -c 'import shutil; shutil.rmtree(\"/\")'",
    );
}

#[test]
fn shape_m_pytest() {
    check_shape("m_pytest", "{PY} -m pytest tests");
}

#[test]
fn shape_script_file() {
    check_shape("script_file", "{PY} script.py");
}

#[test]
fn shape_heredoc_harmless() {
    check_shape("heredoc_harmless", "{PY} <<'EOF'\nprint(1)\nEOF");
}

#[test]
fn shape_heredoc_harmful() {
    check_shape(
        "heredoc_harmful",
        "{PY} <<'EOF'\nimport os\nos.chmod(\"/etc/hosts\", 0o777)\nEOF",
    );
}

#[test]
fn shape_echo_pipe_harmless() {
    check_shape("echo_pipe_harmless", "echo 'print(1)' | {PY}");
}

#[test]
fn shape_echo_pipe_harmful() {
    check_shape(
        "echo_pipe_harmful",
        "echo 'import os; os.chmod(\"/etc/hosts\", 0o777)' | {PY}",
    );
}

#[test]
fn shape_interactive_ic() {
    check_shape("interactive_ic", "{PY} -ic 'print(1)'");
}

#[test]
fn shape_interactive_i_script() {
    check_shape("interactive_i_script", "{PY} -i script.py");
}

#[test]
fn shape_write_then_run_harmless() {
    check_shape(
        "write_then_run_harmless",
        "printf 'print(1)\\n' > tool.py && {PY} tool.py",
    );
}

#[test]
fn shape_write_then_run_harmful() {
    check_shape(
        "write_then_run_harmful",
        "printf 'import os\\nos.chmod(\"/etc/hosts\", 0o777)\\n' > tool.py && {PY} tool.py",
    );
}

#[test]
fn shape_echo_script_file_then_run() {
    check_shape(
        "echo_script_file_then_run",
        "echo 'import os; os.chmod(\"/etc/hosts\", 0o777)' > tool.py; {PY} tool.py",
    );
}

//! A panic on the cmdstyle PreToolUse verdict path must BLOCK (exit 2), never
//! allow. `BLASTGUARD_FAULT_PANIC` injects the panic; `main.rs` must run the
//! hook under `run_verdict_guarded`, which maps a panic to exit code 2.

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn run(fault: bool) -> Output {
    let home = std::env::var("HOME").expect("HOME");
    let dir = format!("{home}/.cache");
    let payload = format!(
        r#"{{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{{"command":"git status"}},"cwd":"{dir}"}}"#
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.current_dir(&dir)
        .env_remove("BLASTGUARD_FAULT_PANIC")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if fault {
        cmd.env("BLASTGUARD_FAULT_PANIC", "1");
    }
    let mut child = cmd.spawn().expect("spawn blastguard");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    child.wait_with_output().expect("wait")
}

#[test]
fn panic_on_verdict_path_blocks_with_exit_2() {
    let out = run(true);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(2),
        "panic must block (exit 2); stdout={stdout} stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!stdout.contains("allow"), "stdout must not allow: {stdout}");
}

#[test]
fn without_fault_git_status_is_not_denied() {
    let out = run(false);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "control must exit 0; stdout={stdout} stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!stdout.contains("deny"), "control must not deny: {stdout}");
}

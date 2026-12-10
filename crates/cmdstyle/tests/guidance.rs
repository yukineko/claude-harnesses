#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Black-box tests: run the real `cmdstyle` binary and read its stdout JSON.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::Value;

const GUIDANCE: &str = include_str!("../guidance.txt");

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str], stdin: &str) -> Out {
    let mut child = Command::new(env!("CARGO_BIN_EXE_cmdstyle"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cmdstyle");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let o = child.wait_with_output().expect("wait");
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn context_of(out: &Out, event: &str) -> String {
    let v: Value = serde_json::from_str(out.stdout.trim()).expect("stdout is JSON");
    let h = &v["hookSpecificOutput"];
    assert_eq!(h["hookEventName"], event, "stdout: {}", out.stdout);
    h["additionalContext"]
        .as_str()
        .expect("additionalContext is a string")
        .to_string()
}

#[test]
fn session_start_injects_guidance() {
    let o = run(
        &["session-start"],
        r#"{"hook_event_name":"SessionStart","source":"startup"}"#,
    );
    assert_eq!(o.code, 0);
    assert_eq!(context_of(&o, "SessionStart"), GUIDANCE.trim_end());
}

#[test]
fn session_start_covers_resume_and_compact() {
    for src in ["resume", "compact", "clear"] {
        let o = run(
            &["session-start"],
            &format!(r#"{{"hook_event_name":"SessionStart","source":"{src}"}}"#),
        );
        assert_eq!(o.code, 0, "source={src}");
        assert_eq!(context_of(&o, "SessionStart"), GUIDANCE.trim_end());
    }
}

#[test]
fn subagent_start_injects_guidance() {
    let o = run(
        &["subagent-start"],
        r#"{"hook_event_name":"SubagentStart","agent_id":"agent-1","agent_type":"Explore"}"#,
    );
    assert_eq!(o.code, 0);
    assert_eq!(context_of(&o, "SubagentStart"), GUIDANCE.trim_end());
}

#[test]
fn broken_input_still_injects_and_says_so_on_stderr() {
    for (sub, ev) in [
        ("session-start", "SessionStart"),
        ("subagent-start", "SubagentStart"),
    ] {
        for bad in ["{not json", "", "\u{1}garbage"] {
            let o = run(&[sub], bad);
            assert_eq!(o.code, 0, "{sub} input={bad:?}");
            assert_eq!(context_of(&o, ev), GUIDANCE.trim_end());
            assert!(
                o.stderr.contains("cmdstyle"),
                "failure must not be silent: stderr={:?}",
                o.stderr
            );
        }
    }
}

#[test]
fn valid_input_is_quiet_on_stderr() {
    let o = run(&["session-start"], r#"{"hook_event_name":"SessionStart"}"#);
    assert!(o.stderr.is_empty(), "stderr={:?}", o.stderr);
}

#[test]
fn unknown_or_missing_subcommand_is_an_error_not_a_silent_success() {
    for args in [&["bogus"][..], &[][..]] {
        let o = run(args, "{}");
        assert_ne!(o.code, 0, "args={args:?}");
        assert!(o.stderr.contains("cmdstyle"));
    }
}

#[test]
fn guidance_is_short_and_carries_the_key_rules() {
    let n = GUIDANCE.trim_end().chars().count();
    assert!(n <= 1200, "guidance is {n} chars");
    assert!(GUIDANCE.trim_end().lines().count() <= 10);
    for needle in [
        "500 characters",
        "8 commands",
        "parallel",
        "Write tool",
        "git commit -F",
        "python3 <file>",
        "Edit / Write",
        "eval",
        "alias",
        "brace expansion",
        "process substitution",
        "zsh",
        "| bash",
        "blastguard",
    ] {
        assert!(GUIDANCE.contains(needle), "missing {needle:?}");
    }
}

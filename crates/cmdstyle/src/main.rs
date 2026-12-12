//! cmdstyle — tells Claude up front to write short, simple Bash commands.
//!
//! This is an instruction injector, not a gate: it never judges a command and
//! never blocks anything (rejecting a written command is blastguard's job).
//!
//! * `cmdstyle session-start`  — SessionStart hook (startup / resume / clear / compact)
//! * `cmdstyle subagent-start` — SubagentStart hook (subagents write most commands)
//!
//! * `cmdstyle pre-tool-use`   — PreToolUse:Bash hook; advisory-only warning for a
//!   whole-workspace `cargo test` (no `-p`/`--package`). Never blocks.
//!
//! The first two print the same guidance as `hookSpecificOutput.additionalContext`.
//! Unreadable or malformed hook input does not change what is injected; it is
//! reported on stderr (never silent) and the process still exits 0.

use std::io::Read;
use std::process::ExitCode;

use serde_json::json;

/// The single source of the injected text.
const GUIDANCE: &str = include_str!("../guidance.txt");

fn emit(event: &str) {
    let out = json!({
        "hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": GUIDANCE.trim_end(),
        }
    });
    println!("{out}");
}

/// Read stdin and check it parses as JSON. The payload is not otherwise used;
/// a failure is only reported, because injecting guidance is not a verdict.
fn check_input() {
    let mut raw = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut raw) {
        eprintln!("cmdstyle: could not read hook input ({e}); injecting guidance anyway");
        return;
    }
    if let Err(e) = serde_json::from_str::<serde_json::Value>(&raw) {
        eprintln!("cmdstyle: hook input is not valid JSON ({e}); injecting guidance anyway");
    }
}

/// True when some shell segment of `command` is `cargo [+tc] test` without
/// `-p`/`--package` (so it would run the whole workspace).
fn is_whole_workspace_cargo_test(command: &str) -> bool {
    let flat = command
        .replace("&&", "\n")
        .replace("||", "\n")
        .replace([';', '|'], "\n");
    flat.lines().any(|seg| {
        let toks: Vec<&str> = seg.split_whitespace().collect();
        let Some(i) = toks.iter().position(|t| *t == "cargo") else {
            return false;
        };
        let rest = &toks[i + 1..];
        let rest = match rest.first() {
            Some(t) if t.starts_with('+') => &rest[1..],
            _ => rest,
        };
        if rest.first() != Some(&"test") {
            return false;
        }
        let scoped = rest[1..].iter().any(|t| {
            *t == "-p"
                || *t == "--package"
                || t.starts_with("--package=")
                || (t.starts_with("-p") && t.len() > 2 && !t.starts_with("--"))
        });
        !scoped
    })
}

const WORKSPACE_TEST_WARNING: &str = "cmdstyle: a whole-workspace `cargo test` (--workspace / --all, or no -p) is nightly-only here. Run only the targeted tests once: `cargo test -p <crate> --test <file>`.";

/// PreToolUse:Bash — advisory only. Unreadable input is reported on stderr and
/// yields no warning; nothing here ever denies a command.
fn pre_tool_use() {
    let mut raw = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut raw) {
        eprintln!("cmdstyle: could not read hook input ({e}); no workspace-test warning");
        return;
    }
    let v: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("cmdstyle: hook input is not valid JSON ({e}); no workspace-test warning");
            return;
        }
    };
    let Some(cmd) = v["tool_input"]["command"].as_str() else {
        return;
    };
    if is_whole_workspace_cargo_test(cmd) {
        let out = json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": WORKSPACE_TEST_WARNING,
            }
        });
        println!("{out}");
    }
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("pre-tool-use") {
        pre_tool_use();
        return ExitCode::SUCCESS;
    }
    let event = match std::env::args().nth(1).as_deref() {
        Some("session-start") => "SessionStart",
        Some("subagent-start") => "SubagentStart",
        other => {
            eprintln!(
                "cmdstyle: unknown subcommand {other:?}; expected `session-start`, `subagent-start` or `pre-tool-use`"
            );
            return ExitCode::from(2);
        }
    };
    check_input();
    emit(event);
    ExitCode::SUCCESS
}

//! cmdstyle — tells Claude up front to write short, simple Bash commands.
//!
//! This is an instruction injector, not a gate: it never judges a command and
//! never blocks anything (rejecting a written command is blastguard's job).
//!
//! * `cmdstyle session-start`  — SessionStart hook (startup / resume / clear / compact)
//! * `cmdstyle subagent-start` — SubagentStart hook (subagents write most commands)
//!
//! Both print the same guidance as `hookSpecificOutput.additionalContext`.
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

fn main() -> ExitCode {
    let event = match std::env::args().nth(1).as_deref() {
        Some("session-start") => "SessionStart",
        Some("subagent-start") => "SubagentStart",
        other => {
            eprintln!(
                "cmdstyle: unknown subcommand {other:?}; expected `session-start` or `subagent-start`"
            );
            return ExitCode::from(2);
        }
    };
    check_input();
    emit(event);
    ExitCode::SUCCESS
}

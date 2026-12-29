// テスト内の unwrap/expect は意図的な assert であって fail-open ではないので許可する。
// production 側は workspace の [workspace.lints.clippy] で deny のまま。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
//! blastguard — a Claude Code PreToolUse hook whose only verdict is cmdstyle
//! conformance of a Bash command (docs/specs/blastguard-cmdstyle.md, user ruling
//! 2026-12-29). The whole decision lives in `blastguard::cmdstyle`.
//!
//! Subcommands: `session-start` / `subagent-start` print the cmdstyle guidance
//! (R5); `--version` / `--help` print and exit 0. No argument = the PreToolUse
//! hook, which reads the payload from stdin.
//!
//! blastguard is a GATE: it has a verdict, so the repo-wide "a hook must never
//! break the turn" rule does not apply (CLAUDE.md §1). A silent exit 0 is an
//! allow, so a panic anywhere on the verdict path (stdin read, parse, the
//! cmdstyle check, the decision print) must not end as exit 0. The verdict path
//! runs under [`run_verdict_guarded`], which maps a panic to exit 2 — the
//! PreToolUse blocking exit — with the panic message on stderr. Exit 2 is used
//! rather than a JSON deny because stdout can itself be the thing that
//! panicked (EPIPE on the decision print); the exit code is the one channel
//! that still works (backlog 70883137).

use std::process::exit;

fn main() {
    // The PreToolUse hook runs with NO arguments (hooks/hooks.json); any
    // argument is a CLI call and must name a known subcommand. An unknown one
    // fails loudly (exit 2 + stderr) instead of falling through to the stdin
    // verdict path, which would read an empty stdin and exit 0 silently.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(arg) = args.first() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("blastguard {}", env!("CARGO_PKG_VERSION"));
                exit(0);
            }
            "--help" | "-h" => {
                println!(
                    "blastguard: PreToolUse hook that denies Bash commands that do not follow cmdstyle.\n\
                     \n\
                     Usage: blastguard                (PreToolUse hook, payload on stdin)\n\
                     \x20      blastguard session-start   (print the cmdstyle guidance)\n\
                     \x20      blastguard subagent-start  (print the cmdstyle guidance)\n\
                     \x20      blastguard --protects      (print the protection statement)\n\
                     \x20      blastguard --version | --help\n\
                     \n\
                     Spec: docs/specs/blastguard-cmdstyle.md"
                );
                exit(0);
            }
            "--protects" => {
                // The protection statement (backlog 3a8e3b73), readable
                // without triggering the gate. A pure print: no verdict.
                let p = blastguard::protection::PROTECTION;
                println!("PROTECTS: {}", p.protects);
                println!("AGAINST: {}", p.against);
                println!("GROUNDS: {}", p.grounds);
                exit(0);
            }
            "session-start" => {
                blastguard::cmdstyle::emit_guidance("SessionStart");
                exit(0);
            }
            "subagent-start" => {
                blastguard::cmdstyle::emit_guidance("SubagentStart");
                exit(0);
            }
            other => {
                eprintln!(
                    "blastguard: unknown subcommand `{other}`; nothing was done. \
                     See `blastguard --help`."
                );
                exit(2);
            }
        }
    }
    // A panic anywhere on the verdict path is caught by `run_verdict_guarded`
    // and BLOCKS (exit 2); a non-zero code returned by `run_pre_tool_use` is
    // passed through.
    run_verdict_guarded(|| {
        let code = blastguard::cmdstyle::run_pre_tool_use();
        if code != 0 {
            exit(code);
        }
    });
}

/// Run the PreToolUse verdict path under a FAIL-CLOSED panic barrier.
///
/// `harness_core::gate::run::run_guarded` is the Stop-hook form of this and
/// does not fit here: it answers a panic with a `{"decision":"block"}` line on
/// stdout, which is the Stop protocol (PreToolUse reads
/// `hookSpecificOutput.permissionDecision`), and it bounds the block with
/// `stop_hook_active`, which a PreToolUse payload does not carry.
///
/// No bounded-allow counterpart is needed: a blocked tool call does not trap
/// the session the way a blocked Stop does — the model sees the error and can
/// do something else.
fn run_verdict_guarded<F: FnOnce()>(body: F) -> ! {
    use harness_core::usage_log::{
        begin_entry, record_entry, record_gate_verdict_or_warn, Kind, Outcome,
    };
    // Usage telemetry (DoD-C3 R1/R2): `invoked` + one scoped verdict line per
    // call. The records never change the verdict or the exit code.
    begin_entry(Kind::Gate, "blastguard");
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
    let code = verdict_exit_code(outcome);
    if code == 0 {
        record_gate_verdict_or_warn(Outcome::Allow, None);
    } else {
        record_entry(Kind::Gate, "blastguard", Outcome::Panic);
        record_gate_verdict_or_warn(Outcome::Deny, Some("internal-error-panic"));
    }
    exit(code)
}

/// Pure core of [`run_verdict_guarded`]: 0 when the verdict path completed
/// (its decision, if any, is already on stdout), 2 when it panicked. The panic
/// message goes to stderr; the default panic hook has printed it too, but this
/// line names the consequence. A failed stderr write is ignored because the
/// exit code, not the message, carries the block.
fn verdict_exit_code(outcome: std::thread::Result<()>) -> i32 {
    match outcome {
        Ok(()) => 0,
        Err(payload) => {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "(non-string panic payload)".to_string()
            };
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "blastguard: internal error (panic) on the verdict path: {msg} — the tool \
                 call was not judged, so it is BLOCKED (exit 2), not allowed"
            );
            2
        }
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;

    /// 70883137: ANY panic on the verdict path resolves to the blocking exit,
    /// not only the EPIPE one the integration test can induce from outside.
    #[test]
    fn a_panic_on_the_verdict_path_maps_to_the_blocking_exit() {
        let str_panic = std::panic::catch_unwind(|| panic!("boom"));
        assert_eq!(verdict_exit_code(str_panic.map(|_: ()| ())), 2);
        let string_panic = std::panic::catch_unwind(|| panic!("{}", String::from("boom")));
        assert_eq!(verdict_exit_code(string_panic.map(|_: ()| ())), 2);
        let index_panic = std::panic::catch_unwind(|| {
            let v: Vec<u8> = Vec::new();
            let i = v.len() + 1;
            let _ = v[i];
        });
        assert_eq!(verdict_exit_code(index_panic), 2);
        assert_eq!(verdict_exit_code(Ok(())), 0);
    }
}

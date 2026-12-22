//! Shared PreToolUse entry for the two guidance gates, `fde ask-gate` and
//! `fde memory-gate` (spec autonomy-enforce-1 R1 / R7).
//!
//! These entries deliberately **fail open**, unlike `fde gate`: they are not
//! run through `harness_core::hook::run_pretooluse_guarded`, and a panic, an
//! unreadable payload or a failed stdout write all end as an allow (exit 0, no
//! decision JSON; the cause goes to stderr). Why:
//!
//! * ask-gate: an AskUserQuestion is the path to the human, i.e. the
//!   restrictive side. Denying an Ask that cannot be judged would cut it.
//! * memory-gate: its allow/deny feeds no other verdict (the only consumer is
//!   the model that attempted the write). An allow loses one piece of guidance;
//!   no safety property, main or data is affected.

use std::io::Write;

use harness_core::verdict::Determination;

/// `reason`, ended with the issue hint unless `decision` is `allow`
/// (gate-block-to-issue C1).
pub fn hinted(decision: &str, reason: String) -> String {
    match decision {
        "allow" => reason,
        _ => format!("{reason}\n{}", harness_core::gate::issue_hint()),
    }
}

/// Run `decide` on the payload read by `read`; a `Some(reason)` is printed as a
/// PreToolUse deny. An undetermined payload is the named fail-open case of
/// this module doc: allowed without a judgement, the cause on stderr. Always
/// exits 0.
pub fn run(
    name: &str,
    read: fn() -> Determination<String>,
    decide: fn(&str) -> Option<String>,
) -> ! {
    let outcome = std::panic::catch_unwind(|| match read() {
        Determination::Known(p) => Ok(decide(&p)),
        Determination::Undetermined(why) => Err(why.as_str().to_string()),
    });
    match outcome {
        Ok(Err(why)) => {
            let _ = writeln!(
                std::io::stderr(),
                "fde {name}: allowed unjudged (payload unreadable): {why}"
            );
        }
        Ok(Ok(Some(reason))) => {
            let json = serde_json::json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": hinted("deny", reason),
                }
            });
            let mut out = std::io::stdout();
            if let Err(e) = writeln!(out, "{json}").and_then(|()| out.flush()) {
                let _ = writeln!(
                    std::io::stderr(),
                    "fde {name}: could not write the deny decision ({e}); the call is allowed"
                );
            }
        }
        Ok(Ok(None)) => {}
        Err(_) => {
            let _ = writeln!(
                std::io::stderr(),
                "fde {name}: panicked; the call is allowed without a judgement"
            );
        }
    }
    std::process::exit(0)
}

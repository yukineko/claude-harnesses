//! Shared PreToolUse entry for the two guidance gates, `fde ask-gate` and
//! `fde memory-gate` (spec autonomy-enforce-1 R1 / R7).
//!
//! These entries **fail closed** on a payload they cannot judge (CLAUDE.md 3,
//! backlog bb0d60de): an unreadable stdin, a payload that is not JSON, or a
//! JSON of the wrong shape ends as a deny (exit 0, `permissionDecision`
//! `deny`, the reason names the parse failure; the cause also goes to stderr),
//! as does a panic of the judging code. A well-formed payload that the gate
//! has no objection to is an allow (exit 0, no output). Only a failed stdout
//! write cannot be turned into a deny, so it is reported on stderr.
//!
//! They are not run through `harness_core::hook::run_pretooluse_guarded`;
//! this module owns the deny rendering.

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

/// Run `decide` on the payload read by `read`. `Ok(Some(reason))` is a deny;
/// `Err(why)` (the payload cannot be judged) is also a deny. Always exits 0.
pub fn run(
    name: &str,
    read: fn() -> Determination<String>,
    decide: fn(&str) -> Result<Option<String>, String>,
) -> ! {
    let outcome = std::panic::catch_unwind(|| match read() {
        Determination::Known(p) => decide(&p),
        Determination::Undetermined(why) => Err(why.as_str().to_string()),
    });
    let reason = match outcome {
        Ok(Ok(None)) => None,
        Ok(Ok(Some(reason))) => Some(reason),
        Ok(Err(why)) => {
            let _ = writeln!(
                std::io::stderr(),
                "fde {name}: denied unjudged (payload unreadable): {why}"
            );
            Some(format!(
                "fde {name}: the hook payload could not be judged ({why}); denied because cannot-determine is not allow"
            ))
        }
        Err(_) => {
            let _ = writeln!(
                std::io::stderr(),
                "fde {name}: panicked; denied without a judgement"
            );
            Some(format!(
                "fde {name}: the gate panicked while judging the payload; denied because cannot-determine is not allow"
            ))
        }
    };
    if let Some(reason) = reason {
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
                "fde {name}: could not write the deny decision ({e})"
            );
        }
    }
    std::process::exit(0)
}

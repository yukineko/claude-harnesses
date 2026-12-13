//! modelguard — PreToolUse gate on `Agent|Task` subagent spawns.
//!
//! User ruling 2026-11-27, verbatim:
//! 「fableの使用は禁止、実装担当は今後つくるagentではsonnetにして、これはhookで強制して」
//!
//! `modelguard gate` reads the hook payload and denies (JSON on stdout, exit 0)
//! when:
//! * Rule A (every spawn): `harness_core::model_policy::is_banned` is true for
//!   `tool_input.model` (substring match on the lowercased string); or `model`
//!   is present but not a string (including null); or the payload is not JSON /
//!   `tool_input` is missing or not an object.
//! * Rule B (implementers): `subagent_type` is not a control
//!   (`model_policy::is_control`; a missing, empty or unknown type is an
//!   implementer) and `Role::Implementer.permits(model)` is false, i.e. the
//!   model is not recognised as sonnet by the table's word-boundary matcher
//!   (ambiguous multi-tier names and unknown names are denied). An absent
//!   model is therefore denied for implementers. The matcher is the shared
//!   table, per the 2026-12-06 ruling.
//! * `subagent_type` "fork" is always denied: a fork ignores `model` and
//!   inherits the parent model, which cannot be determined from the payload.
//!
//! Otherwise nothing is printed (allow). The gate runs under
//! `run_pretooluse_guarded`, so a panic is not turned into an allow.

use harness_core::model_policy::{self, Role};
use serde_json::Value;

fn deny(reason: &str) {
    let out = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    });
    println!("{out}");
}

/// Ok(()) = allow; Err(reason) = deny.
fn judge(raw: &str) -> Result<(), String> {
    let v: Value = serde_json::from_str(raw.trim()).map_err(|_| {
        "[modelguard] hook payload unparseable: cannot judge this spawn's model, so it is denied (fail-closed).".to_string()
    })?;
    let input = v.get("tool_input").filter(|i| i.is_object()).ok_or_else(|| {
        "[modelguard] tool_input missing or not an object: cannot judge this spawn, so it is denied (fail-closed).".to_string()
    })?;
    let model: Option<&str> = match input.get("model") {
        None => None,
        Some(Value::String(s)) => Some(s),
        Some(_) => {
            return Err("[modelguard] `model` is present but not a string: cannot judge this spawn, so it is denied (fail-closed). Pass model: \"sonnet\" for implementers.".to_string());
        }
    };
    if let Some(m) = model {
        if model_policy::is_banned(m) {
            return Err(format!(
                "[modelguard] model {m:?} is banned by the model policy table (user ruling 2026-11-27). Implementers must use sonnet: pass model: \"sonnet\"."
            ));
        }
    }
    // A missing, null or non-string type cannot be shown to be a control, so
    // it is treated as an implementer.
    let ty = input
        .get("subagent_type")
        .and_then(Value::as_str)
        .unwrap_or("");
    // A fork ignores `model` and always inherits the parent model, so its real
    // model cannot be determined from the payload: undetermined denies.
    if ty == "fork" {
        return Err("[modelguard] subagent_type \"fork\" always inherits the parent model and ignores `model`, which may be a banned or non-sonnet model, so its model cannot be verified and it is denied (fail-closed). Spawn a typed agent with model: \"sonnet\" instead.".to_string());
    }
    if model_policy::is_control(ty) {
        return Ok(());
    }
    match model {
        Some(m) if Role::Implementer.permits(m) => Ok(()),
        _ => Err(format!(
            "[modelguard] implementer spawn (subagent_type {ty:?}) must use a Sonnet model (user ruling 2026-11-27); got {:?}. Pass model: \"sonnet\".",
            model.unwrap_or("<none>")
        )),
    }
}

fn gate() {
    let raw = harness_core::hook::read_stdin();
    harness_core::usage_log::note_payload_cwd_from_raw(&raw);
    if let Err(reason) = judge(&raw) {
        // The verdict is recorded BEFORE it is printed; the wrapper records
        // the allow of a body that returns without denying.
        harness_core::usage_log::record_gate_verdict_or_warn(
            harness_core::usage_log::Outcome::Deny,
            None,
        );
        deny(&reason);
    }
}

fn main() {
    let sub = std::env::args().nth(1).unwrap_or_default();
    match sub.as_str() {
        "gate" => harness_core::hook::run_pretooluse_guarded("modelguard", gate),
        _ => {
            eprintln!("usage: modelguard gate");
            std::process::exit(2);
        }
    }
}

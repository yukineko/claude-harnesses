//! `fde stop-gate`: the Stop hook (docs/DESIGN-fde-stage3-flow-integration.md,
//! piece 1, decisions D-1 / D-2).
//!
//! The hook reads the Stop payload on stdin. For every registered target whose
//! `owner.json` names the payload's `session_id`, completion is computed with
//! the very function `fde report` uses ([`crate::evidence::report`]); this
//! module never re-derives it.
//!
//! | outcome | stdout | exit |
//! |---|---|---|
//! | no owned target, or every owned target reports `Clean` | empty | 0 |
//! | an owned target is determined not done | `{"decision":"block","reason":...}` naming the root, the incomplete requirement ids and `fde report` | 0 |
//! | undeterminable (enumeration / owner / registration / evidence unreadable, missing `session_id`, unparsable stdin) and `stop_hook_active` is false | `{"decision":"block","reason":...}` | 0 |
//! | undeterminable and `stop_hook_active` is true | `{"systemMessage":reason}` (bounded allow, never silent) | 0 |
//!
//! A known-incomplete target blocks even on re-entry (it is a determined
//! fact, not a guess); only "cannot determine" is bounded by
//! `stop_hook_active`. A panic is fail-closed through
//! `harness_core::gate::run::run_guarded`. A stdout write failure exits 2
//! (block) rather than 0.
//!
//! Pieces 2 and 3 (D-2): a human-only unratified target (or an unreadable
//! `target.toml`) and an explicit user stop in the transcript allow with a
//! `systemMessage` ([`Outcome::Notice`]); a delegated-ratify unratified target
//! is still "not done" like in `fde report`.

use std::io::{IsTerminal, Read, Write};
use std::path::Path;

use harness_core::verdict::{Determination, Verdict};
use serde_json::{json, Value};

use crate::{delegate, evidence, owner, ratify, stop_intent, target};

/// What the hook decided, as a pure value (testable without a process).
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Allow silently.
    Allow,
    /// Allow, but say why on stdout as a `systemMessage` (never silent):
    /// waiting on a human ratification, an unreadable `target.toml`, or an
    /// explicit user stop.
    Notice(String),
    /// Block: a determined incomplete target.
    Block(String),
    /// Block unless `stop_hook_active`: could not determine.
    Undetermined(String),
}

/// The lines of a report naming the incomplete requirement ids.
fn id_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| l.starts_with("unresolved (") || l.starts_with("unmeasured ("))
        .collect()
}

/// Judge the owned targets of `session` under `state_dir`.
///
/// `user_stop` is the explicit-stop signal read from the transcript (piece 3):
/// it turns blocks into a notice, but only for the stop itself.
pub fn evaluate(state_dir: &Path, session: Option<&str>, user_stop: bool) -> Outcome {
    let session = match session {
        Some(s) if !s.trim().is_empty() => s,
        _ => {
            return Outcome::Undetermined(
                "the Stop payload has no usable session_id, so no owned target can be named"
                    .to_owned(),
            )
        }
    };
    let targets = match ratify::registered_targets(state_dir) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => {
            return Outcome::Undetermined(format!(
                "cannot enumerate the registered targets: {}",
                why.as_str()
            ))
        }
    };
    let mut blocks: Vec<String> = Vec::new();
    let mut undetermined: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for t in &targets {
        match owner::read(state_dir, &t.state_key) {
            owner::Owner::Unowned => continue,
            owner::Owner::Corrupt(why) => {
                undetermined.push(format!(
                    "target {}: owner.json is unreadable ({why}), so its owner is unknown",
                    t.root.display()
                ));
                continue;
            }
            owner::Owner::Owned(rec) if rec.owner != session => continue,
            owner::Owner::Owned(_) => {}
        }
        // Piece 2: human-only ratification (or an unreadable target.toml,
        // which fde resolves to human-only) cannot be completed by this
        // session, so blocking would deadlock; say so instead.
        let cfg = delegate::read_config(state_dir, &t.state_key);
        let unreadable = match &cfg {
            delegate::ConfigRead::Undetermined(why) => Some(why.clone()),
            _ => None,
        };
        match ratify::status(t, state_dir) {
            Determination::Known(ratify::Status::Unratified { .. }) => {
                if let Some(why) = unreadable {
                    notes.push(format!(
                        "target {}: not ratified, and its target.toml is unreadable ({why}); \
                         fde treats that as human-only ratification, so this stop waits for a human",
                        t.root.display()
                    ));
                    continue;
                }
                if cfg == delegate::ConfigRead::Set(delegate::RatifyMode::Human) {
                    notes.push(format!(
                        "target {}: waits for a human ratification (ratify = \"human\"); \
                         this session cannot ratify it",
                        t.root.display()
                    ));
                    continue;
                }
            }
            Determination::Known(ratify::Status::Ratified { .. }) => {
                if let Some(why) = unreadable {
                    notes.push(format!(
                        "target {}: its target.toml is unreadable ({why}), so evidence cannot run \
                         and this session cannot make progress; a human must fix target.toml",
                        t.root.display()
                    ));
                    continue;
                }
            }
            Determination::Undetermined(_) => {}
        }
        match evidence::report(t, state_dir) {
            Determination::Known(rep) => match &rep.verdict {
                Verdict::Clean(_) => {}
                Verdict::Violation(why) => {
                    let mut msg =
                        format!("target {} is not done: {}", t.root.display(), why.as_str());
                    for l in id_lines(&rep.text) {
                        msg.push_str("\n  ");
                        msg.push_str(l);
                    }
                    msg.push_str(&format!("\n  see: fde report {}", t.root.display()));
                    blocks.push(msg);
                }
                Verdict::Undetermined(u) => undetermined.push(format!(
                    "target {}: the completion verdict is undetermined: {}",
                    t.root.display(),
                    u.as_str()
                )),
            },
            Determination::Undetermined(why) => undetermined.push(format!(
                "target {}: cannot determine completion: {} (run `fde report {}`)",
                t.root.display(),
                why.as_str(),
                t.root.display()
            )),
        }
    }
    if user_stop && (!blocks.is_empty() || !undetermined.is_empty()) {
        let mut all = notes;
        all.extend(blocks);
        all.extend(undetermined);
        return Outcome::Notice(format!(
            "fde stop-gate: the user explicitly asked to stop, so this stop is allowed \
             although an owned target is not confirmed complete.\n{}",
            all.join("\n")
        ));
    }
    if !blocks.is_empty() {
        let mut all = blocks;
        all.extend(undetermined);
        return Outcome::Block(format!(
            "fde stop-gate: this session owns a target that is not complete.\n{}",
            all.join("\n")
        ));
    }
    if !undetermined.is_empty() {
        return Outcome::Undetermined(format!(
            "fde stop-gate: cannot determine completion of an owned target.\n{}",
            undetermined.join("\n")
        ));
    }
    if !notes.is_empty() {
        return Outcome::Notice(format!(
            "fde stop-gate: allowed this stop; an owned target needs a human.\n{}",
            notes.join("\n")
        ));
    }
    Outcome::Allow
}

/// The stdout JSON (and whether anything is printed) for `outcome`.
pub fn render(outcome: &Outcome, stop_hook_active: bool) -> Option<Value> {
    match outcome {
        Outcome::Allow => None,
        Outcome::Notice(m) => Some(json!({"systemMessage": m})),
        Outcome::Block(r) => Some(json!({"decision": "block", "reason": r})),
        Outcome::Undetermined(r) if !stop_hook_active => {
            Some(json!({"decision": "block", "reason": r}))
        }
        Outcome::Undetermined(r) => Some(json!({
            "systemMessage": format!("fde stop-gate allowed this stop without a verdict (re-entry): {r}")
        })),
    }
}

pub(crate) fn read_raw() -> std::io::Result<String> {
    let cap = harness_core::hook::MAX_STDIN_BYTES;
    let mut buf = Vec::new();
    std::io::stdin().take(cap + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > cap {
        return Err(std::io::Error::other(format!(
            "the payload on stdin exceeds {cap} bytes"
        )));
    }
    String::from_utf8(buf).map_err(|e| std::io::Error::other(e.to_string()))
}

/// The Stop hook entry. Never returns.
pub fn run() -> ! {
    let interactive = std::io::stdin().is_terminal();
    let raw = harness_core::gate::run::read_stop_payload_guarded("fde", interactive, read_raw());
    let payload: Option<Value> = serde_json::from_str(&raw).ok();
    let active = payload
        .as_ref()
        .and_then(|v| v.get("stop_hook_active"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let session = payload
        .as_ref()
        .and_then(|v| v.get("session_id"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    // Piece 3: a missing/unreadable transcript is "no stop intent" (restrictive).
    let user_stop = payload
        .as_ref()
        .and_then(|v| v.get("transcript_path"))
        .and_then(Value::as_str)
        .is_some_and(stop_intent::user_requested_stop);
    harness_core::gate::run::run_guarded("fde", interactive, active, move || {
        let outcome = if payload.is_none() {
            Outcome::Undetermined("the Stop payload on stdin is not valid JSON".to_owned())
        } else {
            match target::state_dir() {
                Determination::Known(dir) => evaluate(&dir, session.as_deref(), user_stop),
                Determination::Undetermined(why) => Outcome::Undetermined(format!(
                    "cannot resolve the fde state directory: {}",
                    why.as_str()
                )),
            }
        };
        if let Some(v) = render(&outcome, active) {
            let mut out = std::io::stdout();
            if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
                eprintln!("fde stop-gate: cannot write the decision to stdout");
                std::process::exit(2);
            }
        }
        std::process::exit(0)
    })
}

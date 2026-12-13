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
//! Not in this piece: waiting on a human ratification (piece 2). An owned,
//! unratified target is "not done" here like in `fde report`.

use std::io::{IsTerminal, Read, Write};
use std::path::Path;

use harness_core::verdict::{Determination, Verdict};
use serde_json::{json, Value};

use crate::{evidence, owner, ratify, target};

/// What the hook decided, as a pure value (testable without a process).
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Allow silently.
    Allow,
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
pub fn evaluate(state_dir: &Path, session: Option<&str>) -> Outcome {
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
    Outcome::Allow
}

/// The stdout JSON (and whether anything is printed) for `outcome`.
pub fn render(outcome: &Outcome, stop_hook_active: bool) -> Option<Value> {
    match outcome {
        Outcome::Allow => None,
        Outcome::Block(r) => Some(json!({"decision": "block", "reason": r})),
        Outcome::Undetermined(r) if !stop_hook_active => {
            Some(json!({"decision": "block", "reason": r}))
        }
        Outcome::Undetermined(r) => Some(json!({
            "systemMessage": format!("fde stop-gate allowed this stop without a verdict (re-entry): {r}")
        })),
    }
}

fn read_raw() -> std::io::Result<String> {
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
    harness_core::gate::run::run_guarded("fde", interactive, active, move || {
        let outcome = if payload.is_none() {
            Outcome::Undetermined("the Stop payload on stdin is not valid JSON".to_owned())
        } else {
            match target::state_dir() {
                Determination::Known(dir) => evaluate(&dir, session.as_deref()),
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

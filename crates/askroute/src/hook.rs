//! Stop hook. Order (A8): judge the final answer first; only a pending
//! question needs the transcript (turn has AskUserQuestion?). Every
//! undeterminable step blocks (CLAUDE.md §3), bounded by the per-session marker.

use serde_json::{json, Value};

use harness_core::hook::HookInput;
use harness_core::verdict::Determination;

use crate::detect;
use crate::state::Session;
use crate::transcript::Transcript;
use crate::vocab::Vocab;

fn emit_message(msg: &str) -> ! {
    println!("{}", json!({ "systemMessage": msg }));
    std::process::exit(0)
}

fn emit_block(reason: &str) -> ! {
    println!("{}", json!({ "decision": "block", "reason": reason }));
    std::process::exit(0)
}

/// Allow: silent, and the "previous stop was blocked" marker is cleared.
fn allow(session: Option<&Session>) -> ! {
    if let Some(s) = session {
        if let Err(e) = s.clear_marker() {
            eprintln!("askroute: block marker not cleared ({e})");
        }
    }
    std::process::exit(0)
}

/// The bounded block shared by pending questions and undetermined checks.
///
/// * `active == Some(false)`: first stop of a chain: record the marker, block.
/// * `active == Some(true)`: re-entry: marker present (our own previous block)
///   -> clear it and allow with a `systemMessage`; marker absent (another gate
///   blocked) -> record it and block; marker unreadable / unrecordable / no
///   usable session id -> allow with an explicit `systemMessage` (a block could
///   never be bounded).
/// * `active == None`: payload unparseable, so re-entry is unknowable: block
///   and record the marker so a following parseable re-entry can be bounded.
fn bounded_block(session: Option<&Session>, active: Option<bool>, reason: &str, detail: &str) -> ! {
    let record = |s: &Session| {
        if let Err(e) = s.record_marker() {
            eprintln!("askroute: block marker not recorded ({e})");
        }
    };
    match active {
        None | Some(false) => {
            if let Some(s) = session {
                record(s);
            }
            emit_block(reason)
        }
        Some(true) => {
            let Some(s) = session else {
                emit_message(&format!(
                    "askroute: the prose-question check did not pass ({detail}) and there is no usable session id to bound a block; this stop is allowed WITHOUT a passing check."
                ))
            };
            match s.marker_present() {
                Ok(true) => {
                    if let Err(e) = s.clear_marker() {
                        eprintln!("askroute: block marker not cleared ({e})");
                    }
                    emit_message(&format!(
                        "askroute: the prose-question check failed twice in a row ({detail}); this stop is allowed without a passing check."
                    ))
                }
                Ok(false) => match s.record_marker() {
                    Ok(()) => emit_block(reason),
                    Err(e) => emit_message(&format!(
                        "askroute: the prose-question check did not pass ({detail}), but the block marker could not be recorded ({e}), so a re-block could never be bounded; this stop is allowed WITHOUT a passing check."
                    )),
                },
                Err(e) => emit_message(&format!(
                    "askroute: the prose-question check did not pass ({detail}) and the block marker could not be read ({e}); this stop is allowed WITHOUT a passing check."
                )),
            }
        }
    }
}

const HOW_TO_FIX: &str = "最終回答に、人間への質問・判断依頼が散文のまま残っています。確認・判断が必要なら AskUserQuestion ツールで尋ねてください。尋ねる必要が無いなら、疑問文や「決めてほしいこと」の見出しを残さない形で結論を書き直してください。";

pub fn stop() -> ! {
    let interactive = std::io::IsTerminal::is_terminal(&std::io::stdin());
    let raw = harness_core::gate::run::read_stop_payload_guarded(
        "askroute",
        interactive,
        harness_core::hook::try_read_stdin(),
    );
    let hook = HookInput::parse(&raw);
    let stop_hook_active = hook.as_ref().is_some_and(|h| h.stop_hook_active);
    harness_core::gate::run::run_guarded("askroute", interactive, stop_hook_active, move || {
        stop_body(&raw, hook)
    });
    std::process::exit(0)
}

fn undetermined_block(session: Option<&Session>, active: Option<bool>, why: &str) -> ! {
    bounded_block(
        session,
        active,
        &format!("askroute: 最終回答に未決の質問があるか判定できませんでした ({why})。判定不能は block です。確認が必要な点が無いか見直し、必要なら AskUserQuestion で尋ねてから、もう一度終了してください。"),
        why,
    )
}

fn stop_body(raw: &str, hook: Option<HookInput>) -> ! {
    let session = Session::resolve(hook.as_ref());
    let payload: Option<Value> = serde_json::from_str(raw.trim()).ok();
    let (Some(input), Some(payload)) = (hook, payload) else {
        undetermined_block(session.as_ref(), None, "Stop payload unparseable")
    };
    let active = Some(input.stop_hook_active);
    let s = session.as_ref();

    let vocab = match Vocab::embedded() {
        Ok(v) => v,
        Err(e) => undetermined_block(s, active, &e),
    };

    // Transcript is loaded lazily (A8) and at most once.
    let mut transcript: Option<Result<Transcript, String>> = None;
    let path = input.transcript_path.clone();
    let load = |t: &mut Option<Result<Transcript, String>>| -> Result<(), String> {
        let r = t.get_or_insert_with(|| Transcript::load(&path));
        r.as_ref().map(|_| ()).map_err(|e| e.clone())
    };

    // Final answer: payload first, transcript only as a fallback.
    let from_payload = match payload.get("last_assistant_message") {
        Some(Value::String(t)) if !t.trim().is_empty() => Some(t.clone()),
        _ => None,
    };
    let answer = match from_payload {
        Some(t) => t,
        None => {
            if let Err(e) = load(&mut transcript) {
                undetermined_block(s, active, &e)
            }
            let tr = match &transcript {
                Some(Ok(t)) => t,
                _ => undetermined_block(s, active, "transcript unavailable"),
            };
            match tr.final_answer_fallback() {
                Ok(t) => t,
                Err(e) => undetermined_block(s, active, &e),
            }
        }
    };

    let evidence = match detect::judge(&answer, &vocab) {
        Determination::Known(None) => allow(s),
        Determination::Known(Some(ev)) => ev,
        Determination::Undetermined(u) => undetermined_block(s, active, u.as_str()),
    };

    // A pending question: was AskUserQuestion called in this turn?
    if let Err(e) = load(&mut transcript) {
        undetermined_block(
            s,
            active,
            &format!("a question is pending ({evidence}) and {e}"),
        )
    }
    let tr = match &transcript {
        Some(Ok(t)) => t,
        _ => undetermined_block(s, active, "transcript unavailable"),
    };
    match tr.turn_has_ask() {
        Determination::Known(true) => allow(s),
        Determination::Known(false) => bounded_block(
            s,
            active,
            &format!("askroute: {HOW_TO_FIX} (検出: {evidence})"),
            &evidence,
        ),
        Determination::Undetermined(u) => undetermined_block(
            s,
            active,
            &format!("a question is pending ({evidence}) and {}", u.as_str()),
        ),
    }
}

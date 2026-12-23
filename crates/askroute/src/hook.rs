//! Stop hook. Order (A8): judge the final answer first; only a pending
//! question needs the transcript (turn has AskUserQuestion?). Every
//! undeterminable step blocks (CLAUDE.md §3), bounded by the per-session marker.

use serde_json::{json, Value};

use harness_core::hook::HookInput;
use harness_core::verdict::Determination;

use crate::detect;
use crate::remaining;
use crate::state::Session;
use crate::transcript::Transcript;
use crate::vocab::Vocab;

fn emit_message(msg: &str) -> ! {
    println!("{}", json!({ "systemMessage": msg }));
    harness_core::gate::run::exit_allow()
}

fn emit_block(reason: &str) -> ! {
    harness_core::usage_log::record_gate_verdict_or_warn(
        harness_core::usage_log::Outcome::Block,
        None,
    );
    println!("{}", json!({ "decision": "block", "reason": reason }));
    std::process::exit(0)
}

/// Allow: silent, and the "previous stop was blocked" marker is cleared.
fn allow(session: Option<&Session>) -> ! {
    if let Some(s) = session {
        if let Err(e) = s.clear_marker() {
            eprintln!("askroute: block marker left in place ({e})");
        }
    }
    harness_core::gate::run::exit_allow()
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
            eprintln!("askroute: block marker unrecorded ({e})");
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
                    "askroute: the prose-question check failed ({detail}) and there is no usable session id to bound a block; this stop is allowed WITHOUT a passing check."
                ))
            };
            match s.marker_present() {
                Ok(true) => {
                    if let Err(e) = s.clear_marker() {
                        eprintln!("askroute: block marker left in place ({e})");
                    }
                    emit_message(&format!(
                        "askroute: the prose-question check failed twice in a row ({detail}); this stop is allowed without a passing check."
                    ))
                }
                Ok(false) => match s.record_marker() {
                    Ok(()) => emit_block(reason),
                    Err(e) => emit_message(&format!(
                        "askroute: the prose-question check failed ({detail}), but the block marker failed to be recorded ({e}), so a re-block could never be bounded; this stop is allowed WITHOUT a passing check."
                    )),
                },
                Err(e) => emit_message(&format!(
                    "askroute: the prose-question check failed ({detail}) and the block marker failed to be read ({e}); this stop is allowed WITHOUT a passing check."
                )),
            }
        }
    }
}

const HOW_TO_FIX: &str = "最終回答に、人間への質問・判断依頼が散文のまま残っています。確認・判断が必要なら AskUserQuestion ツールで尋ねてください。尋ねる必要が無いなら、疑問文や決定依頼の見出しを残さずに結論を書き直してください。";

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
    harness_core::gate::run::exit_allow()
}

fn undetermined_block(session: Option<&Session>, active: Option<bool>, why: &str) -> ! {
    bounded_block(
        session,
        active,
        &format!("askroute: 最終回答に保留中の質問があるか判定できませんでした ({why})。判定不能は block です。確認が必要な点が無いか見直し、必要なら AskUserQuestion で尋ねてから、もう一度終了してください。"),
        why,
    )
}

/// The three exits the remaining-work block names. No queue-style ids: the
/// only hand-off is a pending backlog id.
const REMAINING_EXITS: &str = "次のいずれかにしてください。(1) その作業をいま行う。(2) backlog に積み、その項目と同じ行に pending な backlog id（または open な want の id）をバッククォートで囲んで引用する。(3) ユーザーの判断が要るなら AskUserQuestion を最後の tool call にする（ユーザーの判断は AskUserQuestion で行う）。";

const MARKER_EXITS: &str = "最終回答の最後の行（空行を除く）を、次のいずれか 1 つだけにしてください (完了 / 引き継ぎ済み / ユーザーへの質問で停止の順):";

/// A5 (backlog 5bb217f9): while the backlog has an open item, the final answer
/// must end with a terminal marker. Open item (or cannot tell) and no marker
/// blocks, bounded by the shared re-entry marker; otherwise allow.
fn allow_with_marker(
    session: Option<&Session>,
    active: Option<bool>,
    has_marker: bool,
    cwd: Option<&std::path::Path>,
    vocab: &Vocab,
) -> ! {
    if has_marker {
        allow(session)
    }
    let why = match remaining::open_items(cwd) {
        remaining::OpenItems::No => allow(session),
        remaining::OpenItems::Yes => {
            "backlog に open (pending / claimed) な項目があります".to_string()
        }
        remaining::OpenItems::Undetermined(w) => {
            format!("open な backlog 項目の有無を判定できませんでした ({w})。判定不能は block です")
        }
    };
    bounded_block(
        session,
        active,
        &format!(
            "askroute: open item and no terminal marker: {why}。{MARKER_EXITS} {}",
            vocab.terminal_markers.join(" / ")
        ),
        "terminal marker missing",
    )
}

/// Allow, unless the remaining-work rule objects. That rule is unbounded: its
/// block neither records nor consumes the shared re-entry marker.
fn finish_allow(
    session: Option<&Session>,
    active: Option<bool>,
    has_marker: bool,
    answer: &str,
    input: &HookInput,
    vocab: &Vocab,
) -> ! {
    let cwd = (!input.cwd.trim().is_empty()).then(|| std::path::PathBuf::from(&input.cwd));
    let (items, unresolved, undetermined) = match remaining::judge(answer, cwd.as_deref(), vocab) {
        remaining::Outcome::Clean => {
            allow_with_marker(session, active, has_marker, cwd.as_deref(), vocab)
        }
        remaining::Outcome::Pending { items, unresolved } => (items, unresolved, None),
        remaining::Outcome::Undetermined { why, items } => (items, Vec::new(), Some(why)),
    };
    // AskUserQuestion exempts only when it is the LAST tool_use of the turn.
    let exempt = Transcript::load(&input.transcript_path)
        .map_err(|e| e.to_string())
        .and_then(|t| match t.last_tool_use_is_ask() {
            Determination::Known(b) => Ok(b),
            Determination::Undetermined(u) => Err(u.as_str().to_string()),
        });
    let mut note = String::new();
    match exempt {
        Ok(true) => allow_with_marker(session, active, has_marker, cwd.as_deref(), vocab),
        Ok(false) => {}
        Err(e) => note.push_str(&format!(" (transcript undetermined: {e})")),
    }
    let mut reason = format!(
        "askroute: 最終回答の残りの作業の節に、引き継ぎ先の無い項目があります: {}。",
        items.join(" / ")
    );
    if let Some(why) = undetermined {
        reason.push_str(&format!(
            "backlog への引き継ぎを判定できませんでした (undetermined: {why})。判定不能は block です。"
        ));
    }
    if !unresolved.is_empty() {
        reason.push_str(&format!(
            "pending の task にも captured の want にも解決できなかった id: {}。",
            unresolved.join(", ")
        ));
    }
    reason.push_str(REMAINING_EXITS);
    reason.push_str(&note);
    emit_block(&reason)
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

    // The terminal marker line is split off first: the other checks never see it.
    let (has_marker, body) = remaining::split_terminal_marker(&answer, &vocab);
    let answer = body.to_string();

    let evidence = match detect::judge(&answer, &vocab) {
        Determination::Known(None) => finish_allow(s, active, has_marker, &answer, &input, &vocab),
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
        Determination::Known(true) => finish_allow(s, active, has_marker, &answer, &input, &vocab),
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

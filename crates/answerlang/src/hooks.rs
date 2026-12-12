//! Hook entry points: SessionStart / UserPromptSubmit (layer 2, inject) and
//! Stop (layer 3, enforce).

use serde_json::json;

use harness_core::hook::HookInput;

use crate::config;
use crate::detect::{self, Target};
use crate::lang::Lang;
use crate::measure::{self, Outcome};
use crate::state::{Session, BLOCK, LAST_TEXT};
use crate::transcript;

pub const DIRECTIVE: &str = "answerlang: no language configured. Ask the user once with AskUserQuestion which language answers should use; offer the auto-detected language as the recommended option, then run `answerlang set --language <choice>`.";

pub fn language_line(lang: &str) -> String {
    format!(
        "Answers and conclusions: write them in {lang}. Keep code, identifiers, commit messages and verbatim quotes (gate messages, test output) in their original form."
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InjectEvent {
    SessionStart,
    UserPromptSubmit,
}

impl InjectEvent {
    fn name(self) -> &'static str {
        match self {
            InjectEvent::SessionStart => "SessionStart",
            InjectEvent::UserPromptSubmit => "UserPromptSubmit",
        }
    }
}

/// Say, visibly, that injection did not run — silence would read as "nothing
/// to inject".
fn inject_not_run(event: InjectEvent, why: &str) -> ! {
    let msg = format!("answerlang: language injection did NOT run ({why}).");
    eprintln!("{msg}");
    println!(
        "{}",
        json!({
            "systemMessage": msg,
            "hookSpecificOutput": {"hookEventName": event.name(), "additionalContext": msg}
        })
    );
    std::process::exit(0)
}

/// Layer 2. A panic inside is reported as "injection did NOT run" (never as
/// silent success).
pub fn inject(event: InjectEvent) -> ! {
    let r = std::panic::catch_unwind(|| inject_body(event));
    match r {
        Ok(()) => std::process::exit(0),
        Err(_) => inject_not_run(event, "internal error"),
    }
}

fn inject_body(event: InjectEvent) {
    let raw = match harness_core::hook::try_read_stdin() {
        Ok(s) => s,
        Err(e) => inject_not_run(event, &format!("stdin could not be read: {e}")),
    };
    let hook = HookInput::parse(&raw);
    if hook.is_none() {
        eprintln!(
            "answerlang: {} payload could not be parsed; prompt-based detection skipped",
            event.name()
        );
    }
    let loaded = config::load();
    let cfg = &loaded.config;
    if !cfg.enabled {
        return;
    }
    let session = Session::resolve(hook.as_ref());
    let auto = cfg.language == "auto";

    // Step 1 of auto detection.
    let prompt_lang = match (event, hook.as_ref()) {
        (InjectEvent::UserPromptSubmit, Some(h)) => {
            let d = crate::lang::detect_prompt(&h.prompt);
            match &session {
                Some(s) => {
                    if let Err(e) = detect::record_prompt(s, d) {
                        eprintln!(
                            "answerlang: prompt language not recorded ({e}); Stop will not see it"
                        );
                    }
                }
                None => eprintln!("answerlang: no usable session id; prompt language not recorded"),
            }
            d
        }
        _ => match &session {
            Some(s) if auto => match detect::recorded_prompt(s) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("answerlang: {e}");
                    None
                }
            },
            _ => None,
        },
    };

    if loaded.present && !cfg.inject {
        return;
    }
    let (target, _) = detect::resolve(&cfg.language, prompt_lang, session.as_ref());
    let mut parts: Vec<String> = Vec::new();
    if !loaded.present {
        parts.push(DIRECTIVE.to_string());
    }
    match &target {
        Target::Known(l) => parts.push(language_line(l.name())),
        Target::Unknown(name) => parts.push(language_line(name)),
        Target::Undetermined => {
            eprintln!("answerlang: target language undetermined (prompt, macOS UI language and LC_ALL/LC_MESSAGES/LANG gave nothing); no language line injected");
        }
    }
    if parts.is_empty() {
        return;
    }
    println!(
        "{}",
        json!({
            "hookSpecificOutput": {
                "hookEventName": event.name(),
                "additionalContext": parts.join("\n")
            }
        })
    );
}

// ---------------------------------------------------------------- Stop ----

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

/// FNV-1a 64 over the bytes plus the length: a stable digest of the final text.
fn text_digest(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}-{}", text.len())
}

fn clear_marker(session: Option<&Session>) {
    if let Some(s) = session {
        if let Err(e) = s.remove(BLOCK) {
            eprintln!("answerlang: block marker not cleared ({e})");
        }
    }
}

/// The bounded block shared by violations and undetermined checks.
///
/// * `active == Some(false)` (first stop of a chain): record the marker, block.
/// * `active == Some(true)` (re-entry): marker present → clear it and allow
///   with a `systemMessage` ("failed twice"); marker absent (another gate's
///   block set `stop_hook_active`) → record it and block; marker unreadable,
///   not recordable, or no usable session id → allow with an explicit
///   `systemMessage` (a block could never be bounded).
/// * `active == None` (payload unparseable, so `stop_hook_active` — the only
///   evidence of a re-entry — is unknown): always block, and record the marker
///   so that a following PARSEABLE re-entry can take the bounded allow. This
///   is unbounded only while every payload stays unparseable (restrictive
///   side, CLAUDE.md §3).
fn bounded_block(session: Option<&Session>, active: Option<bool>, reason: &str, detail: &str) -> ! {
    let twice = |extra: &str| -> String {
        format!("answerlang: the answer-language check failed twice in a row ({detail}); this stop is allowed without a passing check.{extra}")
    };
    match active {
        Some(false) => {
            if let Some(s) = session {
                if let Err(e) = s.write(BLOCK, "blocked") {
                    eprintln!("answerlang: block marker not recorded ({e})");
                }
            }
            emit_block(reason)
        }
        Some(true) => {
            let Some(s) = session else {
                emit_message(&format!(
                    "answerlang: the answer-language check did not pass ({detail}) and there is no usable session id to bound a re-block, so this stop is allowed WITHOUT a passing check."
                ))
            };
            match s.read(BLOCK) {
                Ok(Some(_)) => {
                    let extra = match s.remove(BLOCK) {
                        Ok(()) => String::new(),
                        Err(e) => format!(" (block marker could not be cleared: {e})"),
                    };
                    emit_message(&twice(&extra))
                }
                Ok(None) => match s.write(BLOCK, "blocked") {
                    Ok(()) => emit_block(reason),
                    Err(e) => emit_message(&format!(
                        "answerlang: the answer-language check did not pass ({detail}), but the block marker could not be recorded ({e}), so a re-block could never be bounded; this stop is allowed WITHOUT a passing check."
                    )),
                },
                Err(e) => emit_message(&format!(
                    "answerlang: the answer-language check did not pass ({detail}) and the block marker could not be read ({e}); this stop is allowed WITHOUT a passing check."
                )),
            }
        }
        None => {
            if let Some(s) = session {
                if let Err(e) = s.write(BLOCK, "blocked") {
                    eprintln!("answerlang: block marker not recorded ({e})");
                }
            }
            emit_block(reason)
        }
    }
}

/// Layer 3 entry: read stdin (a read error goes through harness-core's
/// fail-closed stdin policy), then run the check under `run_guarded` so a
/// panic blocks (bounded) instead of passing silently.
pub fn stop() -> ! {
    let interactive = std::io::IsTerminal::is_terminal(&std::io::stdin());
    let raw = harness_core::gate::run::read_stop_payload_guarded(
        "answerlang",
        interactive,
        harness_core::hook::try_read_stdin(),
    );
    let hook = HookInput::parse(&raw);
    let stop_hook_active = hook.as_ref().is_some_and(|h| h.stop_hook_active);
    harness_core::gate::run::run_guarded("answerlang", interactive, stop_hook_active, move || {
        let last = classify_last_message(&raw);
        stop_body(hook, last)
    });
    harness_core::gate::run::exit_allow()
}

/// The Stop payload's `last_assistant_message` field, classified.
#[derive(Debug, PartialEq, Eq)]
enum LastMessage {
    /// A non-blank string: the final answer, judged instead of the transcript.
    Text(String),
    /// Field missing or `null` (or the payload is not a JSON object):
    /// fall back to the transcript.
    Absent,
    /// Empty / whitespace-only string. Treated like `Absent` (transcript
    /// fallback) — never as a too-short clean pass.
    Blank,
    /// Present but not a string: undetermined (bounded block).
    Malformed(&'static str),
}

fn classify_last_message(raw: &str) -> LastMessage {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw.trim()) else {
        // Unparseable payloads are handled (blocked) by `stop_body` before
        // this value is consulted.
        return LastMessage::Absent;
    };
    match v.get("last_assistant_message") {
        None | Some(serde_json::Value::Null) => LastMessage::Absent,
        Some(serde_json::Value::String(s)) if s.trim().is_empty() => LastMessage::Blank,
        Some(serde_json::Value::String(s)) => LastMessage::Text(s.clone()),
        Some(serde_json::Value::Bool(_)) => LastMessage::Malformed("a boolean"),
        Some(serde_json::Value::Number(_)) => LastMessage::Malformed("a number"),
        Some(serde_json::Value::Array(_)) => LastMessage::Malformed("an array"),
        Some(serde_json::Value::Object(_)) => LastMessage::Malformed("an object"),
    }
}

fn stop_body(hook: Option<HookInput>, last: LastMessage) -> ! {
    // Operator escapes first (panic-free), per run_guarded's caller contract.
    let loaded = config::load();
    let cfg = &loaded.config;
    if !cfg.enabled || !cfg.enforce {
        harness_core::gate::run::exit_allow()
    }
    let session = Session::resolve(hook.as_ref());
    if !loaded.present {
        clear_marker(session.as_ref());
        emit_message(&format!(
            "answerlang: no answer language configured ({} absent), so the answer-language check did not run. Run `answerlang set --language <name>` to enable it.",
            loaded.path.display()
        ))
    }
    let Some(input) = hook else {
        bounded_block(
            session.as_ref(),
            None,
            "answerlang: the Stop hook payload could not be parsed, so the answer-language check could not run. Check that your final answer is in the configured language, then stop again.",
            "Stop payload unparseable",
        )
    };
    let active = Some(input.stop_hook_active);

    let prompt_lang = if cfg.language == "auto" {
        match session.as_ref().map(detect::recorded_prompt) {
            Some(Ok(l)) => l,
            Some(Err(e)) => bounded_block(
                session.as_ref(),
                active,
                &format!("answerlang: the target language could not be determined: {e}. Restate your final answer in the user's language, then stop again."),
                &e,
            ),
            None => None,
        }
    } else {
        None
    };
    let (target, _) = detect::resolve(&cfg.language, prompt_lang, session.as_ref());
    let lang: Lang = match target {
        Target::Known(l) => l,
        Target::Unknown(name) => {
            clear_marker(session.as_ref());
            emit_message(&format!(
                "answerlang: enforcement is unavailable for language {name:?} (no known script to measure); the answer-language check did not run."
            ))
        }
        Target::Undetermined => {
            eprintln!("answerlang: target language undetermined (prompt, macOS UI language and LC_ALL/LC_MESSAGES/LANG gave nothing)");
            clear_marker(session.as_ref());
            emit_message("answerlang: the target language is undetermined (no prompt script, macOS UI language or locale determined it), so the answer-language check did not run. Set it with `answerlang set --language <name>`.")
        }
    };

    let undetermined = |e: &str| -> ! {
        bounded_block(
            session.as_ref(),
            active,
            &format!("answerlang: the answer-language check could not run: {e}. Make sure your final answer is in {}, then stop again.", lang.name()),
            e,
        )
    };
    let (text, source) = match last {
        LastMessage::Text(t) => (t, "the Stop payload's last_assistant_message"),
        LastMessage::Malformed(kind) => undetermined(&format!(
            "the Stop payload's last_assistant_message is {kind}, not a string"
        )),
        LastMessage::Absent | LastMessage::Blank => {
            match transcript::last_assistant_text(&input.transcript_path) {
                Ok(t) if t.stale => undetermined(&format!(
                    "the Stop payload has no last_assistant_message and the last assistant text in the transcript {} is followed by a tool_result, so the final answer is not in the transcript",
                    input.transcript_path
                )),
                Ok(t) => (t.text, "the transcript"),
                Err(e) => undetermined(&e),
            }
        }
    };
    // Repeat check (ruling 2026-11-30: never emit the same message twice):
    // a final text byte-identical to the previous Stop's is blocked, bounded
    // by the same marker as every other block here.
    let digest = text_digest(&text);
    let mut repeated = false;
    if let Some(s) = session.as_ref() {
        match s.read(LAST_TEXT) {
            Ok(prev) => repeated = prev.as_deref() == Some(digest.as_str()),
            Err(e) => undetermined(&format!(
                "the previous final-text record could not be read ({e})"
            )),
        }
        if let Err(e) = s.write(LAST_TEXT, &digest) {
            eprintln!("answerlang: final-text record not written ({e})");
        }
    }
    if repeated {
        bounded_block(
            session.as_ref(),
            active,
            "answerlang: your final message is byte-identical to the previous Stop's final message. Do not emit the same status message twice: stay quiet while waiting and report only state changes.",
            "final message repeated",
        )
    }
    match measure::judge(&text, lang, cfg.min_share) {
        Outcome::TooShort(_) | Outcome::Clean(_) => {
            clear_marker(session.as_ref());
            harness_core::gate::run::exit_allow()
        }
        Outcome::Violation { counts, share } => {
            let name = lang.name();
            let reason = format!(
                "answerlang: your final answer (read from {source}) is not in {name}: only {pct:.0}% of its {letters} prose letters are in {name} script (minimum {min:.0}%). Restate your answer and conclusions in {name}. Keep code, identifiers, commit messages and verbatim quotes (gate messages, test output) in their original form.",
                pct = share * 100.0,
                letters = counts.letters,
                min = cfg.min_share * 100.0,
            );
            let detail = format!("final answer not in {name}");
            bounded_block(session.as_ref(), active, &reason, &detail)
        }
    }
}

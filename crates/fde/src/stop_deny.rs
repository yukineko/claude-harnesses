//! `fde stop-gate`, the unfiled-deny predicate
//! (docs/specs/gate-block-to-issue.md C2 / C3).
//!
//! In the current turn (since the last human prompt, as
//! [`crate::stop_intent::is_human_prompt`] defines it) a gate deny that is not
//! followed by a successful `backlog add` / `fde pending add` blocks the stop.
//! The verdict is folded into the [`Outcome`] of the other predicates, so the
//! hook still prints one JSON value.
//!
//! - deny: a `tool_result` with `is_error: true` whose text starts with
//!   `PreToolUse:<Tool> hook error:` and contains the filing command of
//!   [`harness_core::gate::issue_hint`]. A failed command that only prints the
//!   hint is wrapped as `Exit code N` by the harness, so it does not match.
//! - filing: a non-error result of a foreground Bash call whose LAST simple
//!   command is `backlog add` / `fde pending add`. A filing whose status is
//!   masked (followed by `| cmd`, `|| cmd`, `; cmd`, or backgrounded with `&`)
//!   does not count: the recorded result can look successful although the add
//!   failed, so the stop stays blocked (fail-closed, bug 4659370e).
//! - `stop_hook_active`: never blocks on its own, only adds a `systemMessage`.
//! - cannot determine (no path, unreadable, a corrupt line in the turn): a
//!   visible message, never a block of its own and never silence. It does not
//!   soften a block of another predicate.
//! - `isSidechain` lines count (deny and filing), but never start a turn.
//!   Subagent transcripts in separate files are not read.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};

use serde_json::Value;

use crate::stop_gate::Outcome;

/// Deny reasons quoted in the message, and characters kept of each.
const SHOWN: usize = 3;
const REASON_CHARS: usize = 300;

/// What the current turn of the transcript shows.
#[derive(Default)]
struct Turn {
    /// Deny reasons with no successful filing after them.
    unfiled: Vec<String>,
    /// Tool-use ids of filing commands awaiting their result.
    filing: HashSet<String>,
    corrupt: bool,
}

/// Fold the unfiled-deny verdict into `outcome`.
pub fn fold(outcome: Outcome, transcript_path: Option<&str>, stop_hook_active: bool) -> Outcome {
    let turn = match transcript_path.filter(|p| !p.is_empty()) {
        Some(p) => read_turn(p),
        None => Err("the Stop payload has no transcript_path".to_owned()),
    };
    let (message, block) = match turn {
        Err(why) => (undetermined(&why), false),
        Ok(t) if !t.unfiled.is_empty() => (deny_message(&t), !stop_hook_active),
        Ok(t) if t.corrupt => (
            undetermined("a transcript line of this turn is not valid JSON"),
            false,
        ),
        Ok(_) => return outcome,
    };
    let join = |prior: String| format!("{prior}\n{message}");
    match outcome {
        Outcome::Block(r) => Outcome::Block(join(r)),
        Outcome::Undetermined(r) => Outcome::Undetermined(join(r)),
        // Advisory and notice wording is never mixed into a block reason.
        _ if block => Outcome::Block(message),
        Outcome::Notice(n) => Outcome::Notice(join(n)),
        Outcome::Advisory(n) => Outcome::Advisory(join(n)),
        Outcome::Allow => Outcome::Notice(message),
    }
}

fn undetermined(why: &str) -> String {
    format!(
        "fde stop-gate: gate の deny が起票されたかを判定できなかった（{why}）。\
         deny があった場合は `backlog add` か `fde pending add` で課題にする。"
    )
}

fn deny_message(t: &Turn) -> String {
    let mut m = format!(
        "fde stop-gate: このターンの gate deny {} 件が、起票されないまま残っている。",
        t.unfiled.len()
    );
    for reason in t.unfiled.iter().take(SHOWN) {
        let short = harness_core::transcript::truncate_chars(reason, REASON_CHARS);
        m.push_str(&format!("\n- {short}"));
    }
    m.push('\n');
    m.push_str(harness_core::gate::issue_hint());
    m.push_str(" 人間の回答が要るものは `fde pending add` に積む。");
    if t.corrupt {
        m.push_str("（transcript の一部の行は読めず、判定できなかった）");
    }
    m
}

/// Stream the transcript, keeping only the current turn. Any IO error means the
/// transcript was not read to its end: `Err`.
fn read_turn(path: &str) -> Result<Turn, String> {
    let file = File::open(path).map_err(|e| format!("cannot open the transcript: {e}"))?;
    let mut reader = BufReader::new(file);
    let mut turn = Turn::default();
    let mut buf = Vec::new();
    let (mut parsed, mut torn) = (false, false);
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("cannot read the transcript to its end: {e}"))?;
        if n == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(&line) {
            Ok(o) => {
                parsed = true;
                scan(&o, &mut turn);
            }
            // The transcript is appended to live: an unterminated last line is
            // a write in progress.
            Err(_) if !line.ends_with('\n') => torn = true,
            Err(_) => turn.corrupt = true,
        }
    }
    turn.corrupt |= torn && !parsed;
    Ok(turn)
}

fn scan(line: &Value, turn: &mut Turn) {
    let sidechain = line.get("isSidechain").and_then(Value::as_bool) == Some(true);
    if !sidechain && crate::stop_intent::is_human_prompt(line) {
        *turn = Turn::default();
        return;
    }
    let Some(blocks) = line.pointer("/message/content").and_then(Value::as_array) else {
        return;
    };
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("tool_use") if is_filing_call(block) => {
                if let Some(id) = block.get("id").and_then(Value::as_str) {
                    turn.filing.insert(id.to_owned());
                }
            }
            Some("tool_result") => scan_result(block, turn),
            _ => {}
        }
    }
}

fn scan_result(block: &Value, turn: &mut Turn) {
    let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
    let id = block.get("tool_use_id").and_then(Value::as_str);
    let filing = id.is_some_and(|id| turn.filing.remove(id));
    if !failed {
        if filing {
            turn.unfiled.clear();
        }
        return;
    }
    let text = crate::stop_intent::tool_result_text(block);
    let first = text.lines().next().unwrap_or("");
    if text.starts_with("PreToolUse:")
        && first.contains(" hook error:")
        && text.contains(filing_marker())
    {
        turn.unfiled.push(text);
    }
}

/// `backlog add --untestable`, taken from the hint every gate appends.
fn filing_marker() -> &'static str {
    let hint = harness_core::gate::issue_hint();
    hint.split('`')
        .nth(1)
        .and_then(|command| command.split(" \"").next())
        .unwrap_or(hint)
}

/// A foreground Bash call whose LAST simple command is `backlog add` or
/// `fde pending add`, so that its exit status reaches the tool result
/// unmasked (`cd d && backlog add ...` counts). A filing followed by a pipe,
/// `||`, `;`/`&&` + another command, or a trailing `&` does not count (the
/// recorded result may look successful while the add failed; fail-closed:
/// the stop stays blocked, bug 4659370e). A mention in an argument or a
/// here-document body does not count, and neither does a command that does
/// not lex. Not checked: the `added: <id>` success line; the success side of
/// `scan_result` reads only `is_error`, and the existing C2 tests record a
/// plain `ok` result for a successful add (so requiring the line is a
/// separate change).
fn is_filing_call(block: &Value) -> bool {
    if block.get("name").and_then(Value::as_str) != Some("Bash") {
        return false;
    }
    if block
        .pointer("/input/run_in_background")
        .and_then(Value::as_bool)
        == Some(true)
    {
        return false;
    }
    let Some(command) = block.pointer("/input/command").and_then(Value::as_str) else {
        return false;
    };
    let stripped = crate::heredoc::strip_inert_bodies(command);
    // The status of a command list is the status of its last command, so a
    // filing call that is followed by anything (`| tail`, `|| true`,
    // `; echo`) or that is backgrounded (`&`) has its failure masked.
    if stripped.trim_end().ends_with('&') && !stripped.trim_end().ends_with("&&") {
        return false;
    }
    crate::bashwords::simple_commands(&stripped)
        .is_some_and(|commands| commands.last().is_some_and(|words| is_filing(words)))
}

fn is_filing(words: &[Option<String>]) -> bool {
    let mut words = words
        .iter()
        .map(|w| w.as_deref())
        .skip_while(|w| w.is_some_and(|w| w.contains('=') && !w.starts_with('-')));
    let Some(Some(program)) = words.next() else {
        return false;
    };
    let rest: Vec<Option<&str>> = words.collect();
    if rest.iter().any(|w| matches!(w, Some("--help" | "-h"))) {
        return false;
    }
    match program.rsplit('/').next() {
        Some("backlog") => rest.starts_with(&[Some("add")]),
        Some("fde") => rest.starts_with(&[Some("pending"), Some("add")]),
        _ => false,
    }
}

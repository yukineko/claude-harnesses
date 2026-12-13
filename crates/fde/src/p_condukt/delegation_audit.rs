//! Tier 2 delegation-record advisory: an independent, non-LLM-controlled check
//! that inspects the session's own transcript (Stop hook's `transcript_path`)
//! to catch a `/flow`-driven condukt run completing without the LLM ever
//! calling `fugu-router record` for it. Tier 1 (`fugu-router audit-recent`)
//! relies on the LLM remembering to self-verify; this tier catches the case
//! where it forgets to even try.
//!
//! Both firing conditions below only trust **actually executed Bash tool_use
//! invocations** (`message.content[].type == "tool_use"` with
//! `name == "Bash"`, reading `input.command`), never raw substring matches
//! over the whole transcript text. The transcript also contains the `/flow`
//! skill's own Markdown documentation verbatim (injected as ordinary
//! assistant/user prose when the skill file is read), which quotes example
//! commands like `fugu-router record --class "flow-delegation" --delegation
//! <fork|inline>` and `backlog lock acquire` as *instructions*, not as
//! executed commands. A raw substring search cannot tell those apart from a
//! real invocation and fires a false alarm on doc text alone — this module
//! only looks at genuine `tool_use` Bash command strings.

use std::path::Path;

use regex::Regex;
use serde_json::Value;

/// Matches a condukt run id: `run-YYYYMMDD-HHMMSS-<pid>` (see
/// `condukt::main::default_run_id`), anchored to a word boundary on both
/// sides so it doesn't partially match inside a longer token.
// A compile-time-constant literal pattern: it cannot fail at runtime, and
// the audit exercises it on every run in the stage3_p6 tests.
#[allow(clippy::expect_used)]
fn run_id_pattern() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"run-\d{8}-\d{6}-\d+").expect("static regex is valid"))
}

/// Extract the `command` string of every top-level Bash `tool_use` invocation
/// in the transcript, plus the text content of every `tool_result` that
/// followed one. Both are trustworthy evidence of *actually executed* shell
/// commands and their *actually observed* output — unlike assistant/user
/// prose, which can contain the same substrings quoted as documentation.
///
/// Streams the file line-by-line (one JSON value per line) rather than
/// loading it whole; a corrupt/non-JSON line is skipped rather than aborting
/// the scan (best-effort, fail-soft — see module doc).
fn bash_tool_events(text: &str) -> (Vec<String>, Vec<String>) {
    let mut commands = Vec::new();
    let mut results = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let obj: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Some(content) = obj.get("message").and_then(|m| m.get("content")) else {
            continue;
        };
        let Some(blocks) = content.as_array() else {
            continue;
        };
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") if block.get("name").and_then(Value::as_str) == Some("Bash") => {
                    if let Some(cmd) = block
                        .get("input")
                        .and_then(|i| i.get("command"))
                        .and_then(Value::as_str)
                    {
                        commands.push(cmd.to_string());
                    }
                }
                Some("tool_result") => {
                    // `content` on a tool_result is either a bare string or an
                    // array of `{type: "text", text: "..."}` blocks.
                    match block.get("content") {
                        Some(Value::String(s)) => results.push(s.clone()),
                        Some(Value::Array(items)) => {
                            for item in items {
                                if let Some(t) = item.get("text").and_then(Value::as_str) {
                                    results.push(t.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    (commands, results)
}

/// Which condukt run id(s) did THIS session's own transcript actually drive?
///
/// Scans genuine executed Bash `tool_use` commands (e.g. `condukt state
/// init`, `condukt state resume-context --run <RID>`, `condukt state set
/// --run <RID> ...`) for a `--run <run-id>` argument, and scans the text of
/// the `tool_result`s that followed such commands (e.g. the bare run id
/// `condukt state init` prints to stdout) for the same `run-YYYYMMDD-HHMMSS-
/// <pid>` shape. Ignores assistant/user prose entirely — a run id can only be
/// recovered from something the harness actually executed or actually
/// observed, never from a doc/example quoting one.
///
/// Returns an empty `Vec` (never panics) on any read/parse failure or when no
/// run id is found — callers must treat that as "undetermined" and fail soft
/// (see [`missing_delegation_record`]).
pub fn extract_flow_run_ids(text: &str) -> Vec<String> {
    let (commands, results) = bash_tool_events(text);
    let re = run_id_pattern();

    let mut ids: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut push_unique = |id: &str| {
        if seen.insert(id.to_string()) {
            ids.push(id.to_string());
        }
    };

    for cmd in &commands {
        // Only trust run ids from commands that are actually condukt
        // invocations, not any Bash command that happens to mention the
        // shape (defense in depth beyond the tool_use/prose split above).
        if !cmd.contains("condukt") {
            continue;
        }
        for m in re.find_iter(cmd) {
            push_unique(m.as_str());
        }
    }
    for out in &results {
        for m in re.find_iter(out) {
            push_unique(m.as_str());
        }
    }

    ids
}

/// Fail-soft check: does this session's transcript show `/flow` drove a
/// condukt run to completion without ever calling `fugu-router record` (with
/// `--class flow-delegation` or `--delegation`)? Returns `false` on any
/// read/parse failure or when any of the three firing conditions isn't met —
/// never panics, never blocks the Stop turn.
///
/// Firing requires ALL of:
/// 1. The transcript shows an executed Bash `tool_use` command containing
///    `"backlog lock acquire"` — proof this session was `/flow`-driven
///    (flow's SKILL.md Step 2 always calls this). Matching only actual
///    `tool_use` command strings (not raw transcript text) means the
///    skill's own documentation quoting this command as an example doesn't
///    count as evidence.
/// 2. At least one condukt run id this session's transcript actually shows
///    it interacting with ([`extract_flow_run_ids`]) reached a terminal
///    state on at least one task
///    ([`super::condukt::has_completed_tasks_for_run`]) — a completion
///    happened, scoped to a run THIS session drove, not merely the newest
///    run file on disk (which could belong to a concurrent, unrelated
///    session — see `condukt::has_completed_tasks_for_run`'s doc comment).
///    If no run id can be extracted at all, this condition is treated as
///    unmet (fail soft: undetermined never fires this advisory).
/// 3. No executed Bash `tool_use` command mentions both `"fugu-router
///    record"` and (`"flow-delegation"` or `"--delegation"`) — no evidence a
///    delegation record call was ever actually run (as opposed to merely
///    quoted in prose/documentation).
pub fn missing_delegation_record(transcript_path: &str, cwd: &Path) -> bool {
    if transcript_path.is_empty() {
        return false;
    }
    let text = match std::fs::read_to_string(transcript_path) {
        Ok(t) => t,
        Err(_) => return false,
    };

    let (commands, _results) = bash_tool_events(&text);

    let flow_driven = commands.iter().any(|c| c.contains("backlog lock acquire"));
    if !flow_driven {
        return false;
    }

    let run_ids = extract_flow_run_ids(&text);
    if run_ids.is_empty() {
        // Undetermined which run (if any) this session drove — fail soft,
        // never fire on a suspicion we can't attribute to this session.
        return false;
    }
    let any_completed = run_ids
        .iter()
        .any(|rid| super::condukt::has_completed_tasks_for_run(cwd, rid));
    if !any_completed {
        return false;
    }

    let has_record = commands.iter().any(|c| {
        c.contains("fugu-router record")
            && (c.contains("flow-delegation") || c.contains("--delegation"))
    });

    !has_record
}

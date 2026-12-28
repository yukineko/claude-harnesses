//! `fde prompt-submit` (UserPromptSubmit) and `fde pre-compact` (PreCompact):
//! ported from autoflow's A6/A7 (crates/autoflow/src/flow_bypass.rs and
//! `pre_compact_run` / `prompt_submit_run`), docs/DESIGN-fde-stage3-flow-integration.md
//! piece 7.
//!
//! prompt-submit has a verdict (it blocks prompts), so every "cannot
//! determine" resolves to block (CLAUDE.md section 3): an unparseable or
//! non-object payload, a non-string `prompt`, and a `/flow`-family prompt whose
//! `permission_mode` is absent or not a string. Only a positive observation
//! passes: a prompt that is observably not an invocation, or an invocation
//! whose `permission_mode` is exactly `bypassPermissions`.
//!
//! pre-compact writes a per-session resume marker under the fde state dir
//! (`<state>/compact-resume/<hex session id>`), but only when this session
//! owns an fde target (`owner.json` names it: the fact `fde stop-gate` uses).
//! It never blocks compaction; an undeterminable answer is a `systemMessage`
//! containing 判定不能 and no marker. pre-compact is not a verdict hook: it
//! runs under `harness_core::hook::run_hook`, so a panic inside it is
//! swallowed (exit 0) and leaves neither a marker nor a message — the only
//! consequence is that no resume note is injected after that compact. The next accepted prompt-submit of that
//! session injects the resume note once and deletes the marker; a blocked
//! prompt does not consume it.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;
use serde_json::{json, Value};

use crate::{owner, ratify, target};

/// The only permission mode in which the flow family may run.
const BYPASS_MODE: &str = "bypassPermissions";

const RESUME_INJECT: &str = "直前に /compact したため fde のループを継続します: 中断した /flow (または /fde:loop) を次の一手から再開せよ（この session の fde target と証跡は保持済み）。";

/// Whether `prompt` invokes the flow family: its first whitespace-delimited
/// token is `/flow`, `/flow:<skill>` or `/fde:loop`, or the whole prompt is a
/// bare `/fde` / `/fde:fde` with no further word (noarg-loop R2: a bare `/fde`
/// runs the /fde:loop procedure, crates/fde/skills/fde/SKILL.md).
pub fn is_flow_invocation(prompt: &str) -> bool {
    let mut words = prompt.split_whitespace();
    let first = words.next().unwrap_or("");
    if (first == "/fde" || first == "/fde:fde") && words.next().is_none() {
        return true;
    }
    first == "/flow" || first.starts_with("/flow:") || first == "/fde:loop"
}

fn not_bypass_reason(mode: Option<&str>) -> String {
    let observed = match mode {
        Some(m) => format!("現在の permission_mode は {m:?} です"),
        None => "permission_mode が hook payload に無い、または文字列ではなく、現在のモードを判定できません（判定不能）"
            .to_string(),
    };
    format!(
        "fde: /flow と /fde:loop と引数なしの /fde は {BYPASS_MODE} モードでのみ実行します（{observed}）。\n\
         Shift+Tab で {BYPASS_MODE} に切り替えてから、もう一度送ってください。"
    )
}

/// Decide a UserPromptSubmit payload: `Some(reason)` = block, `None` = pass.
pub fn decide(raw: &str) -> Option<String> {
    let value: Value = match serde_json::from_str(raw.trim()) {
        Ok(v @ Value::Object(_)) => v,
        Ok(_) | Err(_) => {
            return Some(
                "fde: UserPromptSubmit の hook payload を解釈できず、このプロンプトが \
                 /flow / /fde:loop かどうかを判定できません（判定不能のためブロック）。"
                    .to_string(),
            )
        }
    };
    let prompt = match value.get("prompt") {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => {
            return Some(
                "fde: hook payload の prompt が文字列ではなく、このプロンプトが \
                 /flow / /fde:loop かどうかを判定できません（判定不能のためブロック）。"
                    .to_string(),
            )
        }
    };
    if !is_flow_invocation(prompt) {
        return None;
    }
    match value.get("permission_mode").and_then(Value::as_str) {
        Some(BYPASS_MODE) => None,
        mode => Some(not_bypass_reason(mode)),
    }
}

fn session_of(raw: &str) -> Option<String> {
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    let s = v.get("session_id")?.as_str()?;
    if s.trim().is_empty() {
        None
    } else {
        Some(s.to_owned())
    }
}

fn marker_path(state_dir: &Path, session: &str) -> PathBuf {
    let hex: String = session.bytes().map(|b| format!("{b:02x}")).collect();
    state_dir.join("compact-resume").join(hex)
}

/// Delete this session's marker. `Known(true)` = it existed (consumed).
fn consume_marker(state_dir: &Path, session: &str) -> Determination<bool> {
    match std::fs::remove_file(marker_path(state_dir, session)) {
        Ok(()) => Determination::known(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::known(false),
        Err(e) => Determination::undetermined(format!("cannot consume the resume marker: {e}")),
    }
}

/// Whether `session` owns a registered target: `Known(true)` only on an
/// observed owner match.
fn session_owns_target(state_dir: &Path, session: &str) -> Determination<bool> {
    let targets = match ratify::registered_targets(state_dir) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => {
            return Determination::undetermined(format!(
                "cannot enumerate the registered targets: {}",
                why.as_str()
            ))
        }
    };
    let mut unknown: Option<String> = None;
    for t in &targets {
        match owner::read(state_dir, &t.state_key) {
            owner::Owner::Unowned => {}
            owner::Owner::Corrupt(why) => {
                unknown = Some(format!(
                    "target {}: owner.json is unreadable ({why})",
                    t.root.display()
                ));
            }
            owner::Owner::Owned(rec) if rec.owner == session => return Determination::known(true),
            owner::Owner::Owned(_) => {}
        }
    }
    match unknown {
        Some(why) => Determination::undetermined(why),
        None => Determination::known(false),
    }
}

/// PreCompact core: `Some(message)` = a user-visible `systemMessage`.
pub fn pre_compact_run(raw: &str, state: Determination<PathBuf>) -> Option<String> {
    let undetermined = |why: &str| {
        Some(format!(
            "fde: /compact 後の flow 自動再開を判定できませんでした（判定不能）: {why}\n\
             再開マーカーは書いていません。/flow や /fde:loop を回していた場合は手動で再開してください。"
        ))
    };
    let Some(session) = session_of(raw) else {
        return undetermined("PreCompact payload に使える session_id がありません");
    };
    let dir = match state {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => {
            return undetermined(&format!(
                "cannot resolve the fde state directory: {}",
                why.as_str()
            ))
        }
    };
    match session_owns_target(&dir, &session) {
        Determination::Known(true) => {
            let p = marker_path(&dir, &session);
            let written = p
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&p, b"resume\n"));
            match written {
                Ok(()) => None,
                Err(e) => undetermined(&format!("cannot write the resume marker: {e}")),
            }
        }
        Determination::Known(false) => None,
        Determination::Undetermined(why) => undetermined(why.as_str()),
    }
}

fn print_json(v: &Value) {
    let mut out = std::io::stdout();
    if writeln!(out, "{v}").and_then(|()| out.flush()).is_err() {
        eprintln!("fde: cannot write the hook output to stdout");
        std::process::exit(2);
    }
}

fn read_raw_or_empty() -> String {
    // A read failure is "unparseable": decide("") blocks with 判定不能.
    crate::stop_gate::read_raw().unwrap_or_default()
}

/// The UserPromptSubmit hook entry. Never returns.
pub fn run_prompt_submit() -> ! {
    let _interactive = std::io::stdin().is_terminal();
    let raw = read_raw_or_empty();
    harness_core::gate::run::run_guarded("fde", _interactive, false, move || {
        if let Some(reason) = decide(&raw) {
            // A blocked prompt is erased; its resume marker stays owed.
            // DoD-C3 R2: the body exits itself, so the wrapper never records
            // its verdict; record the block before the exit.
            harness_core::usage_log::record_gate_verdict_or_warn(
                harness_core::usage_log::Outcome::Block,
                None,
            );
            print_json(&json!({"decision": "block", "reason": reason}));
            std::process::exit(0)
        }
        // c497e183: a prompt is proof the session is alive; refresh its driver
        // heartbeat so a long wait cannot let the registration be reaped. A
        // failure is surfaced (systemMessage), never swallowed.
        let hb_note = crate::p_driver::heartbeat_note(
            session_of(&raw).as_deref(),
            serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| v.get("cwd").and_then(|c| c.as_str()).map(str::to_owned))
                .as_deref(),
        );
        let mut out: Option<serde_json::Value> = None;
        if let Some(session) = session_of(&raw) {
            let unknown = |why: &str| {
                json!({"systemMessage": format!(
                    "fde: 再開マーカーを判定できませんでした（判定不能）: {why}"
                )})
            };
            out = match target::state_dir() {
                Determination::Known(dir) => match consume_marker(&dir, &session) {
                    Determination::Known(true) => Some(json!({
                        "hookSpecificOutput": {
                            "hookEventName": "UserPromptSubmit",
                            "additionalContext": RESUME_INJECT,
                        }
                    })),
                    Determination::Known(false) => None,
                    Determination::Undetermined(why) => Some(unknown(why.as_str())),
                },
                Determination::Undetermined(why) => Some(unknown(why.as_str())),
            };
        }
        if let Some(note) = hb_note {
            let mut v = out.unwrap_or_else(|| json!({}));
            let msg = match v.get("systemMessage").and_then(|m| m.as_str()) {
                Some(m) => format!("{m}\n{note}"),
                None => note,
            };
            v["systemMessage"] = json!(msg);
            out = Some(v);
        }
        if let Some(v) = out {
            print_json(&v);
        }
        // The allow is likewise recorded here: `exit` bypasses the wrapper.
        harness_core::gate::run::exit_allow()
    })
}

/// The PreCompact hook entry. Never returns; never blocks compaction.
pub fn run_pre_compact() -> ! {
    harness_core::hook::run_hook(|| {
        let raw = read_raw_or_empty();
        if let Some(msg) = pre_compact_run(&raw, target::state_dir()) {
            print_json(&json!({"systemMessage": msg}));
        }
    })
}

//! Transcript (JSONL) reading: turn boundary (A2), AskUserQuestion detection,
//! last assistant text. Anything unreadable is an `Err` / `Undetermined`, never
//! an empty transcript (an empty one would read as "no AskUserQuestion", i.e.
//! a confident answer from no evidence).

use serde_json::Value;

use harness_core::verdict::Determination;

/// Prefix Claude Code puts on the user entry that carries Stop-hook feedback.
/// (Assumed shape, A2 — not observed against the live Claude Code here.)
const STOP_FEEDBACK_PREFIX: &str = "Stop hook feedback:";

pub struct Transcript {
    entries: Vec<Value>,
}

impl Transcript {
    /// Every non-blank line must parse, except a torn FINAL line (a write in
    /// progress), which is ignored.
    pub fn load(path: &str) -> Result<Transcript, String> {
        if path.trim().is_empty() {
            return Err("transcript_path is empty".into());
        }
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("transcript {path} is unreadable: {e}"))?;
        let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut entries = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            match serde_json::from_str::<Value>(line) {
                Ok(v) => entries.push(v),
                Err(_) if i + 1 == lines.len() => {}
                Err(e) => {
                    return Err(format!("transcript line {} is invalid JSON ({e})", i + 1));
                }
            }
        }
        Ok(Transcript { entries })
    }

    fn blocks(entry: &Value) -> Vec<Value> {
        match entry.pointer("/message/content") {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(s)) => vec![serde_json::json!({"type":"text","text":s})],
            _ => Vec::new(),
        }
    }

    fn text_of(entry: &Value) -> Option<String> {
        let texts: Vec<String> = Self::blocks(entry)
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().map(str::to_string))
            .collect();
        if texts.is_empty() {
            None
        } else {
            Some(texts.join("\n"))
        }
    }

    /// A real user utterance starts a turn: a user entry with a text block that
    /// is neither `isMeta` nor a Stop-hook feedback injection.
    fn is_turn_start(entry: &Value) -> bool {
        if entry["type"] != "user" || entry["isMeta"].as_bool().unwrap_or(false) {
            return false;
        }
        match Self::text_of(entry) {
            Some(t) => !t.trim_start().starts_with(STOP_FEEDBACK_PREFIX),
            None => false,
        }
    }

    fn has_tool_result(entry: &Value) -> bool {
        entry["type"] == "user"
            && Self::blocks(entry)
                .iter()
                .any(|b| b["type"] == "tool_result")
    }

    /// Did an `AskUserQuestion` tool_use occur after the last real user
    /// utterance? Undetermined when no such utterance exists.
    pub fn turn_has_ask(&self) -> Determination<bool> {
        let Some(start) = self.entries.iter().rposition(Self::is_turn_start) else {
            return Determination::undetermined(
                "no real user text entry in the transcript: the turn boundary is undecidable",
            );
        };
        let asked = self.entries[start + 1..].iter().any(|e| {
            e["type"] == "assistant"
                && Self::blocks(e)
                    .iter()
                    .any(|b| b["type"] == "tool_use" && b["name"] == "AskUserQuestion")
        });
        Determination::known(asked)
    }

    /// Is the last assistant `tool_use` of the current turn an
    /// `AskUserQuestion`? `Known(false)` also when the turn has no tool_use at
    /// all. Undetermined when no real user utterance exists.
    pub fn last_tool_use_is_ask(&self) -> Determination<bool> {
        let Some(start) = self.entries.iter().rposition(Self::is_turn_start) else {
            return Determination::undetermined(
                "no real user text entry in the transcript: the turn boundary is undecidable",
            );
        };
        let last = self.entries[start + 1..]
            .iter()
            .filter(|e| e["type"] == "assistant")
            .flat_map(Self::blocks)
            .rfind(|b| b["type"] == "tool_use");
        Determination::known(last.is_some_and(|b| b["name"] == "AskUserQuestion"))
    }

    /// Last assistant text, as a transcript-fallback final answer. `Err` when
    /// there is none, or when a later `tool_result` shows the final answer has
    /// not been flushed to the transcript yet (stale).
    pub fn final_answer_fallback(&self) -> Result<String, String> {
        let Some(idx) = self
            .entries
            .iter()
            .rposition(|e| e["type"] == "assistant" && Self::text_of(e).is_some())
        else {
            return Err("no last_assistant_message and no assistant text in the transcript".into());
        };
        if let Some(tr) = self.entries.iter().rposition(Self::has_tool_result) {
            if tr > idx {
                return Err(
                    "no last_assistant_message and the transcript's last assistant text precedes the last tool_result (stale: the final answer is still unflushed)".into(),
                );
            }
        }
        Self::text_of(&self.entries[idx]).ok_or_else(|| "assistant text vanished".to_string())
    }
}

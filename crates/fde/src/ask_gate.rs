//! `fde ask-gate`: PreToolUse entry for `AskUserQuestion` only (spec
//! autonomy-enforce-1 R1-R3). It reads `tool_input.questions[]` and nothing
//! else from the payload, and denies only:
//!
//! * R2: a question with an option label ending in `(Recommended)` whose text
//!   declares neither `[close-call: <non-empty reason>]` nor
//!   `[irreversible: <delete|production|payment|external-send|customer-submission>]`;
//! * R3: a question carrying `[push-grant <url> <ref> <sha>]` whose url is one
//!   the delegated grant would accept from `<account home>/.fde/push.toml`,
//!   while `<account home>/.fde/push-human.toml` does not exist. A `push.toml`
//!   that `fde push-grant --delegated` itself would refuse (absent, unreadable,
//!   broken, not a regular file, `push` other than `"delegated"`) is an allow:
//!   denying there would point at a command that cannot succeed.
//!
//! A question carrying a fde human-path marker (`[fde-ratify `, `[fde-forget `,
//! `[fde-handover `; a `ratify = "human"` ratification is asked with
//! `[fde-ratify `) is exempt from both.
//!
//! A payload that cannot be judged (not JSON, no `tool_input.questions`
//! array) or a panic is a deny: see [`crate::hint_gate`]. The declarations are
//! self-declared and not verified.

use serde_json::Value;

use crate::{ask, push_delegate};

const HUMAN_MARKERS: [&str; 3] = ["[fde-ratify ", "[fde-forget ", "[fde-handover "];
const IRREVERSIBLE: [&str; 5] = [
    "delete",
    "production",
    "payment",
    "external-send",
    "customer-submission",
];

/// The deny reason for the payload (`Ok(Some)`), allow (`Ok(None)`), or `Err`
/// when the payload cannot be judged (not JSON / no `tool_input.questions`
/// array): the caller denies that (CLAUDE.md 3).
pub fn decide(payload: &str) -> Result<Option<String>, String> {
    let v: Value = serde_json::from_str(payload).map_err(|e| format!("not valid JSON: {e}"))?;
    let questions = v
        .get("tool_input")
        .and_then(|t| t.get("questions"))
        .and_then(Value::as_array)
        .ok_or_else(|| "no tool_input.questions array in the payload".to_string())?;
    Ok(questions.iter().find_map(judge))
}

fn judge(q: &Value) -> Option<String> {
    let text = q.get("question")?.as_str()?;
    if HUMAN_MARKERS.iter().any(|m| text.contains(m)) {
        return None;
    }
    push_reason(text).or_else(|| recommended_reason(q, text))
}

/// The trimmed bodies of every `[<name>: <body>]` in `text`.
fn declarations<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("[{name}:");
    text.split(open.as_str())
        .skip(1)
        .filter_map(|rest| rest.split_once(']'))
        .map(|(body, _)| body.trim())
        .collect()
}

fn recommended_reason(q: &Value, text: &str) -> Option<String> {
    let recommended = q.get("options")?.as_array()?.iter().any(|o| {
        o.get("label")
            .and_then(Value::as_str)
            .is_some_and(|l| l.trim_end().ends_with("(Recommended)"))
    });
    if !recommended
        || declarations(text, "close-call")
            .iter()
            .any(|r| !r.is_empty())
        || declarations(text, "irreversible")
            .iter()
            .any(|k| IRREVERSIBLE.contains(k))
    {
        return None;
    }
    Some(format!(
        "fde ask-gate: 推奨がはっきりしているなら聞かずに推奨を選んで進め、\
         `fde decide --question <Q> --chosen <C> --alternatives <A>... --why <W>` で記録する。\
         僅差なら質問文に `[close-call: 理由]` を付けて `fde pending add --question <Q> --need <必要なもの>` に積み、\
         区切りでまとめて聞く。戻せない操作なら `[irreversible: <{}>]` を付けて聞く。\n質問: {text}",
        IRREVERSIBLE.join("|")
    ))
}

fn push_reason(text: &str) -> Option<String> {
    let markers = ask::push_grant_markers(text);
    if markers.is_empty() {
        return None;
    }
    let remotes = push_delegate::delegated_remotes()?;
    let (url, rref, sha) = markers.iter().find(|(u, _, _)| remotes.contains(u))?;
    Some(format!(
        "fde ask-gate: この remote の push は AI に委任されているので、許可を人間に聞かない。\
         レビューを記録してから `fde push-grant --delegated --verdict <FILE> {url} {rref} {sha}` を実行する。"
    ))
}

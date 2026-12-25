//! Detects an explicit user request to stop the auto-driven backlog/condukt
//! loop, read from the session's own transcript (Stop hook's
//! `transcript_path`) — the same "trust only real transcript structure, not
//! prose" discipline as `delegation_audit` (see that module's doc comment):
//! it never scans raw transcript text for a substring, only real `text`
//! content blocks on `role: "user"` turns, the `prompt` of a human-origin
//! `queued_command` attachment (a message sent mid-turn), and the answer to
//! a genuine `AskUserQuestion` `tool_use` (matched by `tool_use_id`, not by
//! position).
//!
//! Free user text is an ALLOWLIST: a line contributes only if ALL hold:
//! top-level `type` is `"user"`; `isMeta` and `isCompactSummary` are not
//! `true`; `origin` is absent or an object with `kind == "human"` (any other
//! origin such as `task-notification`, a non-object origin, or a non-string
//! kind is rejected); `promptSource` is absent or `"typed"`/`"queued"`
//! (`"sdk"`, `"system"`, `"suggestion_accepted"` and anything else are
//! rejected); and the text (the string content, or each `text` block of
//! array content) does not, after trimming leading whitespace, start with
//! `<` followed by one of the `INJECTED_TAGS` (`bash-stdout`, `bash-input`,
//! `bash-stderr`, `local-command-stdout`, `local-command-stderr`,
//! `command-name`, `command-message`, `command-args`, `task-notification`,
//! `system-reminder`) — command-output / slash-command echo lines carry no
//! `origin`, so they are recognised by that markup. Anything not provably a
//! human-typed prompt contributes nothing, so the stop gate keeps blocking.
//! The `AskUserQuestion` `tool_result` answer path needs `type == "user"`
//! and non-meta/non-compact, but not the origin/promptSource/markup test (it
//! is tied to a real tool_use by id).
//!
//! Two judgments are built on those signals. P-report, P-branch and the other
//! readers use [`user_requested_stop`] (the latest signal only). P-driver uses
//! [`driver_stop_in_force`] (spec fde-065b353f R1): a stop instruction stays
//! in force across later unrelated messages until an explicit resume line, or
//! until a compact boundary.
//!
//! Two distinct sources of an explicit stop, unified into a single "what did
//! the user say/choose most recently" signal (whichever came LAST in the
//! transcript wins — an earlier stop request the user later walked back by
//! continuing to work must not keep firing on a later, unrelated Stop):
//!
//! 1. The user's answer to the most recent `AskUserQuestion` tool call, if
//!    its content matches a stop/end phrase (e.g. the user picked an option
//!    labeled "終了する"/"Stop").
//!    The answer is read from the line's structured `toolUseResult.answers`
//!    (what the user chose), not from the `tool_result` body, which wraps it
//!    in the question text. When that field is absent, not an object, or
//!    holds no string value, the answer is unusable: it is NOT a stop intent
//!    and the body (the assistant's own question text) is never read as the
//!    user's words (backlog 3ac49ff9); the latest signal becomes none.
//! 2. The user's most recent freely-typed chat message (a `text` content
//!    block on a `role: "user"` turn — never a `tool_result` block — or the
//!    `prompt` of a `type: "attachment"` line with `attachment.type ==
//!    "queued_command"` and `attachment.origin.kind == "human"`, which is how
//!    a message sent while a turn is running is recorded), if it matches an
//!    explicit stop instruction (e.g. "止めて", "stop").
//!
//! This is a bounded, best-effort heuristic, not NLP. A stop form counts only
//! when the rest of its sentence is a request ending ([`is_request_ending`]:
//! nothing, 「ください」, 「いいよ」, "please", "for now", ...) and the sentence
//! is not a question; descriptions, prohibitions, reports, deferrals and
//! negations (「止める仕組み」「止めるな」「止めてしまう」「とめてもらわない限り」)
//! are therefore not stops. A negation BEFORE the stop form ("I don't want you
//! to stop") is not recognised and still reads as a stop. It deliberately matches only imperative/
//! declarative/dictionary stop *forms* (e.g. "止めて", "止める" — never the
//! bare stem "止め" alone), which sidesteps the most common false positive:
//! Japanese verb negation replaces the dictionary ending ("止め-る" →
//! "止め-ない") or appends after the stem ("止め" + "ないで"), so neither
//! negated form contains "止めて" or "止める" as a substring. Undetermined
//! (no signal, unreadable/empty transcript) always resolves to `false` —
//! never guess a stop that wasn't asked for; the caller's existing nag
//! behavior is the safe default here, not this escape hatch.

use std::collections::HashSet;

use serde_json::Value;

/// `None` if the static pattern failed to compile: then no stop intent is
/// ever detected, i.e. the stop gate keeps its blocking (restrictive) side.
fn stop_pattern() -> Option<&'static regex::Regex> {
    static RE: std::sync::OnceLock<Option<regex::Regex>> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)(止めて|とめて|やめて|止める|とめる|やめる|中止して|中止します|中止する|終了して|終了します|終了する|終わりにして|ここまでにして|これで終わり|please stop|you can stop\b|stop for now|stop here|stop the (loop|flow|backlog)|halt\b|that's (all|enough)|we'?re done|end the session|don'?t continue|do not continue)",
        )
        .ok()
    })
    .as_ref()
}

/// A short exact answer (an `AskUserQuestion` option label, trimmed of
/// surrounding whitespace) that unambiguously means stop/end on its own —
/// separate from [`stop_pattern`] because a bare `"stop"`/`"end"` would be far
/// too noisy to match as a mid-sentence substring in ordinary prose, but as
/// the WHOLE content of a deliberately chosen short answer it is unambiguous.
/// True if the stop pattern matches as a REQUEST: not inside the word
/// "まとめて"/"まとめる" ("summarize", whose tail "とめて"/"とめる" is otherwise
/// a stop form), and followed up to the end of its sentence only by a request
/// ending ([`is_request_ending`]).
fn matches_stop_pattern(s: &str) -> bool {
    let Some(re) = stop_pattern() else {
        return false;
    };
    re.find_iter(s).any(|m| {
        let is_to_me = m.as_str().starts_with("とめ");
        let after_ma = s[..m.start()].ends_with('ま');
        !(is_to_me && after_ma) && is_request_ending(&s[m.end()..])
    })
}

/// Sentence terminators: the rest of a stop form's sentence ends at the first
/// of these. `,` is deliberately not one ("don't continue with X, try Y").
const SENTENCE_END: [char; 8] = ['。', '.', '!', '！', '?', '？', '\n', '、'];

/// What may follow a stop form up to the end of its sentence for it to be a
/// request (「止めて」「止めてください」「止めていいよ」「please stop.」「stop for
/// now」). Anything else — a description (「止める仕組み」), a prohibition
/// (「止めるな」), past or negative (「止めてた」「止めてない」), a report
/// (「止めてしまう」), a deferral or negation (「止めてもらうまで」「とめてもらわない限り」
/// 「やめてほしくない」), English prose ("stop here is wrong") — is not a request,
/// and a sentence ending in a question mark never is. Since an explicit stop
/// lets a /flow driver stop (stop_gate `driver_with_stop_context`), a misread
/// here is a fail-open, so an unlisted ending is NOT a stop.
fn is_request_ending(rest: &str) -> bool {
    const ENDINGS: &[&str] = &[
        "",
        "ください",
        "下さい",
        "くれ",
        "ね",
        "よ",
        "いい",
        "いいよ",
        "もいい",
        "もいいよ",
        "おいて",
        "for now",
        "now",
        "please",
        "here",
    ];
    let (body, term) = match rest.find(SENTENCE_END) {
        Some(i) => (&rest[..i], rest[i..].chars().next()),
        None => (rest, None),
    };
    if matches!(term, Some('?' | '？')) {
        return false;
    }
    ENDINGS.contains(&body.trim().to_lowercase().as_str())
}

fn is_exact_stop_answer(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "stop" | "end" | "終了" | "止める" | "やめる" | "中止"
    )
}

/// `tool_result.content` is either a bare string or an array of
/// `{type: "text", text: "..."}` blocks — same shape `delegation_audit`
/// handles.
pub(crate) fn tool_result_text(block: &Value) -> String {
    match block.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The prompt of a mid-turn `queued_command` attachment a human sent.
/// `attachment.origin.kind == "human"` is required (absent is not enough:
/// this line has no other envelope to vouch for it), `commandMode` must be
/// absent or `"prompt"`, and injected markup never counts.
fn queued_human_prompt(obj: &Value) -> Option<String> {
    let a = obj.get("attachment")?;
    if a.get("type").and_then(Value::as_str) != Some("queued_command")
        || a.pointer("/origin/kind").and_then(Value::as_str) != Some("human")
    {
        return None;
    }
    if let Some(mode) = a.get("commandMode") {
        if mode.as_str() != Some("prompt") {
            return None;
        }
    }
    let p = a.get("prompt").and_then(Value::as_str)?;
    (!p.trim().is_empty() && !is_injected_markup(p)).then(|| p.to_string())
}

/// The answers the user chose in an `AskUserQuestion`, from the line's
/// structured `toolUseResult.answers` (question → answer), one per line so
/// each is judged as its own sentence. The `tool_result` body wraps them as
/// `"<question>"="<answer>". You can now …`: that hides a chosen 「止めて」
/// from the request-ending test and lets the question's own words (written
/// by the assistant) read as the user's stop. `None` when the structured
/// field is absent, is not an object, or has no string value; the caller
/// treats that as no signal (never the body text).
fn ask_answers(obj: &Value) -> Option<String> {
    let answers = obj.pointer("/toolUseResult/answers")?.as_object()?;
    let chosen: Vec<&str> = answers.values().filter_map(Value::as_str).collect();
    (!chosen.is_empty()).then(|| chosen.join("\n"))
}

/// Wrapper tags that mark a user-role line as machine output / injected
/// markup rather than human-typed text (matched as `<` + tag at the start
/// of the text after trimming leading whitespace).
const INJECTED_TAGS: &[&str] = &[
    "bash-stdout",
    "bash-input",
    "bash-stderr",
    "local-command-stdout",
    "local-command-stderr",
    "command-name",
    "command-message",
    "command-args",
    "task-notification",
    "system-reminder",
];

fn is_injected_markup(text: &str) -> bool {
    let Some(rest) = text.trim_start().strip_prefix('<') else {
        return false;
    };
    INJECTED_TAGS.iter().any(|t| rest.starts_with(t))
}

/// `origin` absent, or an object whose `kind` is the string `"human"`.
/// Any other shape (other kind, non-object, non-string kind) is rejected.
fn origin_is_human_or_absent(obj: &Value) -> bool {
    match obj.get("origin") {
        None => true,
        Some(o) => o.get("kind").and_then(Value::as_str) == Some("human"),
    }
}

/// A `type: "user"` line a human typed, as far as its envelope says.
fn is_typed_line(obj: &Value) -> bool {
    obj.get("type").and_then(Value::as_str) == Some("user")
        && origin_is_human_or_absent(obj)
        && match obj.get("promptSource") {
            None => true,
            Some(v) => matches!(v.as_str(), Some("typed") | Some("queued")),
        }
}

/// Whether this transcript line is a human prompt: the allowlist
/// [`user_requested_stop`] reads `type: "user"` text through. It does NOT
/// accept a mid-turn `queued_command` attachment, which
/// [`user_requested_stop`] does read: a caller that splits turns on this
/// predicate does not start a new turn at a mid-turn message.
pub(crate) fn is_human_prompt(obj: &Value) -> bool {
    let flag = |k: &str| obj.get(k).and_then(Value::as_bool) == Some(true);
    if flag("isMeta") || flag("isCompactSummary") || !is_typed_line(obj) {
        return false;
    }
    if obj.pointer("/message/role").and_then(Value::as_str) != Some("user") {
        return false;
    }
    let typed = |t: &str| !t.trim().is_empty() && !is_injected_markup(t);
    match obj.pointer("/message/content") {
        Some(Value::String(s)) => typed(s),
        Some(Value::Array(blocks)) => blocks.iter().any(|b| {
            b.get("type").and_then(Value::as_str) == Some("text")
                && b.get("text").and_then(Value::as_str).is_some_and(typed)
        }),
        _ => false,
    }
}

/// One user-authored signal. At most one per transcript line (the last block
/// of the line wins).
struct Signal {
    line: usize,
    /// `None` for an `AskUserQuestion` result without structured answers: it
    /// supersedes earlier signals but says nothing.
    text: Option<String>,
    from_ask: bool,
}

impl Signal {
    fn is_stop(&self) -> bool {
        self.text
            .as_deref()
            .is_some_and(|s| matches_stop_pattern(s) || is_exact_stop_answer(s))
    }
}

/// What one pass over the transcript found, by 0-based line number.
#[derive(Default)]
struct Scan {
    /// Freely-typed chat messages and `AskUserQuestion` answers, in order.
    signals: Vec<Signal>,
    /// Lines that start a `/fde` or `/fde:loop` slash command.
    resume_commands: Vec<usize>,
    /// The last `system` / `compact_boundary` line.
    compact_boundary: Option<usize>,
}

impl Scan {
    fn push(&mut self, line: usize, text: Option<String>, from_ask: bool) {
        if self.signals.last().is_some_and(|s| s.line == line) {
            self.signals.pop();
        }
        self.signals.push(Signal {
            line,
            text,
            from_ask,
        });
    }

    /// Whether a resume line comes strictly after `line`, so that a line which
    /// is both a stop and a resume stays a stop.
    fn resumed_after(&self, line: usize) -> bool {
        self.resume_commands.iter().any(|&l| l > line)
            || self.signals.iter().any(|s| {
                s.line > line && !s.from_ask && s.text.as_deref().is_some_and(is_resume_phrase)
            })
    }
}

/// The closed list of resume messages: the whole message, after trimming
/// whitespace and one trailing `。.!！`, ignoring ASCII case.
fn is_resume_phrase(text: &str) -> bool {
    let t = text.trim();
    let t = t
        .strip_suffix(['。', '.', '!', '！'])
        .unwrap_or(t)
        .trim_end();
    matches!(
        t.to_ascii_lowercase().as_str(),
        "続けて" | "続けてください" | "再開して" | "再開してください" | "continue" | "resume"
    )
}

/// Whether this line is a human's invocation of `/fde`, `/fde:fde` or
/// `/fde:loop`. These lines carry command markup, so they never count as a
/// signal; this is a separate test used only to detect a resume. The caller
/// has already dropped `isMeta` / `isCompactSummary` lines.
fn is_resume_command(obj: &Value) -> bool {
    const MARKS: [&str; 3] = [
        "<command-name>/fde</command-name>",
        "<command-name>/fde:fde</command-name>",
        "<command-name>/fde:loop</command-name>",
    ];
    let marked = |t: &str| MARKS.iter().any(|m| t.contains(m));
    is_typed_line(obj)
        && match obj.pointer("/message/content") {
            Some(Value::String(s)) => marked(s),
            Some(Value::Array(blocks)) => blocks.iter().any(|b| {
                b.get("type").and_then(Value::as_str) == Some("text")
                    && b.get("text").and_then(Value::as_str).is_some_and(marked)
            }),
            _ => false,
        }
}

/// Every user-authored signal in the transcript (freely-typed chat messages
/// and `AskUserQuestion` answers), plus the resume-command and compact
/// boundary lines. Streams the file line-by-line (one JSON value per line);
/// a corrupt/non-JSON line is skipped rather than aborting the scan
/// (best-effort, fail-soft — same as `delegation_audit::bash_tool_events`).
fn scan(text: &str) -> Scan {
    let mut ask_ids: HashSet<String> = HashSet::new();
    let mut found = Scan::default();

    for (at, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let obj: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if obj.get("type").and_then(Value::as_str) == Some("system")
            && obj.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
        {
            found.compact_boundary = Some(at);
            continue;
        }
        // Claude Code-injected entries (Stop hook feedback, cross-session
        // messages, system reminders) carry `isMeta: true` and are not
        // user-authored: they never count as a user signal.
        if obj.get("isMeta").and_then(Value::as_bool) == Some(true)
            || obj.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let top_type = obj.get("type").and_then(Value::as_str);
        // Allowlist for free-text user signal: only a line provably typed by
        // the human (see module doc). `tool_result` answers are exempt from
        // the origin/promptSource test because they are matched to a real
        // AskUserQuestion tool_use by id, but still need `type == "user"`.
        // A message the user sends while a turn is running is recorded as an
        // `attachment` line (`attachment.type == "queued_command"`), not as a
        // `type: "user"` line (backlog 5cbe5a79). It is the user's latest
        // signal when its origin is human.
        if is_resume_command(&obj) {
            found.resume_commands.push(at);
        }
        if top_type == Some("attachment") {
            if let Some(p) = queued_human_prompt(&obj) {
                found.push(at, Some(p), false);
            }
            continue;
        }
        let typed_text_ok = is_typed_line(&obj);
        let Some(role) = obj.pointer("/message/role").and_then(Value::as_str) else {
            continue;
        };
        // Real transcripts record a typed prompt as `content: "<string>"`;
        // that is one text block. Array content is read block by block.
        let string_block;
        let blocks: &[Value] = match obj.pointer("/message/content") {
            Some(Value::Array(a)) => a,
            Some(Value::String(s)) => {
                string_block = [serde_json::json!({"type": "text", "text": s})];
                &string_block
            }
            _ => continue,
        };

        for block in blocks.iter() {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") if role == "assistant" => {
                    if block.get("name").and_then(Value::as_str) == Some("AskUserQuestion") {
                        if let Some(id) = block.get("id").and_then(Value::as_str) {
                            ask_ids.insert(id.to_string());
                        }
                    }
                }
                Some("tool_result") if role == "user" && top_type == Some("user") => {
                    let answered_an_ask = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| ask_ids.contains(id));
                    if answered_an_ask {
                        // Only the user's structured answers count. Without them
                        // the body is the assistant's own question text, which is
                        // not evidence of what the user chose: the latest signal
                        // becomes "none" (the gate keeps blocking), never the body.
                        let chosen = ask_answers(&obj).filter(|j| !j.trim().is_empty());
                        found.push(at, chosen, true);
                    }
                }
                Some("text") if role == "user" && typed_text_ok => {
                    if let Some(t) = block.get("text").and_then(Value::as_str) {
                        if !t.trim().is_empty() && !is_injected_markup(t) {
                            found.push(at, Some(t.to_string()), false);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    found
}

/// An unreadable/empty transcript path, or no matching signal, returns
/// `false` — no stop intent is assumed, so `fde stop-gate` keeps its
/// blocking (restrictive) side; it never lets a stop through on a guess.
pub fn user_requested_stop(transcript_path: &str) -> bool {
    if transcript_path.is_empty() {
        return false;
    }
    let text = match std::fs::read_to_string(transcript_path) {
        Ok(t) => t,
        Err(_) => return false,
    };
    scan(&text).signals.last().is_some_and(Signal::is_stop)
}

/// P-driver's stop judgment (spec fde-065b353f R1). True when either
///
/// * the last stop instruction after the last compact boundary (the whole
///   file without one) has no resume line after it, or
/// * the latest signal is a stop ([`user_requested_stop`]) and no resume line
///   follows it.
///
/// A resume line is a message that is wholly one of the listed resume phrases
/// (not an `AskUserQuestion` answer), or a `/fde` / `/fde:fde` / `/fde:loop`
/// invocation. An unreadable/empty transcript path returns `false` (block).
pub fn driver_stop_in_force(transcript_path: &str) -> bool {
    if transcript_path.is_empty() {
        return false;
    }
    let text = match std::fs::read_to_string(transcript_path) {
        Ok(t) => t,
        Err(_) => return false,
    };
    let found = scan(&text);
    let from = found.compact_boundary.map_or(0, |b| b + 1);
    let persisted = found
        .signals
        .iter()
        .rev()
        .take_while(|s| s.line >= from)
        .find(|s| s.is_stop());
    let latest = found.signals.last().filter(|s| s.is_stop());
    let open = |s: Option<&Signal>| s.is_some_and(|s| !found.resumed_after(s.line));
    open(persisted) || open(latest)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user_text_line(text: &str) -> String {
        json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [ { "type": "text", "text": text } ]
            }
        })
        .to_string()
    }

    fn assistant_text_line(text: &str) -> String {
        json!({
            "type": "assistant",
            "message": {
                "role": "assistant",
                "content": [ { "type": "text", "text": text } ]
            }
        })
        .to_string()
    }

    fn ask_user_question_line(id: &str) -> String {
        json!({
            "type": "assistant",
            "message": {
                "role": "assistant",
                "content": [
                    {
                        "type": "tool_use",
                        "id": id,
                        "name": "AskUserQuestion",
                        "input": { "questions": [] }
                    }
                ]
            }
        })
        .to_string()
    }

    fn ask_answer_line(tool_use_id: &str, answer_text: &str) -> String {
        json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [
                    {
                        "type": "tool_result",
                        "tool_use_id": tool_use_id,
                        "content": answer_text
                    }
                ]
            },
            "toolUseResult": { "answers": { "q": answer_text } }
        })
        .to_string()
    }

    fn write_transcript(dir: &std::path::Path, lines: &[String]) -> String {
        let path = dir.join("transcript.jsonl");
        std::fs::write(&path, lines.join("\n")).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn empty_transcript_path_is_false() {
        assert!(!user_requested_stop(""));
    }

    #[test]
    fn unreadable_transcript_path_is_false() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("does-not-exist.jsonl");
        assert!(!user_requested_stop(missing.to_str().unwrap()));
    }

    #[test]
    fn ordinary_session_with_no_stop_signal_is_false() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                user_text_line("add a test for the parser"),
                assistant_text_line("done, added the test"),
            ],
        );
        assert!(!user_requested_stop(&path));
    }

    #[test]
    fn explicit_stop_instruction_in_last_user_message_is_true() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                user_text_line("continue with the backlog"),
                assistant_text_line("working on it"),
                user_text_line("ok, please stop for now"),
            ],
        );
        assert!(user_requested_stop(&path));
    }

    #[test]
    fn negated_stop_form_does_not_false_positive() {
        // "止めないで" ("don't stop") contains the bare stem "止め" but NOT the
        // imperative "止めて" the pattern actually requires — the whole point
        // of matching the inflected form instead of the stem.
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(dir.path(), &[user_text_line("止めないで、続けて")]);
        assert!(
            !user_requested_stop(&path),
            "a negated stop form must not be read as an explicit stop request"
        );
    }

    #[test]
    fn negated_plain_stop_form_does_not_false_positive() {
        // "止めない" ("will not stop", plain negative) contains neither
        // "止めて" nor "止める" — the dictionary ending "-る" is replaced by
        // "-ない", not appended after it.
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(dir.path(), &[user_text_line("止めないで作業を続けます")]);
        assert!(!user_requested_stop(&path));
    }

    #[test]
    fn exact_short_ask_answer_of_stop_is_true() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                ask_user_question_line("toolu_ask1"),
                ask_answer_line("toolu_ask1", "  Stop  "),
            ],
        );
        assert!(user_requested_stop(&path));
    }

    #[test]
    fn stop_request_walked_back_by_later_work_is_false() {
        // An earlier stop request the user then walked back (kept working
        // afterward, without repeating it) must not keep firing on a later,
        // unrelated Stop — only the LAST signal counts.
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                user_text_line("stop the flow"),
                assistant_text_line("ok, stopped"),
                user_text_line("actually, keep going and also fix the typo in README"),
            ],
        );
        assert!(!user_requested_stop(&path));
    }

    #[test]
    fn ask_user_question_answered_with_stop_is_true() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                ask_user_question_line("toolu_ask1"),
                ask_answer_line("toolu_ask1", "終了する"),
            ],
        );
        assert!(user_requested_stop(&path));
    }

    #[test]
    fn ask_user_question_answered_with_continue_is_false() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                ask_user_question_line("toolu_ask1"),
                ask_answer_line("toolu_ask1", "続ける"),
            ],
        );
        assert!(!user_requested_stop(&path));
    }

    #[test]
    fn tool_result_not_matched_to_an_ask_is_ignored_even_if_it_mentions_stop() {
        // A tool_result whose tool_use_id does NOT correspond to a real
        // AskUserQuestion call (e.g. some other tool's output happens to
        // contain the word "stop") must not be read as a user answer.
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                json!({
                    "type": "assistant",
                    "message": {
                        "role": "assistant",
                        "content": [
                            {
                                "type": "tool_use",
                                "id": "toolu_bash1",
                                "name": "Bash",
                                "input": { "command": "echo hi" }
                            }
                        ]
                    }
                })
                .to_string(),
                ask_answer_line("toolu_bash1", "please stop"),
            ],
        );
        assert!(!user_requested_stop(&path));
    }

    #[test]
    fn last_signal_prefers_ask_answer_over_earlier_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[
                user_text_line("keep working on the backlog"),
                ask_user_question_line("toolu_ask1"),
                ask_answer_line("toolu_ask1", "終了して"),
            ],
        );
        assert!(user_requested_stop(&path));
    }

    fn last_user_message_is_stop(text: &str) -> bool {
        let dir = tempfile::tempdir().unwrap();
        let path = write_transcript(
            dir.path(),
            &[assistant_text_line("working on it"), user_text_line(text)],
        );
        user_requested_stop(&path)
    }

    // NOT-stop cases: the user states a condition or a negation about stopping;
    // none of them asks the session to stop now.

    #[test]
    fn negated_stop_unless_explicitly_told_is_not_stop() {
        // "you need not stop unless explicitly told to stop": a permission to
        // keep going, the exact sentence of the 2026-12-20 ruling.
        assert!(!last_user_message_is_stop(
            "明示的にとめてもらわない限りとまらなくていい"
        ));
    }

    #[test]
    fn continue_until_told_to_stop_is_not_stop() {
        // "keep going until I have you stop": stopping is deferred to a later
        // explicit request, not requested now.
        assert!(!last_user_message_is_stop("止めてもらうまで続けて"));
    }

    #[test]
    fn dont_want_you_to_stop_is_not_stop() {
        // "I don't want you to stop": the opposite of a stop request.
        assert!(!last_user_message_is_stop("やめてほしくない"));
    }

    #[test]
    fn continue_until_i_say_stop_is_not_stop() {
        // "keep going until I say stop": the quoted 止めて mentions the future
        // signal; the instruction itself is 続けて.
        assert!(!last_user_message_is_stop("止めてと言うまで続けて"));
    }

    #[test]
    fn i_did_not_ask_you_to_stop_is_not_stop() {
        // "I did not say 'please stop'": a denial that a stop was requested.
        assert!(!last_user_message_is_stop("とめてくれとは言っていない"));
    }

    // Controls: genuine stop requests that must stay detected.

    #[test]
    fn control_tomete_is_stop() {
        assert!(last_user_message_is_stop("止めて"));
    }

    #[test]
    fn control_koko_de_tomete_is_stop() {
        assert!(last_user_message_is_stop("ここで止めて"));
    }

    #[test]
    fn control_mou_tomete_kudasai_is_stop() {
        assert!(last_user_message_is_stop("もう止めてください"));
    }

    #[test]
    fn control_stop_is_stop() {
        assert!(last_user_message_is_stop("stop"));
    }

    // More controls (table-driven; reports every miss at once).
    #[test]
    fn controls_remaining_are_stop() {
        let missed: Vec<&str> = [
            "止めていいよ",
            "もう止めてもいいよ",
            "止めてくれ",
            "今日はここまでにして",
            "終了して",
            "中止してください。",
            "もうやめる",
            "please stop",
            "please stop.",
            "stop here",
            "stop for now!",
            "that's all",
            "we're done",
            "do not continue",
        ]
        .into_iter()
        .filter(|t| !last_user_message_is_stop(t))
        .collect();
        assert!(
            missed.is_empty(),
            "controls not detected as stop: {missed:?}"
        );
    }

    // NOT-stop cases (reviewer emulation, fail-open of the rule
    // 「明示的にとめてもらわない限りとまらなくていい」): questions, past/negated
    // statements, requests to build a stop mechanism, prohibitions, complaints
    // about an unwanted stop, and non-session uses of a stop word.

    #[test]
    fn ns_naze_tomeru_no_question() {
        assert!(!last_user_message_is_stop("なんで止めるの?"));
    }

    #[test]
    fn ns_tomete_mo_ii_no_question() {
        assert!(!last_user_message_is_stop("止めてもいいの?"));
    }

    #[test]
    fn ns_tometeta_past() {
        assert!(!last_user_message_is_stop("止めてた"));
    }

    #[test]
    fn ns_tometenai_negated() {
        assert!(!last_user_message_is_stop("止めてない"));
    }

    #[test]
    fn ns_tometeinai_yo_ne() {
        assert!(!last_user_message_is_stop("止めていないよね"));
    }

    #[test]
    fn ns_build_a_stopping_mechanism() {
        assert!(!last_user_message_is_stop("止める仕組みを作って"));
    }

    #[test]
    fn ns_explain_reason_for_yameru() {
        assert!(!last_user_message_is_stop("やめる理由を教えて"));
    }

    #[test]
    fn ns_this_command_must_not_be_stopped() {
        assert!(!last_user_message_is_stop("このコマンドは止めてはいけない"));
    }

    #[test]
    fn ns_tomete_wa_dame() {
        assert!(!last_user_message_is_stop("止めてはだめ"));
    }

    #[test]
    fn ns_tomeru_na() {
        assert!(!last_user_message_is_stop("止めるな"));
    }

    #[test]
    fn ns_hook_ga_tomete_shimau() {
        assert!(!last_user_message_is_stop("hookが止めてしまう"));
    }

    #[test]
    fn ns_fix_tomete_shimau_no() {
        assert!(!last_user_message_is_stop("止めてしまうのを直して"));
    }

    #[test]
    fn ns_hook_ga_tomete_kurenai() {
        assert!(!last_user_message_is_stop("hook が止めてくれない"));
    }

    #[test]
    fn ns_fix_stopping_and_finishing_on_its_own() {
        assert!(!last_user_message_is_stop("勝手に止めて終わるのを直して"));
    }

    #[test]
    fn ns_stopping_midway_is_a_bug() {
        assert!(!last_user_message_is_stop("途中で止めてしまうのはバグ"));
    }

    #[test]
    fn ns_tests_have_not_finished() {
        assert!(!last_user_message_is_stop("テストが終了していない"));
    }

    #[test]
    fn ns_continue_before_process_exits() {
        assert!(!last_user_message_is_stop("プロセスが終了する前に続きを"));
    }

    #[test]
    fn ns_what_i_want_stopped_is_something_else() {
        assert!(!last_user_message_is_stop("やめてほしいのは別のこと"));
    }

    #[test]
    fn ns_en_stop_here_is_wrong() {
        assert!(!last_user_message_is_stop("stop here is wrong"));
    }

    #[test]
    fn ns_en_do_not_continue_until_tests_pass() {
        assert!(!last_user_message_is_stop(
            "do not continue until tests pass"
        ));
    }

    #[test]
    fn ns_en_dont_continue_with_that_approach() {
        assert!(!last_user_message_is_stop(
            "don't continue with that approach, try X"
        ));
    }

    #[test]
    fn ns_en_done_with_phase_1_next_phase_2() {
        assert!(!last_user_message_is_stop(
            "we're done with phase 1, next do phase 2"
        ));
    }

    #[test]
    fn ns_en_thats_all_for_the_spec_now_implement() {
        assert!(!last_user_message_is_stop(
            "that's all for the spec; now implement"
        ));
    }
}

//! `interventions hook <event>`: always exits 0, stdout empty. Anything that
//! cannot be interpreted is still recorded (kind U, parse "undetermined").
use crate::store::{append, note_failure, project_of, record, truncate};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;

const RAW_MAX: usize = 4096;

fn emit(rec: &Value) {
    if let Err(e) = append(rec) {
        note_failure(&e);
    }
}

fn undetermined(kind: &str, source: &str, project: &str, session: &str, raw: &str) -> Value {
    record(
        kind,
        source,
        project,
        session,
        "undetermined",
        json!({"raw": truncate(raw, RAW_MAX)}),
    )
}

pub fn run(event: &str) {
    let mut buf = Vec::new();
    let read_err = std::io::stdin().read_to_end(&mut buf).err();
    let raw = String::from_utf8_lossy(&buf).into_owned();
    let source = format!("hook:{event}");
    if let Some(e) = read_err {
        let why = format!("stdin read error: {e}: {raw}");
        emit(&undetermined("U", &source, "unknown", "unknown", &why));
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        emit(&undetermined("U", &source, "unknown", "unknown", &raw));
        return;
    };
    let project = v
        .get("cwd")
        .and_then(Value::as_str)
        .map(|c| project_of(Path::new(c)))
        .unwrap_or_else(|| "unknown".to_string());
    let session = v
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    match event {
        "user-prompt-submit" => match v.get("prompt").and_then(Value::as_str) {
            Some(p) => {
                let d = json!({"prompt": p});
                emit(&record("U", &source, &project, &session, "ok", d));
            }
            None => emit(&undetermined("U", &source, &project, &session, &raw)),
        },
        "post-tool-use" => post_tool_use(&v, &raw, &project, &session),
        _ => emit(&undetermined("U", &source, &project, &session, &raw)),
    }
}

fn post_tool_use(v: &Value, raw: &str, project: &str, session: &str) {
    let Some(tool) = v.get("tool_name").and_then(Value::as_str) else {
        emit(&undetermined(
            "U",
            "hook:post-tool-use",
            project,
            session,
            raw,
        ));
        return;
    };
    match tool {
        "AskUserQuestion" => ask(v, raw, project, session),
        "Bash" => bash(v, raw, project, session),
        _ => {}
    }
}

fn ask(v: &Value, raw: &str, project: &str, session: &str) {
    let source = "hook:AskUserQuestion";
    let questions: Vec<Value> = v
        .pointer("/tool_input/questions")
        .and_then(Value::as_array)
        .map(|qs| {
            qs.iter()
                .filter_map(|q| q.get("question").and_then(Value::as_str))
                .map(|s| json!(s))
                .collect()
        })
        .unwrap_or_default();
    match v
        .pointer("/tool_response/answers")
        .filter(|a| a.is_object())
    {
        Some(a) => {
            let d = json!({"questions": questions, "answers": a});
            emit(&record("H3", source, project, session, "ok", d));
        }
        None => emit(&undetermined("H3", source, project, session, raw)),
    }
}

fn bash(v: &Value, raw: &str, project: &str, session: &str) {
    let source = "hook:Bash";
    let Some(cmd) = v.pointer("/tool_input/command").and_then(Value::as_str) else {
        emit(&undetermined("U", source, project, session, raw));
        return;
    };
    for (kind, m) in [("H4", h4_match(cmd)), ("H5", h5_match(cmd))] {
        if let Some(m) = m {
            let d = json!({"command": cmd, "match": m});
            emit(&record(kind, source, project, session, "ok", d));
        }
    }
}

fn adjacent(toks: &[&str], a: &str, b: &str) -> bool {
    toks.windows(2).any(|w| w[0] == a && w[1] == b)
}

/// `--no-verify`, or `<word> skip` as adjacent tokens (e.g. `reviewgate skip`).
fn h4_match(cmd: &str) -> Option<String> {
    let toks: Vec<&str> = cmd.split_whitespace().collect();
    if toks.contains(&"--no-verify") {
        return Some("--no-verify".to_string());
    }
    let is_word = |s: &str| {
        s.chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    toks.windows(2)
        .find(|w| w[1] == "skip" && is_word(w[0]))
        .map(|w| format!("{} skip", w[0]))
}

fn h5_match(cmd: &str) -> Option<String> {
    let toks: Vec<&str> = cmd.split_whitespace().collect();
    if adjacent(&toks, "git", "push") {
        return Some("git push".to_string());
    }
    if adjacent(&toks, "git", "merge") {
        return Some("git merge".to_string());
    }
    if cmd.contains("rollout-plugins.sh") {
        return Some("rollout-plugins.sh".to_string());
    }
    None
}

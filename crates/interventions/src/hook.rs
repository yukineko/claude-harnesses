//! `interventions hook <event>`: always exits 0, stdout empty. Anything that
//! cannot be interpreted is still recorded (kind U, parse "undetermined").
use crate::store::{append, last_record_in_session, note_failure, project_of, record, truncate};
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
            Some(p) => user_prompt(p, &source, &project, &session),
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

/// Deterministic attribution of a prompt. Anything unsure stays U.
fn user_prompt(p: &str, source: &str, project: &str, session: &str) {
    let mut d = json!({"prompt": p});
    let (kind, rule, parse) = match last_record_in_session(session) {
        Err(e) => {
            d["attribution_error"] = json!(truncate(&e, 512));
            ("U", None, "undetermined")
        }
        Ok(prev) => {
            let after_block = prev.is_some_and(|r| {
                r["kind"] == "H4" && r["source"] != "hook:user-prompt-submit"
            });
            if let Some(r) = ship_rule(p) {
                ("H5", Some(r), "ok")
            } else if after_block {
                ("H4", Some("after-gate-block"), "ok")
            } else {
                ("U", None, "ok")
            }
        }
    };
    let mut rec = record(kind, source, project, session, parse, d);
    if let Some(r) = rule {
        rec["rule"] = json!(r);
    }
    emit(&rec);
}

/// Short, non-negated ship instruction (push/rollout/merge/release/deploy).
fn ship_rule(p: &str) -> Option<&'static str> {
    let t = p.trim().to_lowercase();
    if t.chars().count() > 20 {
        return None;
    }
    const NEG: [&str; 8] = ["しない", "するな", "ないで", "やめ", "don't", "dont", "do not", "not "];
    if NEG.iter().any(|n| t.contains(n)) {
        return None;
    }
    [
        ("push", "ship-push"),
        ("rollout", "ship-rollout"),
        ("merge", "ship-merge"),
        ("リリース", "ship-release"),
        ("デプロイ", "ship-deploy"),
    ]
    .iter()
    .find(|(k, _)| t.contains(k))
    .map(|(_, r)| *r)
}

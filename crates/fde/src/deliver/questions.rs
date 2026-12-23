//! `fde questions [TARGET] --out DIR` (DoD-C1 A1, want a3c3f110) and the
//! `questions.md` that `fde deliver` writes: the spec's `[[assumption]]` tables
//! as a list a customer can answer.
//!
//! * a blocking assumption is a numbered question (spec order) with the
//!   requirement ids that depend on it (a requirement declaring
//!   `assumptions = [..]` depends on those ids; one without the key depends on
//!   all), its `evidence_quote` when present, and one answer blank;
//! * a non-blocking one goes in the confirm-only section (statement + basis);
//! * nothing to answer: the file says so.
//!
//! Exit: 0 nothing to ask / 1 blocking questions exist (the file IS written) /
//! 2 undetermined (unreadable spec, bad DIR, cannot write; nothing written).
//! Texts are one line each (control characters and newlines become spaces, so
//! a statement cannot forge a numbered line) and go through the same
//! [`Redactor`] as the delivery documents, so no path or secret shape is sent.

use std::io::Write;
use std::path::Path;

use harness_core::verdict::Determination;

use super::text::Redactor;
use crate::{ratify, state, target};

const PREFIX: &str = "fde questions:";
const FILE: &str = "questions.md";
const BLANK: &str = "回答: ＿＿＿";

struct Item {
    id: Option<String>,
    statement: String,
    basis: Option<String>,
    quote: Option<String>,
    blocking: bool,
}

fn one_line(red: &Redactor, s: &str) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    red.sentence(&flat.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn text_of(t: &toml::value::Table, key: &str, what: &str) -> Result<Option<String>, String> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{what}: `{key}` is not a string")),
    }
}

fn items(doc: &toml::Value) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    let Some(v) = doc.get("assumption") else {
        return Ok(out);
    };
    let toml::Value::Array(a) = v else {
        return Err("`assumption` is not an array of tables".to_owned());
    };
    for (n, e) in a.iter().enumerate() {
        let what = format!("assumption #{}", n + 1);
        let Some(t) = e.as_table() else {
            return Err(format!("{what} is not a table"));
        };
        let Some(statement) = text_of(t, "statement", &what)?.filter(|s| !s.trim().is_empty())
        else {
            return Err(format!("{what} has no statement"));
        };
        let Some(blocking) = t.get("blocking").and_then(toml::Value::as_bool) else {
            return Err(format!("{what}: `blocking` is missing or not a boolean"));
        };
        out.push(Item {
            id: text_of(t, "id", &what)?,
            statement,
            basis: text_of(t, "basis", &what)?,
            quote: text_of(t, "evidence_quote", &what)?,
            blocking,
        });
    }
    Ok(out)
}

/// Per requirement (spec order): its id and its declared assumption ids
/// (`None` = no list = depends on every assumption).
type ReqDeps = (String, Option<Vec<String>>);

fn requirements(doc: &toml::Value) -> Result<Vec<ReqDeps>, String> {
    let mut out = Vec::new();
    let Some(v) = doc.get("requirement") else {
        return Ok(out);
    };
    let toml::Value::Array(a) = v else {
        return Err("`requirement` is not an array of tables".to_owned());
    };
    for (n, e) in a.iter().enumerate() {
        let what = format!("requirement #{}", n + 1);
        let Some(t) = e.as_table() else {
            return Err(format!("{what} is not a table"));
        };
        let Some(id) = text_of(t, "id", &what)? else {
            return Err(format!("{what} has no id"));
        };
        let deps = match t.get("assumptions") {
            None => None,
            Some(toml::Value::Array(l)) => {
                let mut ids = Vec::new();
                for x in l {
                    let Some(s) = x.as_str() else {
                        return Err(format!("{what}: an `assumptions` entry is not a string"));
                    };
                    ids.push(s.to_owned());
                }
                Some(ids)
            }
            Some(_) => return Err(format!("{what}: `assumptions` is not an array")),
        };
        out.push((id, deps));
    }
    Ok(out)
}

/// The markdown and the number of blocking questions in it.
pub(super) fn render(spec: &[u8], red: &Redactor) -> Result<(String, usize), String> {
    let text = std::str::from_utf8(spec).map_err(|e| format!("the spec is not UTF-8: {e}"))?;
    let doc: toml::Value =
        toml::from_str(text).map_err(|e| format!("the spec is not TOML: {e}"))?;
    let all = items(&doc)?;
    let reqs = requirements(&doc)?;
    let blocking: Vec<&Item> = all.iter().filter(|i| i.blocking).collect();
    let mut md = String::from("# 確認事項\n\n");
    if blocking.is_empty() {
        md.push_str("確認事項はありません\n");
    } else {
        md.push_str("お手数ですが、次の点についてご回答をお願いします。\n\n");
    }
    for (n, a) in blocking.iter().enumerate() {
        md.push_str(&format!("{}. {}\n", n + 1, one_line(red, &a.statement)));
        let blocked: Vec<String> = reqs
            .iter()
            .filter(|(_, deps)| match (deps, &a.id) {
                (None, _) => true,
                (Some(d), Some(id)) => d.contains(id),
                (Some(_), None) => false,
            })
            .map(|(id, _)| one_line(red, id))
            .collect();
        if !blocked.is_empty() {
            md.push_str(&format!("   - 影響する要件: {}\n", blocked.join(", ")));
        }
        if let Some(q) = a.quote.as_deref().filter(|q| !q.trim().is_empty()) {
            md.push_str(&format!("   - 該当する原文: {}\n", one_line(red, q)));
        }
        md.push_str(&format!("   {BLANK}\n\n"));
    }
    let taken: Vec<&Item> = all.iter().filter(|i| !i.blocking).collect();
    if !taken.is_empty() {
        md.push_str("## 前提として置いたもの（確認のみ）\n\n");
        md.push_str("次は前提として置いたものです。相違があればお知らせください。\n\n");
        for a in taken {
            md.push_str(&format!("- {}", one_line(red, &a.statement)));
            if let Some(b) = a.basis.as_deref().filter(|b| !b.trim().is_empty()) {
                md.push_str(&format!("（根拠: {}）", one_line(red, b)));
            }
            md.push('\n');
        }
    }
    Ok((md, blocking.len()))
}

fn fail(why: impl std::fmt::Display) -> i32 {
    let _ = writeln!(std::io::stderr(), "{PREFIX} {why}");
    2
}

/// The command: exit 0 / 1 / 2 as in the module doc.
pub fn run(target_arg: Option<&Path>, out: Option<&Path>) -> i32 {
    let Some(out) = out else {
        return fail("--out DIR is required");
    };
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => return fail(format!("cannot read the current directory: {e}")),
    };
    let t = match target::resolve(target_arg, &cwd) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return fail(why),
    };
    let st = match target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return fail(why),
    };
    let spec_path = match ratify::registered_spec_path(&t, &st) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return fail(why),
    };
    let bytes = match std::fs::read(&spec_path) {
        Ok(b) => b,
        Err(e) => return fail(format!("cannot read the registered spec: {e}")),
    };
    match super::check_out(out, &t.root, &st) {
        Ok(false) => {}
        Ok(true) => return fail(format!("--out {} does not exist", out.display())),
        Err(super::Stop::Refuse(m) | super::Stop::Undetermined(m)) => return fail(m),
    }
    let red = Redactor::new(&t.root, &st);
    let (md, n) = match render(&bytes, &red) {
        Ok(r) => r,
        Err(why) => return fail(why),
    };
    if let Determination::Undetermined(why) =
        state::write_bytes_atomic(&out.join(FILE), md.as_bytes())
    {
        return fail(why);
    }
    let _ = writeln!(std::io::stdout(), "{FILE}: {n}");
    i32::from(n > 0)
}

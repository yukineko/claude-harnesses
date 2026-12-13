//! memgate — PreToolUse gate on `Write|Edit|MultiEdit|NotebookEdit` into the
//! auto-memory directory `<home>/.claude/projects/<slug>/memory/`.
//!
//! User rulings 2026-12-13, verbatim:
//! 「memoryにいれる時点でルールとすべきものは実装してharnessによるhookなりルールなりSkillにする」
//! 「ルールでないものはドキュメントにする」 「memoryを10kb以下」.
//!
//! `memgate gate` judges the POST-write content of every file written into a
//! memory dir (`Edit` / `MultiEdit` results are computed; a result that cannot
//! be computed is a deny):
//!
//! * R3 classification: every memory file except `MEMORY.md` carries, under the
//!   frontmatter's `metadata:`, `enforced_by` (S4 vocabulary: items
//!   `<kind> <target>` or `<kind>:<target>`, kind mechanism / backlog / doc) or
//!   `status: superseded` + a non-empty `supersedes`. Memory files are `.md`
//!   only; `NotebookEdit` into the memory dir is always denied.
//! * R4 existence: what is cited must exist when the write happens. Confirmed
//!   missing is a deny; existence that cannot be confirmed (cwd's repo slug
//!   differs from the memory dir's slug, not a git repo, `.backlog` unreadable)
//!   is an `ask`, never an allow.
//! * R6 index: `MEMORY.md` is a pure index (one optional leading `# ` heading,
//!   then `- [title](x.md)` lines to existing files of the same dir).
//! * R7 ratchet: while the whole directory is over 10240 bytes, a write that
//!   increases the total is denied; one that does not increase it is allowed.
//! * R8 fail-closed: any undeterminable input (payload, path, IO, frontmatter,
//!   a panic) is a deny / exit 2. Only a call that is positively not a
//!   memory-dir write (another tool, another path) is silent.
//!
//! Scope limits, stated here because they are limits, not details:
//!
//! * Bash is not looked at. The Bash route into the memory dir is closed by
//!   blastguard's transcript-tree deny (its auto-memory carve-out is narrowed to
//!   the file tools); memgate only sees Write/Edit/MultiEdit/NotebookEdit.
//! * Only the default location under the home directory is covered. A memory
//!   dir relocated with `CLAUDE_CONFIG_DIR` is out of scope (this crate does not
//!   read that variable) -- a way around the gate, not an oversight to be
//!   assumed away.
//!
//! HONESTY LIMIT (CLAUDE.md s4, s6): memgate proves that a well-formed
//! declaration names things that EXIST at write time. It does NOT prove that the
//! cited mechanism actually enforces the rule or works; the existence check is a
//! single observation and is not repeated (a mechanism deleted later is not
//! noticed -- TOCTOU); a `doc` `#fragment` is stripped and the heading's
//! existence is not checked. "memgate is installed, so the memory rules are
//! enforced" is a false sentence.
//!
//! Every verdict (allow / deny / ask) is recorded by this crate itself through
//! `usage_log::record_verdict`, and every deny / ask also appends the exact tool
//! input to `~/.memgate/blocks.jsonl` ([`write_block_record`]); a failed record
//! never changes the verdict. The gate runs under `run_pretooluse_guarded`, so a
//! panic exits 2 (a block), never 0.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod exist;
mod fm;
mod index;
mod ratchet;
mod scope;

use harness_core::usage_log::{self, Kind, Outcome};
use serde_json::Value;
use std::path::Path;

const HONESTY: &str = "注: memgate が確かめるのは「宣言した対象が書き込み時点で実在する」ことだけです。その mechanism が実際に規則を強制していること、後で対象が消えていないこと (再検査しません)、doc の見出しの実在は検査していません。また実在検査は repo の slug が memory dir の slug と一致するとき (R4) だけ行い、満たさなければ通過ではなく ask です。";

const GUIDE: &str = "分類の選択肢: ルールなら mechanism を実装して `enforced_by: mechanism:<file:line | hook 名>`、実装前なら backlog に RED で起票して `enforced_by: backlog:<id>`、ルールでなければ repo の doc に書いて `enforced_by: doc:<path>`、失効なら `status: superseded` + `supersedes: [<memory 名>]`、または memory に入れない。キーは frontmatter の `metadata:` の内側に置きます。";

struct Finding {
    rule: &'static str,
    msg: String,
}

fn undetermined(msg: impl Into<String>) -> Finding {
    Finding {
        rule: "undetermined",
        msg: format!("判定不能 (undetermined): {}", msg.into()),
    }
}

enum Verdict {
    /// Not a memory-dir write: print nothing, record nothing.
    Silent,
    Allow,
    Deny(Vec<Finding>),
    Ask(Vec<String>),
}

fn str_field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn apply_edit(content: &str, old: &str, new: &str, all: bool) -> Result<String, String> {
    if old.is_empty() {
        return Err("old_string が空です".to_string());
    }
    let n = content.matches(old).count();
    if n == 0 {
        return Err("old_string が現在の内容に見つかりません".to_string());
    }
    if n > 1 && !all {
        return Err(format!(
            "old_string が {n} 箇所に一致し、replace_all が無いので結果を一意に決められません"
        ));
    }
    Ok(if all {
        content.replace(old, new)
    } else {
        content.replacen(old, new, 1)
    })
}

/// The post-write content of the target, or why it cannot be computed.
fn post_write_content(tool: &str, ti: &Value, path: &Path) -> Result<String, String> {
    if tool == "Write" {
        return match ti.get("content") {
            Some(Value::String(s)) => Ok(s.clone()),
            other => Err(format!(
                "Write の content が文字列ではありません: {other:?}"
            )),
        };
    }
    let mut cur = std::fs::read_to_string(path)
        .map_err(|e| format!("{tool} の対象 {} を読めません: {e}", path.display()))?;
    let edits: Vec<&Value> = if tool == "Edit" {
        vec![ti]
    } else {
        match ti.get("edits").and_then(Value::as_array) {
            Some(a) if !a.is_empty() => a.iter().collect(),
            _ => return Err("MultiEdit の edits が空または配列ではありません".to_string()),
        }
    };
    for (i, e) in edits.iter().enumerate() {
        let (Some(old), Some(new)) = (str_field(e, "old_string"), str_field(e, "new_string"))
        else {
            return Err(format!(
                "{tool} の edit #{}: old_string / new_string が文字列ではありません",
                i + 1
            ));
        };
        let all = match e.get("replace_all") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(other) => {
                return Err(format!(
                    "edit #{}: replace_all が真偽値ではありません: {other:?}",
                    i + 1
                ))
            }
        };
        cur = apply_edit(&cur, old, new, all)
            .map_err(|m| format!("{tool} の edit #{}: {m}", i + 1))?;
    }
    Ok(cur)
}

fn judge_target(tool: &str, ti: &Value, t: &scope::Target, cwd: Option<&str>) -> Verdict {
    let shown = t.path().display().to_string();
    if tool == "NotebookEdit" {
        return Verdict::Deny(vec![Finding {
            rule: "notebook",
            msg: format!(
                "NotebookEdit は memory ディレクトリに書けません ({shown})。memory は .md のみです"
            ),
        }]);
    }
    if t.rel.is_empty() {
        return Verdict::Deny(vec![undetermined(format!(
            "{shown} は memory ディレクトリそのものでファイルではありません"
        ))]);
    }
    let name_is_md = t
        .rel
        .last()
        .is_some_and(|n| n.len() > 3 && n.to_ascii_lowercase().ends_with(".md"));
    if !name_is_md {
        return Verdict::Deny(vec![Finding {
            rule: "non-md",
            msg: format!("memory に置けるのは .md ファイルだけです: {shown}"),
        }]);
    }
    let path = t.path();
    let content = match post_write_content(tool, ti, &path) {
        Ok(c) => c,
        Err(m) => return Verdict::Deny(vec![undetermined(m)]),
    };
    let mut denies: Vec<Finding> = Vec::new();
    let mut asks: Vec<String> = Vec::new();

    if t.is_index() {
        match index::check(&content, &t.mem_root) {
            Ok(bad) => {
                for (n, m) in bad {
                    denies.push(Finding {
                        rule: "index-line",
                        msg: format!("MEMORY.md {n} 行目: {m}"),
                    });
                }
            }
            Err(e) => denies.push(undetermined(format!(
                "索引のリンク先の実在を観測できません: {e}"
            ))),
        }
    } else {
        match fm::classify(&content) {
            Err(f) => denies.push(Finding {
                rule: f.rule,
                msg: format!("{shown}: {}", f.msg),
            }),
            Ok(c) => {
                let sup = exist::check_supersedes(&c.supersedes, &t.mem_root);
                for m in sup.denies {
                    denies.push(Finding {
                        rule: "existence",
                        msg: format!("{shown}: {m}"),
                    });
                }
                if !c.items.is_empty() {
                    let repo = exist::resolve_repo(cwd, &t.slug);
                    let r = exist::check_items(&c.items, &repo);
                    for m in r.denies {
                        denies.push(Finding {
                            rule: "existence",
                            msg: format!("{shown}: {m}"),
                        });
                    }
                    for m in r.asks {
                        asks.push(format!("{shown}: {m}"));
                    }
                }
            }
        }
    }

    // R7: judged for every write, on the post-write size.
    let new_len = content.len() as u64;
    match (ratchet::total(&t.mem_root), ratchet::current_size(&path)) {
        (Ok(total), Ok(old)) => {
            let after = total.saturating_sub(old).saturating_add(new_len);
            if let Some(m) = ratchet::judge(total, after) {
                denies.push(Finding {
                    rule: "total-ratchet",
                    msg: format!("{shown}: {m}"),
                });
            }
        }
        (Err(e), _) | (_, Err(e)) => denies.push(undetermined(format!(
            "memory ディレクトリの総量を測れません: {e}"
        ))),
    }

    if !denies.is_empty() {
        Verdict::Deny(denies)
    } else if !asks.is_empty() {
        Verdict::Ask(asks)
    } else {
        Verdict::Allow
    }
}

fn judge(raw: &str, home: &Path) -> (Verdict, Option<String>) {
    let v: Value = match serde_json::from_str(raw.trim()) {
        Ok(v) => v,
        Err(e) => {
            return (
                Verdict::Deny(vec![undetermined(format!(
                    "hook payload を解析できません: {e}"
                ))]),
                None,
            )
        }
    };
    let Some(tool) = str_field(&v, "tool_name") else {
        return (
            Verdict::Deny(vec![undetermined("payload に tool_name がありません")]),
            None,
        );
    };
    let key = match tool {
        "Write" | "Edit" | "MultiEdit" => "file_path",
        "NotebookEdit" => "notebook_path",
        // Not a tool memgate inspects.
        _ => return (Verdict::Silent, None),
    };
    let Some(ti) = v.get("tool_input").filter(|t| t.is_object()) else {
        return (
            Verdict::Deny(vec![undetermined(format!(
                "{tool} の tool_input がオブジェクトではありません"
            ))]),
            None,
        );
    };
    let path = match ti.get(key) {
        Some(Value::String(p)) if !p.is_empty() => p.as_str(),
        other => {
            return (
                Verdict::Deny(vec![undetermined(format!(
                    "{tool} の {key} が文字列ではありません: {other:?}"
                ))]),
                None,
            )
        }
    };
    let cwd = str_field(&v, "cwd");
    match scope::classify(path, cwd, home) {
        scope::Scope::Out => (Verdict::Silent, None),
        scope::Scope::Undetermined(m) => {
            (Verdict::Deny(vec![undetermined(m)]), Some(path.to_string()))
        }
        scope::Scope::In(t) => (judge_target(tool, ti, &t, cwd), Some(path.to_string())),
    }
}

fn emit(decision: &str, reason: &str) {
    let out = serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    });
    println!("{out}");
}

/// Append the exact tool input and the violation kind of a deny / ask to
/// `~/.memgate/blocks.jsonl` (memory/block-must-record-what-it-blocked: a block
/// keeps what it blocked). Never silent on failure, never changes the verdict.
fn write_block_record(outcome: &str, rule: &str, path: Option<&str>, reason: &str, raw: &str) {
    const CAP: usize = 1 << 20;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (input, truncated) = if raw.len() > CAP {
        let mut end = CAP;
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        (&raw[..end], true)
    } else {
        (raw, false)
    };
    let rec = serde_json::json!({
        "ts": ts,
        "gate": "memgate",
        "outcome": outcome,
        "rule": rule,
        "path": path,
        "reason": reason,
        "input": input,
        "input_truncated": truncated,
    });
    let file = harness_core::config::base_dir("memgate").join("blocks.jsonl");
    if let Err(e) = harness_core::append::append_line(&file, &rec.to_string()) {
        eprintln!(
            "memgate: WARNING this {outcome} could NOT be recorded in {} ({e}); the blocked call was {raw}",
            file.display()
        );
    }
}

fn record_usage(outcome: Outcome, rule: Option<&str>) {
    let r = std::panic::catch_unwind(|| {
        usage_log::record_verdict(Kind::Pretooluse, "memgate", outcome, rule)
    });
    match r {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("warning: memgate usage record failed: {e}"),
        Err(_) => eprintln!("warning: memgate usage record panicked; this record is LOST"),
    }
}

fn gate() {
    let raw = harness_core::hook::read_stdin();
    let home = harness_core::config::home();
    let (verdict, path) = judge(&raw, &home);
    match verdict {
        Verdict::Silent => {}
        Verdict::Allow => {
            record_usage(Outcome::Allow, None);
        }
        Verdict::Deny(findings) => {
            let rule = findings.first().map_or("undetermined", |f| f.rule);
            let body: Vec<String> = findings.iter().map(|f| format!("- {}", f.msg)).collect();
            let classification = findings.iter().any(|f| {
                matches!(
                    f.rule,
                    "missing-enforced-by" | "bad-frontmatter" | "bad-classification" | "existence"
                )
            });
            let guide = if classification {
                format!("{GUIDE}\n")
            } else {
                String::new()
            };
            let reason = format!(
                "[memgate] memory への書き込みを deny しました。\n{}\n{guide}{HONESTY}",
                body.join("\n")
            );
            emit("deny", &reason);
            write_block_record("deny", rule, path.as_deref(), &reason, &raw);
            record_usage(Outcome::Deny, Some(rule));
        }
        Verdict::Ask(asks) => {
            let body: Vec<String> = asks.iter().map(|m| format!("- {m}")).collect();
            let reason = format!(
                "[memgate] 実在を確認できないので人間に確認します (deny ではなく ask: 通過ではありません)。\n{}\n{HONESTY}",
                body.join("\n")
            );
            emit("ask", &reason);
            write_block_record(
                "ask",
                "existence-unconfirmed",
                path.as_deref(),
                &reason,
                &raw,
            );
            record_usage(Outcome::Ask, Some("existence-unconfirmed"));
        }
    }
}

fn main() {
    let sub = std::env::args().nth(1).unwrap_or_default();
    match sub.as_str() {
        "gate" => harness_core::hook::run_pretooluse_guarded("memgate", gate),
        _ => {
            eprintln!("usage: memgate gate");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_needs_a_unique_match_unless_replace_all() {
        assert!(apply_edit("a b a", "a", "x", false).is_err());
        assert_eq!(apply_edit("a b a", "a", "x", true), Ok("x b x".to_string()));
        assert!(apply_edit("a", "z", "x", false).is_err());
        assert!(apply_edit("a", "", "x", false).is_err());
    }

    #[test]
    fn empty_payload_is_a_deny_not_silent() {
        let (v, _) = judge("", Path::new("/h"));
        assert!(matches!(v, Verdict::Deny(_)));
    }
}

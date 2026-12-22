#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde spec `pg-subagent-only` R3 (2026-12-22): parallelguard の文書が実挙動
//! 「負荷で止めるのは main の Agent/Task と subagent 内の全ツール。main のそれ以外は止めない」
//! に合っていることを、文書を読んで文字列で検査する。
//!
//! DOES NOT PROVE:
//! - 文書の記述が実装の挙動と意味的に一致していること（挙動は別のテストが見る。ここは語の有無だけ）。
//! - version を bump したこと（HEAD との比較が要るので見ない）。3 ファイルが同じ値であることだけ見る。
//! - 文書の変更が gate の挙動変更と同じコミットにあること（git 履歴は見ない）。
//! - 検査語の候補リスト外の言い回しで書かれた正しい記述（その場合はこのテストが偽陽性で落ちる）。
//! - tool_gate.rs 等の doc comment（A5 の一部）。ここでは見ない。

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    let p = root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn read_opt(rel: &str) -> Option<String> {
    std::fs::read_to_string(root().join(rel)).ok()
}

fn has_any(text: &str, words: &[&str]) -> bool {
    let low = text.to_lowercase();
    words.iter().any(|w| low.contains(&w.to_lowercase()))
}

/// (name, text) for the docs that must carry the main/subagent distinction.
fn main_docs() -> Vec<(String, String)> {
    let glossary = read("docs/GLOSSARY.md");
    let line = glossary
        .lines()
        .find(|l| l.contains("| parallelguard |"))
        .expect("GLOSSARY has a parallelguard row")
        .to_string();
    let main_rs = read("crates/parallelguard/src/main.rs");
    let header: Vec<&str> = main_rs
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .collect();
    let mut v = vec![
        ("docs/GLOSSARY.md parallelguard row".to_string(), line),
        (
            "crates/parallelguard/src/main.rs header".to_string(),
            header.join("\n"),
        ),
    ];
    for f in ["README.md", "README.ja.md"] {
        let rel = format!("crates/parallelguard/{f}");
        if let Some(t) = read_opt(&rel) {
            v.push((rel, t));
        }
    }
    v
}

/// All texts scanned for unqualified "every tool" claims.
fn all_texts() -> Vec<(String, String)> {
    let mut v = main_docs();
    v.push((
        "docs/specs/parallelguard.md".into(),
        read("docs/specs/parallelguard.md"),
    ));
    v.push((
        "crates/parallelguard/Cargo.toml".into(),
        read("crates/parallelguard/Cargo.toml"),
    ));
    v.push((
        "crates/parallelguard/.claude-plugin/plugin.json".into(),
        read("crates/parallelguard/.claude-plugin/plugin.json"),
    ));
    v.push((
        "marketplace.json parallelguard entry".into(),
        marketplace_entry(),
    ));
    v
}

fn marketplace_entry() -> String {
    let m = read(".claude-plugin/marketplace.json");
    let i = m
        .find("\"name\": \"parallelguard\"")
        .expect("marketplace has parallelguard");
    let rest = &m[i..];
    let end = rest[1..].find("\"name\":").map(|j| j + 1).unwrap_or(rest.len());
    rest[..end].to_string()
}

const MAIN_PASS: &[&str] = &[
    "止めない",
    "素通し",
    "通過させ",
    "そのまま通",
    "対象外",
    "not gated",
    "not blocked",
    "not denied",
    "never denied",
    "never blocks",
    "does not block",
    "does not deny",
    "pass through",
    "passes through",
    "are allowed",
    "left alone",
    "untouched",
];
const SUBAGENT_STOP: &[&str] = &[
    "subagent 内",
    "subagent内",
    "subagent の中",
    "inside a subagent",
    "inside subagents",
    "within a subagent",
    "in a subagent",
    "from a subagent",
    "subagent's",
    "subagent tool",
    "subagent 自身",
];
const ALL_TOOLS: &[&str] = &["全ツール", "every tool", "all tools", "any tool", "すべてのツール"];

#[test]
fn a_docs_state_main_passes_and_subagent_is_stopped() {
    let mut bad = vec![];
    for (name, text) in main_docs() {
        let main_ok = has_any(&text, &["main"]) && has_any(&text, MAIN_PASS);
        let sub_ok = has_any(&text, SUBAGENT_STOP)
            && has_any(&text, ALL_TOOLS)
            && has_any(&text, &["過負荷", "overload", "負荷"]);
        if !main_ok {
            bad.push(format!(
                "{name}: main の Agent/Task 以外は負荷で止めない旨が見当たらない"
            ));
        }
        if !sub_ok {
            bad.push(format!(
                "{name}: subagent 内は全ツールを過負荷で止める旨が見当たらない"
            ));
        }
    }
    assert!(bad.is_empty(), "R3(a) 違反:\n{}", bad.join("\n"));
}

#[test]
fn b_no_undistinguished_all_tools_deny_claim() {
    let distinguishing: &[&str] = &[
        "main",
        "subagent 内",
        "subagent内",
        "subagent の",
        "inside a subagent",
        "within a subagent",
        "in a subagent",
        "from a subagent",
        "subagent's",
    ];
    let historical: &[&str] = &["以前", "旧", "previously", "formerly", "used to"];
    let mut bad = vec![];
    for (name, text) in all_texts() {
        for (n, line) in text.lines().enumerate() {
            let flagged = has_any(line, ALL_TOOLS)
                || has_any(line, &["every tool call", "holds every tool"]);
            if flagged && !has_any(line, distinguishing) && !has_any(line, historical) {
                bad.push(format!("{name}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    // description fields must also not describe the retired per-session Bash cap.
    for (name, text) in all_texts() {
        if name.contains("Cargo.toml") || name.contains("plugin.json") || name.contains("marketplace")
        {
            if has_any(&text, &["in-flight bash", "per-session concurrency cap"]) {
                bad.push(format!("{name}: 廃止済みの Bash 件数上限の description が残っている"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "R3(b) 区別なしに「全ツール」を止めると読める記述が残っている:\n{}",
        bad.join("\n")
    );
}

#[test]
fn c_main_rs_load_is_fine_comment_removed() {
    let main_rs = read("crates/parallelguard/src/main.rs");
    assert!(
        !main_rs.contains("Load is fine: pass regardless of queue position"),
        "R3(c): main.rs に旧コメント「Load is fine: pass regardless of queue position」が残っている"
    );
}

#[test]
fn d_stale_ticket_stall_max_90s_per_ticket_documented() {
    let mut found = false;
    for (_, text) in all_texts() {
        for line in text.lines() {
            let n90 = has_any(line, &["90 秒", "90秒", "90 s", "90s", "90 seconds"]);
            let max = has_any(line, &["最大", "up to", "at most", "max"]);
            let per = has_any(
                line,
                &["1 件", "1件", "件あたり", "per ticket", "each ticket", "per stale", "one stale", "one ticket"],
            );
            if n90 && max && per {
                found = true;
            }
        }
    }
    assert!(
        found,
        "R3(d): 放置 ticket による停止が「1 件あたり最大 90 秒」と書かれた行がどの文書にも無い"
    );
}

fn version_in(text: &str, marker: &str) -> String {
    let i = text
        .find(marker)
        .unwrap_or_else(|| panic!("marker {marker} not found"));
    let rest = &text[i + marker.len()..];
    let q1 = rest.find('"').expect("open quote");
    let rest = &rest[q1 + 1..];
    let q2 = rest.find('"').expect("close quote");
    rest[..q2].to_string()
}

#[test]
fn e_versions_agree_across_three_files() {
    let cargo = read("crates/parallelguard/Cargo.toml");
    let c = version_in(&cargo, "\nversion =");
    let p = version_in(&read("crates/parallelguard/.claude-plugin/plugin.json"), "\"version\":");
    let m = version_in(&marketplace_entry(), "\"version\":");
    assert!(
        c == p && p == m,
        "version が 3 ファイルで一致しない: Cargo.toml={c} plugin.json={p} marketplace.json={m}"
    );
}

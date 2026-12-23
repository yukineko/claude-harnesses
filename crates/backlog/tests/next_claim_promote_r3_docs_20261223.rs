#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! spec next-claim-promote R3: 手順書・仕様・コード内コメントが、
//! `backlog next --claim` 自身が want を昇格する実装に一致していること。
//!
//! すべて文書（テキスト）の検査であり、`next --claim` の挙動は何も証明しない。

use std::path::PathBuf;

/// 読めなければ panic する（空文字列を「問題なし」と読ませない）。
fn read(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("読めない: {}: {e}", path.display()));
    assert!(!text.trim().is_empty(), "空のファイル: {}", path.display());
    text
}

/// 空白・改行・バッククォート・強調記号を落とす（折り返しと装飾の違いを無視する）。
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '`' && *c != '*')
        .collect()
}

/// `start` で始まる見出しから、次の `end` で始まる行の手前まで。無ければ panic。
fn section(text: &str, start: &str, end: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let from = lines
        .iter()
        .position(|l| l.starts_with(start))
        .unwrap_or_else(|| panic!("節が無い: {start}"));
    let len = lines[from + 1..]
        .iter()
        .position(|l| l.starts_with(end))
        .unwrap_or_else(|| panic!("節の終端が無い: {end}"));
    lines[from..=from + len].join("\n")
}

/// 箇条書き・番号項目・段落の単位に分ける。code fence 内は 1 行が 1 単位。
fn units(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut fenced = false;
    let mut open = false;
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            fenced = !fenced;
            open = false;
            continue;
        }
        if t.is_empty() {
            open = false;
            continue;
        }
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        let numbered = digits > 0 && t[digits..].starts_with(". ");
        let starts = fenced || t.starts_with("- ") || t.starts_with('#') || numbered;
        if open && !starts {
            let last = out.last_mut().unwrap();
            last.push('\n');
            last.push_str(line);
        } else {
            out.push(line.to_string());
            open = !fenced;
        }
    }
    out
}

const LOOP_SKILL: &str = "crates/fde/skills/loop/SKILL.md";
const WANTS: &str = "docs/specs/wants-list.md";

/// acceptance 1（消える側）: `next --claim` の直前の手動昇格を必須とする指示が無い。
/// 証明しないこと: 別の言い回し（「事前に」など）で同じ指示が残っていないこと。driver の挙動。
#[test]
fn loop_skill_drops_manual_promote_before_claim() {
    let text = read(LOOP_SKILL);
    assert!(
        !squash(&text).contains(&squash(
            "`backlog next --claim` の**直前**に毎サイクル `backlog want promote --next` を実行する"
        )),
        "手動昇格の必須指示が残っている"
    );
    for sentence in text.split(['。', '\n']) {
        let demands = sentence.contains("want promote --next")
            && (sentence.contains("直前") || sentence.contains("毎サイクル"));
        let negated = sentence.contains("不要") || sentence.contains("ない");
        assert!(!demands || negated, "手動昇格を求める文: {sentence}");
    }
}

/// acceptance 1（ある側）: `next --claim` 自身が順序どおり昇格して claim すること、
/// 昇格できないときは非 0 で何も claim せず、盲目的に進めず報告することが 3-1 に書かれている。
/// 証明しないこと: 文の意味（否定文かどうか）や、実装がそのとおり動くこと。
#[test]
fn loop_skill_describes_claim_side_promotion() {
    let pick = section(&read(LOOP_SKILL), "### 3-1. ", "### ");
    let all = units(&pick);
    let order = all.iter().any(|u| {
        let s = squash(u);
        s.contains("backlognext--claim")
            && s.contains("昇格")
            && (s.contains("自身") || s.contains("自動"))
            && s.contains("p0→p1→readyのwant→p2")
    });
    assert!(
        order,
        "3-1 に「next --claim 自身が p0 → p1 → ready の want → p2 で昇格して claim する」項が無い"
    );
    let refusal = all.iter().any(|u| {
        let s = squash(u);
        s.contains("昇格")
            && (s.contains("非0") || s.contains("非ゼロ"))
            && (s.contains("何もclaim") || s.contains("claimしない") || s.contains("claimせず"))
            && s.contains("盲目的")
            && s.contains("報告")
    });
    assert!(
        refusal,
        "3-1 に「昇格できないときは非 0 で何も claim しない。盲目的に進めず報告する」項が無い"
    );
}

/// acceptance 2: 3-1a の手順 2 が「次の `backlog next --claim` が昇格する」に改まっている。
/// 証明しないこと: 実際に次の claim で昇格されること。
#[test]
fn loop_skill_want_step_points_at_next_claim() {
    let text = read(LOOP_SKILL);
    assert!(
        !squash(&text).contains(&squash(
            "次のサイクルの `want promote --next` が task にする"
        )),
        "旧い記述が残っている"
    );
    let wants = section(&text, "### 3-1a. ", "### ");
    let ok = units(&wants).iter().any(|u| {
        u.contains("backlog want ready <ID>")
            && u.contains("backlog next --claim")
            && u.contains("昇格")
    });
    assert!(
        ok,
        "3-1a の want ready の手順に「backlog next --claim が昇格する」が無い"
    );
}

/// acceptance 3: wants-list.md §8 の実現方法が `next --claim` による機械的な昇格に改まり、
/// ユーザー指示が逐語で引用されている。
/// 証明しないこと: 引用の日付や出所の正しさ、実装が機械的に行うこと。
#[test]
fn wants_list_section8_is_mechanical_and_quotes_instruction() {
    let s8 = section(&read(WANTS), "## 8.", "## 9.");
    let flat = squash(&s8);
    assert!(
        !flat.contains(&squash("driver は 1 cycle の先頭で `backlog next` を覗き")),
        "§8 に driver が覗いて昇格する旧い実現方法が残っている"
    );
    assert!(
        flat.contains(&squash(
            "これが機械的にfde loopで実施されないのが問題なので、まずそれをなおして。memoryに頼るとこういうことになる"
        )),
        "§8 に 2026-12-23 のユーザー指示の逐語引用が無い"
    );
    let ok = units(&s8).iter().any(|u| {
        let s = squash(u);
        s.contains("backlognext--claim") && s.contains("昇格") && s.contains("機械的")
    });
    assert!(
        ok,
        "§8 に「backlog next --claim が機械的に昇格する」項が無い"
    );
}

/// acceptance 4: §4 の `/fde:loop` 節に、driver が Step 3-1 の前に昇格を足す記述が無い。
/// 証明しないこと: 代わりに書かれた記述が正しいこと（消えたことしか見ない）。
#[test]
fn wants_list_section4_drops_step_before_pick() {
    let s4 = section(&read(WANTS), "## 4.", "## 5.");
    assert!(s4.contains("/fde:loop"), "§4 に /fde:loop の記述が無い");
    for sentence in squash(&s4).split('。') {
        let demands = sentence.contains("3-1の前に") && sentence.contains("promote--next");
        let negated = sentence.contains("不要") || sentence.contains("ない");
        assert!(!demands || negated, "§4 に旧い記述が残っている: {sentence}");
    }
}

/// acceptance 5: `Command::Next` のコメントが、昇格時の tasks.toml / wants.toml への書き込みと
/// primary working tree での拒否を記述し、無条件の「書かない」が残っていない。
/// 証明しないこと: 実際に書くこと・拒否することや、文の係り受けの正しさ。
#[test]
fn command_next_comment_describes_promotion_writes() {
    let src = read("crates/backlog/src/main.rs");
    let lines: Vec<&str> = src.lines().collect();
    let arm = (0..lines.len())
        .filter(|&i| lines[i].trim() == "Command::Next {")
        .collect::<Vec<_>>();
    assert_eq!(arm.len(), 1, "Command::Next の match arm を特定できない");
    let start = arm[0];
    let indent = &lines[start][..lines[start].len() - lines[start].trim_start().len()];
    let next_arm = format!("{indent}Command::");
    let end = (start + 1..lines.len())
        .find(|&i| lines[i].starts_with(&next_arm))
        .unwrap_or_else(|| panic!("Command::Next の終端が無い"));
    let mut head = start;
    while head > 0 && lines[head - 1].trim_start().starts_with("//") {
        head -= 1;
    }
    let comment = lines[head..end]
        .iter()
        .filter_map(|l| l.trim_start().strip_prefix("//"))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    let lower = comment.to_lowercase();
    assert!(
        !lower.contains("`next --claim` does not write tasks.toml: it records"),
        "無条件の「next --claim does not write tasks.toml」が残っている: {comment}"
    );
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    assert!(has(&["promot", "昇格"]), "昇格の記述が無い: {comment}");
    assert!(lower.contains("tasks.toml"), "tasks.toml が無い: {comment}");
    assert!(lower.contains("wants.toml"), "wants.toml が無い: {comment}");
    assert!(lower.contains("primary"), "primary の記述が無い: {comment}");
    assert!(has(&["refus", "拒否"]), "拒否の記述が無い: {comment}");
}

/// acceptance 6: backlog の SKILL.md の `next --claim` の説明に ready の want の自動昇格と、
/// 昇格で変わった store を linked worktree で commit することが書かれている。
/// 証明しないこと: 実際の昇格や commit の有無。
#[test]
fn backlog_skill_documents_auto_promotion_and_commit() {
    let text = read("crates/backlog/skills/backlog/SKILL.md");
    let all = units(&text);
    assert!(
        all.iter().any(|u| {
            u.contains("next --claim")
                && u.contains("ready")
                && u.contains("want")
                && u.contains("昇格")
        }),
        "next --claim の説明に ready の want の自動昇格が無い"
    );
    assert!(
        all.iter().any(|u| {
            u.contains("昇格") && u.contains("linked worktree") && u.contains("commit")
        }),
        "昇格で変わった store を linked worktree で commit する記述が無い"
    );
}

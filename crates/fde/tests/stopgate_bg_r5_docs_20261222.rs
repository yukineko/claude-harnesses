//! fde-stopgate-bg R5 / A3: 文書・裁定記録・module doc・version が実挙動
//! （background_tasks 1 件以上なら P-branch も advisory、判定不能は初回 block）に合っていること。
//!
//! DOES NOT PROVE: 文書の記述が実挙動（stop-gate の判定コード）と意味的に一致すること。
//! ここで見るのは「所有ブランチ／P-branch／unmerged の記述の近傍に、background 中は通知になる旨の
//! 語が在る」ことだけで、語の候補リストによる粗い機械判定である。実挙動そのものは R1-R4 のテストが見る。
//! 文面の正しさ・読みやすさ・version の値が適切かどうか（0.1.337 より大きいこと以外）も証明しない。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

/// 所有ブランチ系の記述を指す語。
const BRANCH_TERMS: &[&str] = &[
    "所有ブランチ",
    "P-branch",
    "unmerged",
    "未 merge",
    "未merge",
    "own branch",
];
/// background を指す語。
const BG_TERMS: &[&str] = &["background", "バックグラウンド", "背景"];
/// 通知（advisory）を指す語。
const NOTICE_TERMS: &[&str] = &["advisory", "systemMessage", "通知"];
/// 判定不能は初回 block を指す語（A3）。
const FIRST_BLOCK_TERMS: &[&str] = &["初回", "first stop", "first"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    let p = root().join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn has_any(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|t| s.contains(t))
}

/// `text` 内の `anchors` の各出現について前後 `radius` 文字の窓を返す。
fn windows(text: &str, anchors: &[&str], radius: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    for a in anchors {
        for (byte_idx, _) in text.match_indices(a) {
            let ci = text[..byte_idx].chars().count();
            let lo = ci.saturating_sub(radius);
            let hi = (ci + a.chars().count() + radius).min(chars.len());
            out.push(chars[lo..hi].iter().collect());
        }
    }
    out
}

/// 分岐語の近傍に background 語と通知語が同居する窓が 1 つ以上あること。
fn assert_branch_bg_notice(label: &str, text: &str) {
    let ws = windows(text, BRANCH_TERMS, 300);
    assert!(
        !ws.is_empty(),
        "{label}: {BRANCH_TERMS:?} のいずれの記述も無い"
    );
    assert!(
        ws.iter().any(|w| has_any(w, BG_TERMS) && has_any(w, NOTICE_TERMS)),
        "{label}: 所有ブランチ/P-branch/unmerged の記述の近く(前後300字)に、background 中は通知になる旨 \
         (背景語 {BG_TERMS:?} と通知語 {NOTICE_TERMS:?} の両方)が無い"
    );
}

/// 分岐語の近傍に「判定不能は初回 block」の語が在ること（A3）。
fn assert_branch_first_block(label: &str, text: &str) {
    let ws = windows(text, BRANCH_TERMS, 400);
    assert!(
        ws.iter().any(|w| has_any(w, FIRST_BLOCK_TERMS) && w.contains("block")),
        "{label}: 所有関係が判定不能なときは初回 block である旨 ({FIRST_BLOCK_TERMS:?} と block) が \
         所有ブランチ/P-branch の記述の近くに無い"
    );
}

/// 見出し/語 `start` から次の `end_marker`（無ければ末尾）までを返す。
fn section<'a>(text: &'a str, start: &str, end_marker: &str) -> &'a str {
    let i = text
        .find(start)
        .unwrap_or_else(|| panic!("「{start}」が見つからない"));
    let rest = &text[i + start.len()..];
    let j = rest.find(end_marker).unwrap_or(rest.len());
    &rest[..j]
}

#[test]
fn readme_stopgate_advisory_row_covers_p_branch_and_first_block() {
    let t = read("crates/fde/README.ja.md");
    let adv: Vec<&str> = t
        .lines()
        .filter(|l| l.contains("stop-gate") && l.contains("advisory"))
        .collect();
    assert!(
        !adv.is_empty(),
        "README.ja.md: stop-gate の advisory 行が無い"
    );
    assert!(
        adv.iter().any(|l| has_any(l, BRANCH_TERMS)),
        "README.ja.md: stop-gate の advisory 行が P-branch/所有ブランチも advisory になる旨に触れていない"
    );
    assert!(
        adv.iter().any(|l| l.contains("P-driver")),
        "README.ja.md: advisory 行が P-driver の block が優先のままである旨に触れていない"
    );
}

#[test]
fn readme_owned_branch_row_says_advisory_in_background() {
    let t = read("crates/fde/README.ja.md");
    let rows: Vec<&str> = t.lines().filter(|l| l.contains("所有ブランチ")).collect();
    assert!(!rows.is_empty(), "README.ja.md: 所有ブランチ行が無い");
    assert!(
        rows.iter().any(|l| has_any(l, BG_TERMS) && has_any(l, NOTICE_TERMS)),
        "README.ja.md: 所有ブランチ行に、background 中は通知(advisory/systemMessage/通知)になる旨が無い"
    );
    assert_branch_first_block("README.ja.md", &t);
}

#[test]
fn a_understand_states_same_in_both_sections() {
    let t = read("crates/fde/skills/fde/references/a-understand.md");
    let adv = section(&t, "stop-gate の advisory", "\n\n");
    assert!(
        has_any(adv, BRANCH_TERMS) && has_any(adv, BG_TERMS),
        "a-understand.md「stop-gate の advisory」: P-branch/所有ブランチも background 中は advisory になる旨が無い"
    );
    let goal = section(&t, "ゴールまで止まらない仕組み", "\n\n");
    assert!(
        has_any(goal, BRANCH_TERMS) && has_any(goal, BG_TERMS) && has_any(goal, NOTICE_TERMS),
        "a-understand.md「ゴールまで止まらない仕組み」: 所有ブランチの block が background 中は通知になる旨が無い"
    );
    assert_branch_bg_notice("a-understand.md", &t);
    assert_branch_first_block("a-understand.md", &t);
}

#[test]
fn loop_skill_paragraph_mentions_branch_advisory_in_background() {
    let t = read("crates/fde/skills/loop/SKILL.md");
    assert!(
        t.contains("止まる理由ではない"),
        "SKILL.md に「止まる理由ではない」が無い"
    );
    assert!(
        t.contains("出口ではない"),
        "SKILL.md に「出口ではない」が無い"
    );
    assert_branch_bg_notice("loop/SKILL.md", &t);
}

#[test]
fn ruling_keeps_original_sentence_and_records_2026_12_22_amendment() {
    let t = read("docs/rulings.md");
    let sec = section(&t, "### ruling-20261216-no-autodrive", "\n### ");
    assert!(
        sec.contains("P-branch block (own unmerged committed branch) is unchanged"),
        "rulings.md: 元の文「P-branch block (own unmerged committed branch) is unchanged」が消えている(残すこと)"
    );
    assert!(
        sec.contains("2026-12-22"),
        "rulings.md: no-autodrive に 2026-12-22 の追記が無い"
    );
    assert!(
        has_any(sec, BG_TERMS) && has_any(sec, NOTICE_TERMS),
        "rulings.md: background 作業中に限り通知(advisory/systemMessage/通知)に改めた旨が無い"
    );
}

#[test]
fn p_branch_module_doc_matches_new_behaviour() {
    let t = read("crates/fde/src/p_branch.rs");
    let doc: String = t
        .lines()
        .take_while(|l| l.starts_with("//!") || l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    assert_branch_bg_notice("p_branch.rs module doc", &doc);
    assert_branch_first_block("p_branch.rs module doc", &doc);
}

#[test]
fn stop_gate_module_doc_matches_new_behaviour() {
    let t = read("crates/fde/src/stop_gate.rs");
    let doc: String = t
        .lines()
        .take_while(|l| l.starts_with("//!") || l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    assert_branch_bg_notice("stop_gate.rs module doc", &doc);
}

fn parse_ver(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap()).collect()
}

fn first_version_after(text: &str, from: usize) -> String {
    let rest = &text[from..];
    let i = rest.find("\"version\"").expect("version キーが無い");
    let after = &rest[i + "\"version\"".len()..];
    let q1 = after.find('"').unwrap();
    let after = &after[q1 + 1..];
    after[..after.find('"').unwrap()].to_string()
}

#[test]
fn fde_version_is_lockstep_and_above_0_1_337() {
    let cargo = read("crates/fde/Cargo.toml");
    let cargo_v = cargo
        .lines()
        .find_map(|l| l.strip_prefix("version = \""))
        .and_then(|r| r.split('"').next())
        .expect("Cargo.toml の version")
        .to_string();
    let plugin = read("crates/fde/.claude-plugin/plugin.json");
    let plugin_v = first_version_after(&plugin, 0);
    let market = read(".claude-plugin/marketplace.json");
    let at = market
        .find("\"name\": \"fde\"")
        .expect("marketplace に fde が無い");
    let market_v = first_version_after(&market, at);
    assert!(
        cargo_v == plugin_v && plugin_v == market_v,
        "fde version が lockstep でない: Cargo.toml={cargo_v} plugin.json={plugin_v} marketplace.json={market_v}"
    );
    assert!(
        parse_ver(&cargo_v) > parse_ver("0.1.337"),
        "fde version {cargo_v} は 0.1.337 より大きくなければならない"
    );
}

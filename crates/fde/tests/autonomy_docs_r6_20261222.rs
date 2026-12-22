#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R6: SKILL.md / README.ja.md document the ask-gate /
//! decide / pending mechanism, the stale "コードは強制しない" wording for the
//! merge/push undetermined case is gone, and the fde version is bumped in
//! lockstep across three files.
//!
//! Context window (explicit): for every line of SKILL.md that contains
//! "コードは強制しない", look at the lines within +-6 of it. If that window
//! contains both "判定不能" and ("merge" or "push"), the stale claim is still
//! attached to the merge/push undetermined context -> fail.
//!
//! このテストが証明しないこと:
//! - 文書の内容が実挙動と一致していること（語の存在のみ。実挙動は R1-R5 のテスト側）。
//! - 語が正しい文脈・意味で使われていること（`fde decide` が現れても説明が正しいとは限らない）。
//! - 「コードは強制しない」が窓の外（別文脈）に残っていないこと。窓は上記のとおり局所のみ。
//! - rollout 済みであること。version 検査は 0.1.340 より大きいことと 3 ファイル一致のみ。

use std::fs;
use std::path::{Path, PathBuf};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}
fn skill() -> String {
    read(&crate_dir().join("skills/fde/SKILL.md"))
}
fn readme() -> String {
    read(&crate_dir().join("README.ja.md"))
}

const TERMS: [&str; 5] = [
    "fde decide",
    "fde pending",
    "[close-call:",
    "[irreversible:",
    "ask-gate",
];

fn missing(doc: &str) -> Vec<&'static str> {
    TERMS.iter().copied().filter(|t| !doc.contains(t)).collect()
}

#[test]
fn skill_md_mentions_all_mechanism_terms() {
    let m = missing(&skill());
    assert!(m.is_empty(), "SKILL.md is missing: {m:?}");
}

#[test]
fn readme_ja_mentions_all_mechanism_terms() {
    let m = missing(&readme());
    assert!(m.is_empty(), "README.ja.md is missing: {m:?}");
}

#[test]
fn skill_md_no_longer_says_code_does_not_enforce_for_merge_push_undetermined() {
    let s = skill();
    let lines: Vec<&str> = s.lines().collect();
    let mut stale = vec![];
    for (i, l) in lines.iter().enumerate() {
        if !l.contains("コードは強制しない") {
            continue;
        }
        let lo = i.saturating_sub(6);
        let hi = (i + 6).min(lines.len() - 1);
        let win = lines[lo..=hi].join("\n");
        let lower = win.to_lowercase();
        if win.contains("判定不能") && (lower.contains("merge") || lower.contains("push")) {
            stale.push(format!("line {}: {l}", i + 1));
        }
    }
    assert!(stale.is_empty(), "stale claim remains: {stale:?}");
}

fn ver_tuple(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap()).collect()
}

fn json_version(p: &Path, fde_entry: bool) -> String {
    let v: serde_json::Value = serde_json::from_str(&read(p)).unwrap();
    if fde_entry {
        let e = v["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "fde")
            .expect("fde entry in marketplace.json");
        e["version"].as_str().unwrap().to_string()
    } else {
        v["version"].as_str().unwrap().to_string()
    }
}

#[test]
fn fde_version_above_0_1_340_and_three_files_agree() {
    let cargo: toml::Value = toml::from_str(&read(&crate_dir().join("Cargo.toml"))).unwrap();
    let c = cargo["package"]["version"].as_str().unwrap().to_string();
    let p = json_version(&crate_dir().join(".claude-plugin/plugin.json"), false);
    let m = json_version(
        &crate_dir().join("../../.claude-plugin/marketplace.json"),
        true,
    );
    assert!(
        c == p && p == m,
        "versions must match: Cargo={c} plugin.json={p} marketplace={m}"
    );
    assert!(
        ver_tuple(&c) > vec![0, 1, 340],
        "version must be > 0.1.340, got {c}"
    );
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-22): sm-relay-outside-repo R3. Docs and versions must match the
//! behaviour of SendMessage outside a git repo: even with no `.git` in any
//! ancestor of cwd, a relay to the session's own subagent (and to `main`)
//! passes, and any other destination is denied.
//!
//! DOES NOT PROVE: that the documented behaviour is what the gate really does
//! (R1/R2 tests cover that); that every document that mentions "repo not found"
//! together with SendMessage was found and fixed (the grep-completeness
//! acceptance is NOT checked here); that the wording is correct or complete
//! beyond the proximity of keyword groups; that rollout was run. It only checks
//! that, in the named files, a "outside repo" term has a "subagent" term and an
//! "allowed/passes" term within a +-300 char window, and that versions rose in
//! lockstep across three files.

use std::path::PathBuf;

const WINDOW: usize = 300;

const OUTSIDE: &[&str] = &[
    "repo の外",
    "repoの外",
    "git repo の外",
    "repo が見つからない",
    "repo が無い",
    "祖先に `.git` が無い",
    "祖先に .git が無い",
    "祖先に `.git` が",
    "outside a git repo",
    "outside the repo",
    "outside of a git repo",
    "outside a repo",
    "no `.git`",
    "no .git",
];
const SUBAGENT: &[&str] = &["subagent", "agentId"];
const ALLOW: &[&str] = &[
    "通る",
    "通す",
    "通り",
    "許可",
    "Allow",
    "allow",
    "passes",
    "permitted",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("repo root")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

fn windows(text: &str, anchor: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let a: Vec<char> = anchor.chars().collect();
    let mut out = Vec::new();
    if a.is_empty() || chars.len() < a.len() {
        return out;
    }
    for i in 0..=(chars.len() - a.len()) {
        if chars[i..i + a.len()] == a[..] {
            let s = i.saturating_sub(WINDOW);
            let e = (i + a.len() + WINDOW).min(chars.len());
            out.push(chars[s..e].iter().collect());
        }
    }
    out
}

fn has_any(w: &str, words: &[&str]) -> bool {
    words.iter().any(|t| w.contains(t))
}

/// Some window around an anchor must hold a subagent term and an allow term.
fn assert_note(label: &str, text: &str, anchors: &[&str], extra: &[&[&str]]) {
    let ok = anchors.iter().flat_map(|a| windows(text, a)).any(|w| {
        has_any(&w, SUBAGENT) && has_any(&w, ALLOW) && extra.iter().all(|g| has_any(&w, g))
    });
    assert!(
        ok,
        "{label}: no window (+-{WINDOW} chars) around any of {anchors:?} has a subagent term \
         {SUBAGENT:?} and an allow term {ALLOW:?} (extra groups {extra:?})"
    );
}

fn module_doc(rel: &str) -> String {
    read(rel)
        .lines()
        .take_while(|l| l.starts_with("//!") || l.trim().is_empty())
        .filter(|l| l.starts_with("//!"))
        .map(|l| l.trim_start_matches("//!").trim())
        .collect::<Vec<_>>()
        .join("\n")
}

fn line_with<'a>(text: &'a str, needle: &str) -> &'a str {
    text.lines()
        .find(|l| l.starts_with('|') && l.contains(needle))
        .unwrap_or_else(|| panic!("table row containing {needle:?} not found"))
}

#[test]
fn readme_table_repo_not_found_row_mentions_subagent_allowed() {
    let t = read("crates/session-master/README.ja.md");
    let row = line_with(&t, "repo が見つからない");
    assert_note("README table: repo-not-found row", &t, &[row], &[OUTSIDE]);
}

#[test]
fn readme_table_sendmessage_row_mentions_outside_repo() {
    let t = read("crates/session-master/README.ja.md");
    let row = line_with(&t, "SendMessage の宛先が確かめられない");
    assert_note("README table: SendMessage row", &t, &[row], &[OUTSIDE]);
}

#[test]
fn readme_sendmessage_rule_section_mentions_outside_repo() {
    let t = read("crates/session-master/README.ja.md");
    assert_note(
        "README SendMessage rule section",
        &t,
        &["自セッションの subagent と確かめられないときは Deny"],
        &[OUTSIDE],
    );
}

#[test]
fn session_master_skill_undeterminable_explains_outside_repo() {
    let t = read("crates/session-master/skills/session-master/SKILL.md");
    assert_note("session-master SKILL.md", &t, OUTSIDE, &[]);
}

#[test]
fn gate_rs_module_doc_mentions_outside_repo() {
    let d = module_doc("crates/session-master/src/gate.rs");
    assert_note("gate.rs module doc", &d, OUTSIDE, &[]);
}

#[test]
fn relay_rs_module_doc_mentions_outside_repo() {
    let d = module_doc("crates/session-master/src/relay.rs");
    assert_note("relay.rs module doc", &d, OUTSIDE, &[]);
}

#[test]
fn fde_skill_cd_tmp_mentions_sendmessage_outside_repo() {
    let t = read("crates/fde/skills/fde/SKILL.md");
    assert_note(
        "fde SKILL.md cd /tmp",
        &t,
        &["cd /tmp"],
        &[&["SendMessage"], &["Deny", "拒否"]],
    );
}

#[test]
fn fde_readme_cd_tmp_mentions_sendmessage_outside_repo() {
    let t = read("crates/fde/README.ja.md");
    assert_note(
        "fde README.ja.md cd /tmp",
        &t,
        &["cd /tmp"],
        &[&["SendMessage"], &["Deny", "拒否"]],
    );
}

fn ver(s: &str) -> (u64, u64, u64) {
    let p: Vec<u64> = s.split('.').map(|x| x.parse().unwrap()).collect();
    (p[0], p[1], p[2])
}

fn cargo_version(rel: &str) -> String {
    read(rel)
        .lines()
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("version = \"")
                .and_then(|r| r.strip_suffix('"'))
                .map(str::to_string)
        })
        .expect("Cargo version")
}

fn check_lockstep(name: &str, above: (u64, u64, u64)) {
    let c = cargo_version(&format!("crates/{name}/Cargo.toml"));
    let p: serde_json::Value =
        serde_json::from_str(&read(&format!("crates/{name}/.claude-plugin/plugin.json"))).unwrap();
    let p = p["version"].as_str().unwrap().to_string();
    let m: serde_json::Value = serde_json::from_str(&read(".claude-plugin/marketplace.json")).unwrap();
    let m = m["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("marketplace entry {name}"))["version"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        c == p && p == m,
        "{name}: versions differ: Cargo.toml={c} plugin.json={p} marketplace.json={m}"
    );
    assert!(
        ver(&c) > above,
        "{name}: version {c} is not greater than {above:?}"
    );
}

#[test]
fn session_master_version_bumped_in_lockstep() {
    check_lockstep("session-master", (0, 1, 44));
}

#[test]
fn fde_version_bumped_in_lockstep() {
    check_lockstep("fde", (0, 1, 339));
}

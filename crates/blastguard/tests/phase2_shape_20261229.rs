//! Phase-2 target shape of docs/specs/blastguard-cmdstyle.md (R1-R6).
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_json(rel: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(root().join(rel)).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn commands_of(entries: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    for e in entries.as_array().unwrap() {
        for h in e["hooks"].as_array().unwrap() {
            out.push(h["command"].as_str().unwrap().to_string());
        }
    }
    out
}

#[test]
fn pre_tool_use_is_bash_only_and_blocks_on_failure() {
    let v = read_json("crates/blastguard/hooks/hooks.json");
    let pre = v["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(pre.len(), 1, "exactly one PreToolUse entry");
    assert_eq!(pre[0]["matcher"].as_str(), Some("Bash"));
    let hooks = pre[0]["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 1);
    assert_eq!(
        hooks[0]["command"].as_str(),
        Some("${CLAUDE_PLUGIN_ROOT}/bin/blastguard")
    );
    assert_eq!(hooks[0]["onFailure"].as_str(), Some("block"));
}

#[test]
fn session_and_subagent_start_hooks_present() {
    let v = read_json("crates/blastguard/hooks/hooks.json");
    let ss = commands_of(&v["hooks"]["SessionStart"]);
    assert!(
        ss.iter().any(|c| c.ends_with("blastguard session-start")),
        "SessionStart commands: {ss:?}"
    );
    let sa = commands_of(&v["hooks"]["SubagentStart"]);
    assert!(
        sa.iter().any(|c| c.ends_with("blastguard subagent-start")),
        "SubagentStart commands: {sa:?}"
    );
}

#[test]
fn no_other_hook_events() {
    let v = read_json("crates/blastguard/hooks/hooks.json");
    let mut keys: Vec<String> = v["hooks"].as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(keys, vec!["PreToolUse", "SessionStart", "SubagentStart"]);
}

#[test]
fn cmdstyle_crate_dir_is_gone() {
    assert!(
        !root().join("crates/cmdstyle").exists(),
        "crates/cmdstyle must be removed (R6)"
    );
}

#[test]
fn marketplace_has_no_cmdstyle_and_blastguard_versions_agree() {
    let m = read_json(".claude-plugin/marketplace.json");
    let plugins = m["plugins"].as_array().unwrap();
    assert!(plugins
        .iter()
        .all(|p| p["name"].as_str() != Some("cmdstyle")));
    let entry = plugins
        .iter()
        .find(|p| p["name"].as_str() == Some("blastguard"))
        .unwrap();
    let mv = entry["version"].as_str().unwrap().to_string();
    let pj = read_json("crates/blastguard/.claude-plugin/plugin.json");
    assert_eq!(pj["version"].as_str().unwrap(), mv);
    let cargo = std::fs::read_to_string(root().join("crates/blastguard/Cargo.toml")).unwrap();
    let doc: toml::Value = toml::from_str(&cargo).unwrap();
    assert_eq!(doc["package"]["version"].as_str().unwrap(), mv);
}

#[test]
fn main_rs_has_no_blanket_dead_code_allow() {
    let src = std::fs::read_to_string(root().join("crates/blastguard/src/main.rs")).unwrap();
    assert!(!src.contains("#![allow(dead_code)]"));
}

fn guidance_stdout(arg: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .arg(arg)
        .output()
        .unwrap();
    assert!(out.status.success(), "{arg} exit: {:?}", out.status);
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn session_start_prints_cmdstyle_guidance() {
    assert!(guidance_stdout("session-start").contains("cmdstyle"));
}

#[test]
fn subagent_start_prints_cmdstyle_guidance() {
    assert!(guidance_stdout("subagent-start").contains("cmdstyle"));
}

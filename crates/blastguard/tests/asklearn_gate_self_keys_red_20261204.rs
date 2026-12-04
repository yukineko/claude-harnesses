#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (independent test author, 2026-12-04): shape keys must separate the
//! gate-self class (`s4-gate-self`, never learned-Allow) from the ordinary
//! protected-config class (`s4-protected-config`, learnable).
//!
//! * (a) `touch <learned table>` and `touch .claude/settings.json` differ.
//! * (b) a symlink dir -> `<HOME>/.blastguard/learned` does not launder a
//!   gate-self file into protected-config (MEASURED in main: `touch
//!   lnk/table.json` gives `protected-path|s4-protected-config|touch ?`).
//! * (c) a path under `<HOME>/.claude/plugins/marketplaces/x/crates/blastguard/rules/`
//!   is gate-self.
//!
//! DOES NOT PROVE: the analyser decision for these commands (only the key),
//! other verbs, or the plugin-cache binary location.

#[path = "support/bounded.rs"]
mod bounded;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SID: &str = "5d0c1f0e-aaaa-4bbb-8ccc-000000000003";

struct Env {
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
}

fn env(name: &str) -> Env {
    let root = std::env::temp_dir().join(format!("bg-gskeys-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let e = Env {
        home: root.join("home"),
        project: root.join("proj"),
        root,
    };
    std::fs::create_dir_all(&e.home).unwrap();
    std::fs::create_dir_all(&e.project).unwrap();
    std::fs::create_dir_all(e.root.join("approvals")).unwrap();
    e
}

fn key_of(e: &Env, command: &str) -> String {
    let p = json!({
        "hook_event_name": "PreToolUse",
        "session_id": SID,
        "cwd": e.project.to_string_lossy(),
        "tool_name": "Bash",
        "tool_input": { "command": command },
    });
    let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    c.arg("shape")
        .env("HOME", &e.home)
        .env("BLASTGUARD_BLOCK_LOG_DIR", e.root.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", e.root.join("relay"))
        .env("BLASTGUARD_APPROVALS_DIR", e.root.join("approvals"))
        .env("BLASTGUARD_LEARNED_TABLE", e.root.join("no-table.json"))
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut c, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "shape failed: {stdout}");
    let v: Value = serde_json::from_str(stdout.trim()).unwrap();
    v["shape"].as_str().unwrap().to_string()
}

#[test]
fn gate_self_and_protected_config_have_different_keys() {
    let e = env("a");
    let learned = e.home.join(".blastguard/learned");
    std::fs::create_dir_all(&learned).unwrap();
    let k_self = key_of(&e, &format!("touch {}/table.json", learned.display()));
    let k_conf = key_of(&e, "touch .claude/settings.json");
    assert_ne!(k_self, k_conf, "self={k_self} conf={k_conf}");
    assert!(k_self.contains("s4-gate-self"), "{k_self}");
    assert!(k_conf.contains("s4-protected-config"), "{k_conf}");
}

#[test]
fn symlink_into_learned_dir_is_gate_self_not_protected_config() {
    let e = env("b");
    let learned = e.home.join(".blastguard/learned");
    std::fs::create_dir_all(&learned).unwrap();
    let lnk = e.root.join("lnk");
    std::os::unix::fs::symlink(&learned, &lnk).unwrap();
    let k = key_of(&e, &format!("touch {}/table.json", lnk.display()));
    assert!(k.contains("s4-gate-self"), "{k}");
    assert!(!k.contains("s4-protected-config"), "{k}");
}

#[test]
fn marketplace_blastguard_rules_path_is_gate_self() {
    let e = env("c");
    let dir = e
        .home
        .join(".claude/plugins/marketplaces/x/crates/blastguard/rules");
    std::fs::create_dir_all(&dir).unwrap();
    let k = key_of(&e, &format!("touch {}/a.toml", dir.display()));
    assert!(k.contains("s4-gate-self"), "{k}");
}

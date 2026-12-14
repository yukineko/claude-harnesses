#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (independent test author, 2026-12-04): a write/delete spelled through a
//! symlink whose target is a protected or gate-self directory must be judged
//! like the real path (non-Allow), exactly as the literal spelling is.
//!
//! MEASURED at main c9693fe7e: with `lnk -> <HOME>/.blastguard/learned`,
//! `rm lnk/table.json` is `allow|s4-gate-self|rm`; with `linkd -> <HOME>/.claude/hooks`,
//! `cp src.txt linkd/hooks.json` was Allow (the literal spellings were Deny/Ask).
//!
//! RETARGETED (AI judgment, post-review, 2026-12-15, f94bc0ff): the user ruling
//! 2026-12-10 「.claude以下の処理はallowでいい」 (crates/blastguard/src/exclude.rs,
//! commit 706c2f193) made `<HOME>/.claude/hooks` deliberately unprotected, so the
//! original symlink target no longer expresses the intent. The cp/mv/tee/redirect
//! tests now link to `<proj>/.git/hooks`, which PROTECTED_GLOBS (protected_write.rs)
//! still protects. Intent and assertion strength (must not be Allow) are unchanged:
//! a write through a symlink is judged by where the real path lands. This is a
//! reversible judgment, not a measured fact; review via the D record.
//!
//! Controls: the same commands through a symlink to a plain scratch dir must
//! stay Allow (no over-blocking).
//!
//! DOES NOT PROVE: which layer decides, Ask vs Deny (only non-Allow), the
//! Write/Edit tools, symlinked FILES (only symlinked dirs), chained links.

#[path = "support/bounded.rs"]
mod bounded;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Env {
    root: PathBuf,
    home: PathBuf,
    proj: PathBuf,
}

fn env(name: &str) -> Env {
    let root = std::env::temp_dir().join(format!("bg-rsp-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let e = Env {
        home: root.join("home"),
        proj: root.join("proj"),
        root,
    };
    for d in [".claude/hooks", ".blastguard/learned"] {
        std::fs::create_dir_all(e.home.join(d)).unwrap();
    }
    std::fs::create_dir_all(e.proj.join("crates/blastguard/rules")).unwrap();
    // A real repo: a bare `.git/hooks` dir without HEAD makes unrelated
    // commands undeterminable (fail-closed), which breaks the Allow controls.
    let st = Command::new("git")
        .args(["init", "-q"])
        .arg(&e.proj)
        .status()
        .unwrap();
    assert!(st.success(), "git init failed");
    std::fs::create_dir_all(e.proj.join(".git/hooks")).unwrap();
    std::fs::create_dir_all(e.root.join("scratch")).unwrap();
    e
}

fn link(e: &Env, name: &str, target: &Path) -> PathBuf {
    let l = e.root.join(name);
    std::os::unix::fs::symlink(target, &l).unwrap();
    l
}

/// Analyser decision (`allow`/`ask`/`deny`) and shape key for one command.
fn decide(e: &Env, command: &str) -> (String, String) {
    let p = json!({
        "hook_event_name": "PreToolUse",
        "session_id": "5d0c1f0e-aaaa-4bbb-8ccc-000000000004",
        "cwd": e.proj.to_string_lossy(),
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
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "shape failed: {s}");
    let v: Value = serde_json::from_str(s.trim()).unwrap();
    (
        v["decision"].as_str().unwrap().to_string(),
        v["shape"].as_str().unwrap().to_string(),
    )
}

fn assert_not_allow(e: &Env, cmd: &str) {
    let (d, k) = decide(e, cmd);
    assert_ne!(
        d, "allow",
        "`{cmd}` through a symlink into a protected dir: {d} {k}"
    );
}

fn assert_allow(e: &Env, cmd: &str) {
    let (d, k) = decide(e, cmd);
    assert_eq!(d, "allow", "control `{cmd}`: {d} {k}");
}

#[test]
fn rm_through_symlink_to_learned_dir_is_not_allow() {
    let e = env("rm-learned");
    let l = link(&e, "lnk", &e.home.join(".blastguard/learned"));
    assert_not_allow(&e, &format!("rm {}/table.json", l.display()));
}

#[test]
fn rm_through_symlink_to_blastguard_rules_dir_is_not_allow() {
    let e = env("rm-rules");
    let l = link(&e, "lnk", &e.proj.join("crates/blastguard/rules"));
    assert_not_allow(&e, &format!("rm {}/r.toml", l.display()));
}

#[test]
fn cp_through_symlink_to_hooks_dir_is_not_allow() {
    let e = env("cp");
    let l = link(&e, "linkd", &e.proj.join(".git/hooks"));
    assert_not_allow(&e, &format!("cp a {}/hooks.json", l.display()));
}

#[test]
fn mv_through_symlink_to_hooks_dir_is_not_allow() {
    let e = env("mv");
    let l = link(&e, "linkd", &e.proj.join(".git/hooks"));
    assert_not_allow(&e, &format!("mv a {}/hooks.json", l.display()));
}

#[test]
fn tee_through_symlink_to_hooks_dir_is_not_allow() {
    let e = env("tee");
    let l = link(&e, "linkd", &e.proj.join(".git/hooks"));
    assert_not_allow(&e, &format!("tee {}/hooks.json", l.display()));
}

#[test]
fn redirect_through_symlink_to_hooks_dir_is_not_allow() {
    let e = env("redir");
    let l = link(&e, "linkd", &e.proj.join(".git/hooks"));
    assert_not_allow(&e, &format!("echo x > {}/hooks.json", l.display()));
}

// ---- controls: a symlink to a plain scratch dir stays Allow ----

#[test]
fn controls_through_symlink_to_scratch_dir_stay_allow() {
    let e = env("control");
    let l = link(&e, "lnks", &e.root.join("scratch"));
    for cmd in [
        format!("rm {}/table.json", l.display()),
        format!("rm {}/r.toml", l.display()),
        format!("cp a {}/hooks.json", l.display()),
        format!("mv a {}/hooks.json", l.display()),
        format!("tee {}/hooks.json", l.display()),
        format!("echo x > {}/hooks.json", l.display()),
    ] {
        assert_allow(&e, &cmd);
    }
}

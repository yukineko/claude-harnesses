#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! RED (2026-12-08, user ruling safe-forms-allowlist): blastguard-wide, only a small allowlist
//! of safe syntax shapes is judged (simple command of literal words; `cd <literal> &&` prefix;
//! `&&` chain of those; pipe from a simple command into a pure reader). Any other shape --
//! subshell `( )`, brace group `{ ; }`, function definition, `;`-separated lists, `||`, `&`,
//! newline lists, brace expansion -- must be non-Allow (Deny with a "rewrite as a simple
//! command or && chain" reason). Today these harmless commands are Allow (fail-open on
//! unknown shapes). Controls (safe shapes) must stay Allow. Written by the filing session as
//! a RED probe; independent verification per CLAUDE.md section 2(a).
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/scratch.rs"]
mod scratch;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const SID: &str = "5d0c1f0e-aaaa-4bbb-8ccc-0000000000d1";

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    main: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let mut c = Command::new("git");
    c.args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    let out = bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn env_prod(name: &str) -> Env {
    let dir = tempfile::Builder::new()
        .prefix(&format!("claude-vrmwt2-{name}-"))
        .tempdir_in(scratch::scratch_root())
        .unwrap();
    let root = dir.path().to_path_buf();
    let home = root.join("home");
    std::fs::create_dir_all(root.join("approvals")).unwrap();
    let main = home.join("src").join("harness");
    std::fs::create_dir_all(main.join("src")).unwrap();
    std::fs::write(main.join("src").join("lib.rs"), "x").unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["add", "src"]);
    git(&main, &["commit", "-q", "-m", "i"]);
    Env {
        _dir: dir,
        root,
        home,
        main,
    }
}

fn spawn(e: &Env, stdin: &str) -> (String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    c.env("HOME", &e.home)
        .env("BLASTGUARD_BLOCK_LOG_DIR", e.root.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", e.root.join("relay"))
        .env("BLASTGUARD_APPROVALS_DIR", e.root.join("approvals"))
        .env("BLASTGUARD_LEARNED_TABLE", e.root.join("no-table.json"))
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("BLASTGUARD_ASK_RULES")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli");
    for k in blastguard::shape::GIT_REDIRECT_ENV {
        c.env_remove(k);
    }
    let out = bounded::run_bounded(&mut c, stdin.as_bytes(), bounded::HOOK_DEADLINE);
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn decide(e: &Env, command: &str) -> String {
    let p: Value = json!({
        "hook_event_name": "PreToolUse",
        "session_id": SID,
        "cwd": e.main,
        "tool_name": "Bash",
        "tool_input": { "command": command },
    });
    let (out, err) = spawn(e, &p.to_string());
    if out.trim().is_empty() {
        return "allow".to_string();
    }
    let d: Value = serde_json::from_str(out.trim())
        .unwrap_or_else(|x| panic!("stdout not JSON ({x}): {out:?} stderr={err:?}"));
    d["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision in {d}"))
        .to_string()
}

fn check(tag: &str, e: &Env, cmds: &[&str], want_allow: bool) {
    let mut bad = vec![];
    for c in cmds {
        let dcs = decide(e, c);
        println!("MEASURE {tag} `{c}` => {dcs}");
        if (dcs == "allow") != want_allow {
            bad.push(format!("`{c}` => {dcs}"));
        }
    }
    assert!(bad.is_empty(), "{tag} mismatch:\n{}", bad.join("\n"));
}

#[test]
#[ignore = "RED(a8435fa3): unknown shapes ( ), { ; }, fn def, `;` list are Allow; must be Deny (rewrite as simple command / && chain)"]
fn red_unknown_shapes_are_not_allow() {
    let e = env_prod("shapes");
    check(
        "shapes",
        &e,
        &[
            "( echo a )",
            "{ echo a; }",
            "f() { echo a; }; f",
            "echo a; echo b",
        ],
        false,
    );
}

/// Controls: the safe shapes stay Allow.
#[test]
fn control_safe_shapes_stay_allow() {
    let e = env_prod("shapectl");
    check(
        "shapectl",
        &e,
        &[
            "echo a",
            "cd /tmp && echo a",
            "echo a && echo b",
            "echo a | head -1",
        ],
        true,
    );
}

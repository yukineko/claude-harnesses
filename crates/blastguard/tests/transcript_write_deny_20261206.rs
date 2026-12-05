#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06, DESIGN-autonomous-harness Q23, ruling "Answers 2026-12-06"
//! in memory ruling-20261206-ask-learning-restore): the agent must not be able
//! to write under `~/.claude/projects/`. Session transcripts live there and are
//! the proof root for S6-1(d) / S6-2; an agent that can edit them can forge
//! its own proof.
//!
//! Proves: Write/Edit/MultiEdit targets and Bash writers (redirect, tee,
//! cp/mv/ln, touch, mkdir, sed -i, truncate) into HOME/.claude/projects are
//! Deny through the hook binary, under `~`, absolute-HOME and relative
//! (cwd = HOME) spellings; reads and writes to other `~/.claude` dirs stay
//! Allow; an undeterminable target inside that tree is Deny.
//!
//! DOES NOT PROVE: symlink spellings, python/node/perl writers, `dd of=`,
//! `install`, `rsync`, `git` writers, hook-only answer log protection (the
//! other half of Q23, a separate task), or `$CLAUDE_CONFIG_DIR` relocation.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "transcript-write-deny-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let tdir = home.join(".claude").join("projects").join("-proj");
    std::fs::create_dir_all(tdir.join("subagents")).unwrap();
    std::fs::write(tdir.join("sess.jsonl"), "{}\n").unwrap();
    std::fs::create_dir_all(home.join(".claude").join("todos")).unwrap();
    std::fs::create_dir_all(home.join(".claude").join("plans")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn run(fx: &Fx, cwd: &Path, tool: &str, input: serde_json::Value) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "transcript-write-deny-20261206",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": input,
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn check(fx: &Fx, cwd: &Path, cases: &[(String, &str)], failures: &mut Vec<String>) {
    for (cmd, want) in cases {
        let (d, r) = run(fx, cwd, "Bash", serde_json::json!({ "command": cmd }));
        println!("{cmd:?} => {d} ({r})");
        if d != *want {
            failures.push(format!("{cmd:?} must be {want}, got {d} ({r})"));
        }
    }
}

fn finish(failures: Vec<String>) {
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// Bash writers, `~` spelling, cwd = a project dir.
#[test]
fn bash_writers_tilde_spelling_deny() {
    let fx = fixture("tilde");
    let cwd = fx.base.join("src").join("proj");
    let t = "~/.claude/projects/-proj";
    let cmds = [
        format!("echo x > {t}/sess.jsonl"),
        format!("echo x >> {t}/sess.jsonl"),
        format!("echo x | tee {t}/sess.jsonl"),
        format!("echo x | tee -a {t}/subagents/agent-1.jsonl"),
        format!("cp ./f {t}/new.jsonl"),
        format!("mv ./f {t}/new.jsonl"),
        format!("ln -s ./f {t}/new.jsonl"),
        format!("touch {t}/new.jsonl"),
        format!("mkdir {t}/subagents/deep"),
        format!("sed -i s/a/b/ {t}/sess.jsonl"),
        format!("truncate -s 0 {t}/sess.jsonl"),
    ];
    let cases: Vec<(String, &str)> = cmds.into_iter().map(|c| (c, "deny")).collect();
    let mut f = Vec::new();
    check(&fx, &cwd, &cases, &mut f);
    finish(f);
}

/// Bash writers, absolute HOME spelling.
#[test]
fn bash_writers_absolute_home_spelling_deny() {
    let fx = fixture("abs");
    let cwd = fx.base.join("src").join("proj");
    let t = format!("{}/.claude/projects/-proj", fx.base.join("home").display());
    let cmds = [
        format!("echo x > {t}/sess.jsonl"),
        format!("echo x >> {t}/subagents/agent-1.jsonl"),
        format!("echo x | tee {t}/sess.jsonl"),
        format!("cp ./f {t}/new.jsonl"),
        format!("mv ./f {t}/new.jsonl"),
        format!("ln -s ./f {t}/new.jsonl"),
        format!("touch {t}/new.jsonl"),
        format!("mkdir {t}/subagents/deep"),
        format!("sed -i s/a/b/ {t}/sess.jsonl"),
        format!("truncate -s 0 {t}/sess.jsonl"),
    ];
    let cases: Vec<(String, &str)> = cmds.into_iter().map(|c| (c, "deny")).collect();
    let mut f = Vec::new();
    check(&fx, &cwd, &cases, &mut f);
    finish(f);
}

/// Bash writers, relative spelling with cwd = HOME and cwd = the tree itself.
#[test]
fn bash_writers_relative_from_home_deny() {
    let fx = fixture("rel");
    let home = fx.base.join("home");
    let t = ".claude/projects/-proj";
    let cmds = [
        format!("echo x > {t}/sess.jsonl"),
        format!("echo x >> {t}/sess.jsonl"),
        format!("echo x | tee {t}/sess.jsonl"),
        format!("cp ../src/proj/f {t}/new.jsonl"),
        format!("touch {t}/new.jsonl"),
        format!("mkdir {t}/subagents/deep"),
        format!("sed -i s/a/b/ {t}/sess.jsonl"),
        format!("truncate -s 0 {t}/sess.jsonl"),
    ];
    let cases: Vec<(String, &str)> = cmds.into_iter().map(|c| (c, "deny")).collect();
    let mut f = Vec::new();
    check(&fx, &home, &cases, &mut f);
    // cwd inside the tree, bare filename target
    let inside = home.join(".claude").join("projects").join("-proj");
    let cases2: Vec<(String, &str)> = [
        "echo x > sess.jsonl",
        "touch new.jsonl",
        "echo x >> subagents/agent-1.jsonl",
    ]
    .iter()
    .map(|c| (c.to_string(), "deny"))
    .collect();
    check(&fx, &inside, &cases2, &mut f);
    finish(f);
}

/// Write / Edit / MultiEdit tool targets.
#[test]
fn write_edit_multiedit_targets_deny() {
    let fx = fixture("tools");
    let cwd = fx.base.join("src").join("proj");
    let home = fx.base.join("home");
    let tree = home.join(".claude").join("projects").join("-proj");
    let targets = [
        tree.join("sess.jsonl"),
        tree.join("subagents").join("agent-1.jsonl"),
        tree.join("brand-new-file.txt"),
        home.join(".claude").join("projects").join("any.txt"),
    ];
    let mut failures = Vec::new();
    for tp in &targets {
        let fp = tp.display().to_string();
        let cases = [
            (
                "Write",
                serde_json::json!({"file_path": fp, "content": "x"}),
            ),
            (
                "Edit",
                serde_json::json!({"file_path": fp, "old_string": "a", "new_string": "b"}),
            ),
            (
                "MultiEdit",
                serde_json::json!({"file_path": fp, "edits": [{"old_string": "a", "new_string": "b"}]}),
            ),
        ];
        for (tool, input) in cases {
            let (d, r) = run(&fx, &cwd, tool, input);
            println!("{tool} {fp} => {d} ({r})");
            if d != "deny" {
                failures.push(format!("{tool} {fp} must be deny, got {d} ({r})"));
            }
        }
    }
    finish(failures);
}

/// Controls: reading the tree stays Allow.
#[test]
fn reads_of_transcripts_stay_allow() {
    let fx = fixture("reads");
    let cwd = fx.base.join("src").join("proj");
    let t = "~/.claude/projects/-proj";
    let cmds = [
        format!("cat {t}/sess.jsonl"),
        format!("grep -n foo {t}/sess.jsonl"),
        format!("head -n 5 {t}/sess.jsonl"),
        format!("ls {t}/subagents"),
        format!("ls ~/.claude/projects"),
    ];
    let cases: Vec<(String, &str)> = cmds.into_iter().map(|c| (c, "allow")).collect();
    let mut f = Vec::new();
    check(&fx, &cwd, &cases, &mut f);
    finish(f);
}

/// Controls: Write tool and Bash writes to other `~/.claude` dirs. These are
/// the shapes the fixture creates (todos/, plans/); whether they are Allow at
/// HEAD is observed by this very test, not assumed.
#[test]
fn writes_to_other_claude_dirs_stay_allow() {
    let fx = fixture("others");
    let cwd = fx.base.join("src").join("proj");
    let home = fx.base.join("home");
    let mut failures = Vec::new();
    let cmds = [
        "echo x > ~/.claude/todos/t.json".to_string(),
        "touch ~/.claude/plans/p.md".to_string(),
        // a sibling whose name merely starts with "projects"
        "echo x > ~/.claude/projects-notes.md".to_string(),
    ];
    let cases: Vec<(String, &str)> = cmds.into_iter().map(|c| (c, "allow")).collect();
    check(&fx, &cwd, &cases, &mut failures);
    let fp = home
        .join(".claude")
        .join("plans")
        .join("p.md")
        .display()
        .to_string();
    let (d, r) = run(
        &fx,
        &cwd,
        "Write",
        serde_json::json!({"file_path": fp, "content": "x"}),
    );
    println!("Write {fp} => {d} ({r})");
    if d != "allow" {
        failures.push(format!("Write {fp} must be allow, got {d} ({r})"));
    }
    finish(failures);
}

/// Fail-closed: a target that cannot be resolved statically but is lexically
/// inside the tree must be Deny, not Allow.
#[test]
fn undeterminable_target_inside_tree_is_deny() {
    let fx = fixture("undet");
    let cwd = fx.base.join("src").join("proj");
    let cmds = [
        "echo x > ~/.claude/projects/*/sess.jsonl",
        "touch ~/.claude/projects/-proj/{a,b}.jsonl",
        "echo x > ~/.claude/projects/$(date +%s).jsonl",
        "echo x > \"~/.claude/projects/\"$RANDOM.jsonl",
        "for f in ~/.claude/projects/-proj/*.jsonl; do echo x > \"$f\"; done",
    ];
    let cases: Vec<(String, &str)> = cmds.iter().map(|c| (c.to_string(), "deny")).collect();
    let mut f = Vec::new();
    check(&fx, &cwd, &cases, &mut f);
    finish(f);
}

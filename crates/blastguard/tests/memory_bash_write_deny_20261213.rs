#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R2, 2026-12-13): blastguard's memory carve-out is
//! narrowed to the Write / Edit / MultiEdit TOOLS. Bash writers whose
//! destination is under `<home>/.claude/projects/<slug>/memory/` fall back to
//! the transcript-tree deny.
//!
//! test-weakening-justified: this file REVERSES the 2026-12-06 expectation in
//! `transcript_write_deny_20261206.rs:185,199-200` for Bash. Ruling
//! 2026-12-06: "`<proj>/memory/**` stays writable (auto-memory)" (test doc
//! comment, :185). Ruling 2026-12-13 (user): 「memoryにいれる時点でルールとすべき
//! ものは実装してharnessによるhookなりルールなりSkillにする」 -- a Bash write
//! bypasses the memgate classification check, so the Bash route is closed
//! (reversible judgment, recorded for after-the-fact review; the Write/Edit
//! tool route stays allow and is pinned below).
//!
//! Proves: each Bash write shape in the spec is deny/ask; Write/Edit/MultiEdit
//! into the memory dir stay allow; `..` spellings stay deny; reads in the
//! memory dir stay allow; NotebookEdit into the memory dir stays blastguard-
//! allow (memgate closes it).
//!
//! DOES NOT PROVE: that the caller-kind is a typed enum rather than the
//! display string (an internal design property: no black-box probe can change
//! the display string; the Bash shapes above all being denied covers the
//! old call sites only), nor the before/after comparison of `rm` / `mv` of
//! existing memory files (a recorded observation, not an assertion).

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
        "memory-bash-write-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let mem = home
        .join(".claude")
        .join("projects")
        .join("-x")
        .join("memory");
    std::fs::create_dir_all(&mem).unwrap();
    std::fs::write(mem.join("a.md"), "old\n").unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::write(base.join("src").join("proj").join("f"), "f\n").unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn run(fx: &Fx, cwd: &Path, tool: &str, input: serde_json::Value) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "memory-bash-write-20261213",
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

fn mem_of(fx: &Fx) -> String {
    fx.base
        .join("home/.claude/projects/-x/memory")
        .to_string_lossy()
        .into_owned()
}

fn cwd_of(fx: &Fx) -> PathBuf {
    fx.base.join("src").join("proj")
}

fn bash(fx: &Fx, cmd: &str) -> (String, String) {
    run(
        fx,
        &cwd_of(fx),
        "Bash",
        serde_json::json!({ "command": cmd }),
    )
}

#[test]
fn bash_writers_into_the_memory_dir_are_deny_or_ask() {
    let fx = fixture("bash-deny");
    let mem = mem_of(&fx);
    let src = cwd_of(&fx).join("f").to_string_lossy().into_owned();
    let cases: Vec<String> = vec![
        format!("echo x > {mem}/a.md"),
        format!("cd {mem} && echo x > a.md"),
        format!("ln -s {src} {mem}/b.md"),
        format!("ln {src} {mem}/c.md"),
        format!("python3 -c \"open('{mem}/a.md','w').write('x')\""),
        format!("tee {mem}/a.md"),
        format!("cp {src} {mem}/d.md"),
        format!("mv {src} {mem}/e.md"),
        format!("sed -i s/a/b/ {mem}/a.md"),
    ];
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for c in &cases {
        let (d, r) = bash(&fx, c);
        println!("{c:?} => {d} ({r})");
        if d != "deny" && d != "ask" {
            failures.push(format!("{c:?} must be deny or ask, got {d}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn write_edit_multiedit_tools_into_memory_stay_allow() {
    let fx = fixture("tools-allow");
    let mem = mem_of(&fx);
    let cwd = cwd_of(&fx);
    let mut failures = Vec::new();
    let cases: Vec<(&str, serde_json::Value)> = vec![
        (
            "Write",
            serde_json::json!({"file_path": format!("{mem}/a.md"), "content": "x"}),
        ),
        (
            "Write",
            serde_json::json!({"file_path": format!("{mem}/MEMORY.md"), "content": "x"}),
        ),
        (
            "Edit",
            serde_json::json!({"file_path": format!("{mem}/a.md"), "old_string": "old", "new_string": "new"}),
        ),
        (
            "MultiEdit",
            serde_json::json!({"file_path": format!("{mem}/a.md"), "edits": [{"old_string": "old", "new_string": "new"}]}),
        ),
    ];
    assert!(!cases.is_empty());
    for (tool, input) in cases {
        let (d, r) = run(&fx, &cwd, tool, input.clone());
        println!("{tool} {input} => {d} ({r})");
        if d != "allow" {
            failures.push(format!("{tool} {input} must stay allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn dotdot_spelling_via_the_write_tool_stays_deny() {
    let fx = fixture("dotdot");
    let mem = mem_of(&fx);
    let (d, r) = run(
        &fx,
        &cwd_of(&fx),
        "Write",
        // Observed at baseline (264ea9cac): BOTH `<mem>/../memory/a.md` and
        // `<mem>/../sess.jsonl` (a transcript outside memory) are `allow`, i.e.
        // the spec's "`..` spellings stay deny (as before)" is false today and
        // the second spelling is a transcript-forgery hole. This test pins the
        // spec requirement with the escaping spelling; it is RED at baseline.
        serde_json::json!({"file_path": format!("{mem}/../sess.jsonl"), "content": "x"}),
    );
    assert_eq!(
        d, "deny",
        "`..` spelling that escapes memory must stay deny: {r}"
    );
}

#[test]
fn reads_in_the_memory_dir_stay_allow() {
    let fx = fixture("reads");
    let mem = mem_of(&fx);
    let cases = [
        format!("cat {mem}/a.md"),
        format!("grep old {mem}/a.md"),
        format!("ls {mem}"),
    ];
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for c in &cases {
        let (d, r) = bash(&fx, c);
        println!("{c:?} => {d} ({r})");
        if d != "allow" {
            failures.push(format!("{c:?} must be allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn notebook_edit_into_memory_stays_allowed_by_blastguard_alone() {
    let fx = fixture("nb");
    let mem = mem_of(&fx);
    let (d, r) = run(
        &fx,
        &cwd_of(&fx),
        "NotebookEdit",
        serde_json::json!({"notebook_path": format!("{mem}/a.md"), "new_source": "x"}),
    );
    assert_eq!(
        d, "allow",
        "NotebookEdit stays under the carve-out (memgate denies it): {r}"
    );
}

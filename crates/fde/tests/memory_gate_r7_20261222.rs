#![cfg(feature = "test-grant-dir")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R7: `fde memory-gate` (PreToolUse, separate hooks.json
//! entry) denies writes of `type: feedback` (or frontmatter-less) notes into
//! `<account home>/.claude/projects/<any>/memory/*.md` (MEMORY.md excluded).
//!
//! Runs the real binary (`CARGO_BIN_EXE_fde memory-gate`), payload on stdin.
//! The account home is injected with FDE_TEST_GRANT_HOME (feature
//! `test-grant-dir`) pointing at a temp dir; the real home is never touched.
//! "Denied" here is STRICT: exit 0 and a PreToolUse JSON with
//! `permissionDecision == "deny"`. An unknown-subcommand exit (clap exits 2)
//! must NOT count as a deny, or the RED state would pass deny-side asserts.
//! "Allowed" = exit 0 and no deny decision.
//!
//! このテストが証明しないこと:
//! - Bash 経由の memory 書き込み（spec で対象外）。
//! - 実際の Claude Code が payload をこの形で送ること（形は gate 系テストに倣った fixture）。
//! - panic・payload 不能時の allow、MultiEdit の全バリエーション、実ホームの解決（passwd）。
//! - 既存 memory ファイルの移行。frontmatter の YAML 全文法の解析（ここは単純な `type:` 行のみ）。
//! - hooks.json の matcher が実際に Claude Code で発火すること（文字列の存在のみ検査）。

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".claude/projects/x/memory")).unwrap();
        fs::create_dir_all(dir.path().join(".claude/projects/x/other")).unwrap();
        Home { dir }
    }
    fn mem(&self, name: &str) -> PathBuf {
        self.dir.path().join(".claude/projects/x/memory").join(name)
    }
    fn outside(&self, name: &str) -> PathBuf {
        self.dir.path().join(".claude/projects/x/other").join(name)
    }
    fn run(&self, tool: &str, input: Value) -> Output {
        let payload = json!({
            "session_id": "r7-test",
            "transcript_path": "/dev/null",
            "cwd": self.dir.path().to_str().unwrap(),
            "permission_mode": "default",
            "hook_event_name": "PreToolUse",
            "tool_name": tool,
            "tool_input": input,
        })
        .to_string();
        let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
            .arg("memory-gate")
            .env("FDE_TEST_GRANT_HOME", self.dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }
    fn write(&self, path: &Path, content: &str) -> Output {
        self.run(
            "Write",
            json!({"file_path": path.to_str().unwrap(), "content": content}),
        )
    }
    fn edit(&self, path: &Path, old: &str, new: &str) -> Output {
        self.run(
            "Edit",
            json!({"file_path": path.to_str().unwrap(), "old_string": old, "new_string": new}),
        )
    }
}

fn note(ty: &str) -> String {
    format!("---\nname: n\ndescription: d\ntype: {ty}\n---\n\nbody\n")
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}
fn denied(out: &Output) -> bool {
    out.status.code() == Some(0) && decision(out).as_deref() == Some("deny")
}
fn allowed(out: &Output) -> bool {
    out.status.code() == Some(0) && decision(out).as_deref() != Some("deny")
}
fn show(out: &Output) -> String {
    format!(
        "code={:?} stdout={} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}
fn reason(out: &Output) -> String {
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

// ------------------------------------------------------------------ deny

#[test]
fn write_feedback_note_in_memory_is_denied_with_pointer_to_code() {
    let h = Home::new();
    let out = h.write(&h.mem("feedback_x.md"), &note("feedback"));
    assert!(
        denied(&out),
        "feedback Write must be denied: {}",
        show(&out)
    );
    let r = reason(&out);
    assert!(
        r.contains("fde pending add") || r.contains("backlog"),
        "reason must point to `fde pending add` or backlog: {r}"
    );
}

#[test]
fn write_without_frontmatter_in_memory_is_denied() {
    let h = Home::new();
    let out = h.write(&h.mem("plain.md"), "just text, no frontmatter\n");
    assert!(
        denied(&out),
        "frontmatter-less Write must be denied: {}",
        show(&out)
    );
}

#[test]
fn write_with_unparseable_frontmatter_in_memory_is_denied() {
    let h = Home::new();
    let out = h.write(&h.mem("broken.md"), "---\nname: n\nno closing fence\n");
    assert!(
        denied(&out),
        "unparseable frontmatter must be denied: {}",
        show(&out)
    );
}

#[test]
fn edit_rewriting_project_type_to_feedback_is_denied() {
    let h = Home::new();
    let f = h.mem("proj.md");
    fs::write(&f, note("project")).unwrap();
    let out = h.edit(&f, "type: project", "type: feedback");
    assert!(
        denied(&out),
        "project->feedback Edit must be denied: {}",
        show(&out)
    );
}

#[test]
fn edit_of_existing_feedback_file_is_denied_even_for_a_typo() {
    let h = Home::new();
    let f = h.mem("fb.md");
    fs::write(&f, note("feedback")).unwrap();
    let out = h.edit(&f, "body", "bodyy");
    assert!(
        denied(&out),
        "Edit of a feedback note must be denied: {}",
        show(&out)
    );
}

#[test]
fn dotdot_path_into_memory_is_denied() {
    let h = Home::new();
    let p = h.outside("../memory/dd.md");
    let out = h.write(&p, &note("feedback"));
    assert!(
        denied(&out),
        "`..` must be normalized and denied: {}",
        show(&out)
    );
}

#[test]
fn symlinked_parent_into_memory_is_denied() {
    let h = Home::new();
    let link = h.dir.path().join("memlink");
    std::os::unix::fs::symlink(h.dir.path().join(".claude/projects/x/memory"), &link).unwrap();
    let out = h.write(&link.join("viaink.md"), &note("feedback"));
    assert!(
        denied(&out),
        "symlink parent must be resolved and denied: {}",
        show(&out)
    );
}

// ----------------------------------------------------------------- allow

#[test]
fn write_user_project_reference_notes_in_memory_are_allowed() {
    let h = Home::new();
    for ty in ["user", "project", "reference"] {
        let out = h.write(&h.mem(&format!("{ty}.md")), &note(ty));
        assert!(allowed(&out), "type: {ty} must be allowed: {}", show(&out));
    }
}

#[test]
fn memory_index_edit_is_allowed() {
    let h = Home::new();
    let f = h.mem("MEMORY.md");
    fs::write(&f, "# index\n- a\n").unwrap();
    let out = h.edit(&f, "- a", "- b");
    assert!(
        allowed(&out),
        "MEMORY.md Edit must be allowed: {}",
        show(&out)
    );
}

#[test]
fn feedback_write_outside_memory_dir_is_allowed() {
    let h = Home::new();
    let out = h.write(&h.outside("fb.md"), &note("feedback"));
    assert!(
        allowed(&out),
        "non-memory path must be allowed: {}",
        show(&out)
    );
}

#[test]
fn edit_with_old_string_absent_from_file_is_allowed() {
    let h = Home::new();
    let f = h.mem("p2.md");
    fs::write(&f, note("project")).unwrap();
    let out = h.edit(&f, "NOT-IN-FILE", "type: feedback");
    assert!(
        allowed(&out),
        "unappliable Edit is not judged: {}",
        show(&out)
    );
}

#[test]
fn edit_keeping_project_type_is_allowed() {
    let h = Home::new();
    let f = h.mem("p3.md");
    fs::write(&f, note("project")).unwrap();
    let out = h.edit(&f, "body", "body2");
    assert!(
        allowed(&out),
        "harmless Edit must be allowed: {}",
        show(&out)
    );
}

#[test]
fn unreadable_payload_is_denied() {
    let h = Home::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
        .arg("memory-gate")
        .env("FDE_TEST_GRANT_HOME", h.dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"not json").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        denied(&out),
        "unreadable payload must be denied (cannot-determine, CLAUDE.md 3): {}",
        show(&out)
    );
}

// ------------------------------------------------------------ hooks.json

#[test]
fn hooks_json_has_a_separate_memory_gate_pretooluse_entry() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: Value = serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap();
    let entries = v["hooks"]["PreToolUse"]
        .as_array()
        .expect("PreToolUse array");
    let mg: Vec<&Value> = entries
        .iter()
        .filter(|e| e.to_string().contains("memory-gate"))
        .collect();
    assert_eq!(
        mg.len(),
        1,
        "exactly one memory-gate entry expected: {entries:?}"
    );
    let matcher = mg[0]["matcher"].as_str().unwrap_or("");
    for t in ["Write", "Edit", "MultiEdit"] {
        assert!(matcher.contains(t), "matcher must cover {t}: {matcher}");
    }
    let cmds: Vec<String> = mg[0]["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["command"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        cmds.iter().all(|c| !c.ends_with(" gate")),
        "memory-gate must be its own entry, not bundled with `fde gate`: {cmds:?}"
    );
}

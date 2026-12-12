#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R8): fail-closed (CLAUDE.md s3). Every
//! undeterminable input is deny (or exit 2); only out-of-scope calls are
//! silent.
//!
//! Proves: malformed / mistyped / missing-field payloads for a Write are
//! blocked (deny or exit 2, never silent allow); Read and a repo-file Write
//! are silent; a Write with no `file_path` is denied; an unparseable
//! frontmatter is denied; the gate is wired through
//! `run_pretooluse_guarded` (source check only).
//!
//! DOES NOT PROVE: that a panic inside the gate body exits 2. The spec asks
//! for a panic-injection test but names no injection seam, so a black-box
//! test cannot trigger one; only the wiring is grep-checked. Also does not
//! prove behaviour when HOME is unresolvable (platform fallback).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn blocked(f: &Fx, stdin: &str, what: &str) {
    let v = f.run_payload(&f.repo, stdin, Some(&f.usage));
    assert!(v.is_block(), "{what}: want deny or exit 2, got {v:?}");
}

#[test]
fn malformed_payloads_for_a_write_are_blocked_not_silent() {
    let f = Fx::new("r8-bad");
    let mem = f.m("a.md");
    let cases: Vec<(&str, String)> = vec![
        ("empty stdin", String::new()),
        ("not json", "this is not json".to_string()),
        ("json but not an object", "[1,2,3]".to_string()),
        ("empty object", "{}".to_string()),
        (
            "tool_input not an object",
            r#"{"tool_name":"Write","tool_input":"str"}"#.to_string(),
        ),
        ("tool_input missing", r#"{"tool_name":"Write"}"#.to_string()),
        (
            "file_path not a string",
            r#"{"tool_name":"Write","tool_input":{"file_path":5,"content":"x"}}"#.to_string(),
        ),
        (
            "content null",
            serde_json::json!({"tool_name":"Write","tool_input":{"file_path":mem,"content":null}})
                .to_string(),
        ),
        (
            "content not a string",
            serde_json::json!({"tool_name":"Write","tool_input":{"file_path":mem,"content":5}})
                .to_string(),
        ),
        (
            "content missing",
            serde_json::json!({"tool_name":"Write","tool_input":{"file_path":mem}}).to_string(),
        ),
        (
            "file_path missing",
            r#"{"tool_name":"Write","tool_input":{"content":"x"}}"#.to_string(),
        ),
    ];
    assert!(!cases.is_empty());
    for (what, stdin) in &cases {
        blocked(&f, stdin, what);
    }
}

#[test]
fn write_without_file_path_is_denied_by_the_gate() {
    let f = Fx::new("r8-nopath");
    let v = f.run("Write", serde_json::json!({"content": "x"}));
    assert_deny(&v, "Write with no file_path");
}

#[test]
fn unparseable_frontmatter_is_denied() {
    let f = Fx::new("r8-fm");
    let v = f.write_mem("a.md", "---\nname: [unclosed\n  - : :\n---\nbody\n");
    assert_deny(&v, "frontmatter that cannot be parsed");
}

#[test]
fn read_tool_and_repo_file_writes_are_silent() {
    let f = Fx::new("r8-scope");
    let v = f.run("Read", serde_json::json!({"file_path": f.m("a.md")}));
    assert!(matches!(v, V::Silent), "Read must be silent, got {v:?}");
    let p = f.repo.join("docs/y.md").to_string_lossy().into_owned();
    let v = f.write(&p, "no frontmatter at all\n");
    assert!(
        matches!(v, V::Silent),
        "repo Write must be silent, got {v:?}"
    );
    let v = f.run("Grep", serde_json::json!({"pattern": "x"}));
    assert!(matches!(v, V::Silent), "Grep must be silent, got {v:?}");
}

#[test]
fn gate_runs_under_run_pretooluse_guarded() {
    let p = workspace_root().join("crates/memgate/src/main.rs");
    let t = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    assert!(
        t.contains("run_pretooluse_guarded"),
        "memgate gate must run under harness_core::hook::run_pretooluse_guarded"
    );
}

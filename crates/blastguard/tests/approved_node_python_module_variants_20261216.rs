#![allow(clippy::expect_used)]
//! Variants around backlog c5257821 (node --check / python -m json.tool|py_compile
//! approved read/check forms, main 377cffaea). Pins that:
//!   * the approved shapes are Allow (positive controls), and
//!   * shapes OUTSIDE the approved set are NOT Allow (they keep their pre-change
//!     verdict, Ask or Deny; compared against base 45e82285d on 2026-12-16).
//! Independent test author (CLAUDE.md section 2(a)): did not write the implementation.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

const WT: &str = "/Users/yuki/src/iro/.claude/worktrees/perf-blackbox";

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str, project: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(project),
        Some(project),
        Some("/Users/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped(
        "Bash",
        Some(&json!({ "command": cmd, "cwd": project })),
        &roots,
    )
}

fn assert_all_allow(cmds: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        let d = scoped(c, WT);
        eprintln!("VERDICT allow-expected | {c} => {d:?}");
        if !matches!(d, Decision::Allow) {
            bad.push(format!("{c}  =>  {d:?}"));
        }
    }
    assert!(bad.is_empty(), "expected Allow, got:\n{}", bad.join("\n"));
}

fn assert_none_allow(cmds: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        let d = scoped(c, WT);
        eprintln!("VERDICT notallow-expected | {c} => {d:?}");
        if matches!(d, Decision::Allow) {
            bad.push(format!("{c}  =>  {d:?}"));
        }
    }
    assert!(bad.is_empty(), "must NOT be Allow, got Allow:\n{}", bad.join("\n"));
}

#[test]
fn approved_forms_are_allow() {
    assert_all_allow(&[
        "node --check src/main.js",
        "node -c src/main.js",
        "node --check src/main.js && node --test src/a.test.js",
        "python3 -m json.tool x.json",
        "python3 -m json.tool",
        "echo '{\"a\":1}' | python3 -m json.tool",
        "python3 -I -m py_compile scripts/x.py",
        "python3 -B -s -m py_compile a.py b.py",
        "python3 -I -B -m json.tool data/x.json",
    ]);
}

#[test]
fn json_tool_write_or_option_forms_are_not_allow() {
    assert_none_allow(&[
        // two operands: second is an output file (write)
        "python3 -m json.tool in.json out.json",
        "python3 -m json.tool --indent 2 x.json",
        "python3 -m json.tool ~/x.json",
        "python3 -m json.tool -- -x.json",
        "python3 -m json.tool /abs/x.json",
        "python3 -m json.tool ../x.json",
    ]);
}

#[test]
fn py_compile_unapproved_operands_are_not_allow() {
    assert_none_allow(&[
        "python3 -m py_compile -",
        "python3 -m py_compile /abs/x.py",
        "python3 -m py_compile ../x.py",
        "python3 -m py_compile ~/x.py",
        "python3 -m py_compile -x.py",
        "python3 -m py_compile",
    ]);
}

/// Standalone node invocations were already Allow at base 45e82285d (ruling
/// 2026-12-05-node-adb-allow: node is Allow without content judgement), so these are
/// NOT loosened by c5257821. Pinned to detect any later change in either direction.
#[test]
fn standalone_node_check_variants_unchanged_allow_since_base() {
    assert_all_allow(&[
        "node --check /abs/x.js",
        "node --check a.js b.js",
        "node --check ../x.js",
        "NODE_OPTIONS=--require=./evil.js node --check a.js",
    ]);
}

#[test]
fn node_check_with_env_assignment_neighbour_is_not_allow() {
    assert_none_allow(&[
        "NODE_OPTIONS=--require=./evil.js node --check a.js && node --test b.js",
    ]);
}

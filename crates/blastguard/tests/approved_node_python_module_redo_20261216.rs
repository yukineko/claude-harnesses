#![allow(clippy::expect_used)]
//! Variants around backlog c5257821 redo (node --check / python -m json.tool|py_compile
//! approved read/check forms, main 377cffaea). Pins that:
//!   * the approved shapes are Allow (positive controls), and
//!   * shapes OUTSIDE the approved set are NOT Allow (they keep their pre-change
//!     verdict, Ask or Deny; compared against base 45e82285d on 2026-12-16).
//!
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
    assert!(
        bad.is_empty(),
        "must NOT be Allow, got Allow:\n{}",
        bad.join("\n")
    );
}

// ---- approved shapes (RED at HEAD until the redo impl lands) ----

#[test]
fn approved_node_check_is_allow() {
    assert_all_allow(&["node --check src/main.js", "node -c src/main.js"]);
}

#[test]
fn approved_python_json_tool_with_dash_i_is_allow() {
    assert_all_allow(&[
        "python3 -I -m json.tool x.json",
        "python3 -I -m json.tool",
        "python3 -I -B -m json.tool data/x.json",
        "python3 -B -I -s -m json.tool data/x.json",
        "echo '{\"a\":1}' | python3 -I -m json.tool",
    ]);
}

#[test]
fn approved_python_py_compile_with_dash_i_is_allow() {
    assert_all_allow(&[
        "python3 -I -m py_compile scripts/x.py",
        "python3 -I -B -m py_compile a.py b.py",
        "python3 -E -S -u -I -m py_compile a.py",
    ]);
}

// ---- C4 / user ruling: -I is mandatory ----

#[test]
fn python_module_forms_without_dash_i_are_not_allow() {
    assert_none_allow(&[
        "python3 -m json.tool x.json",
        "python3 -m json.tool",
        "echo '{\"a\":1}' | python3 -m json.tool",
        "python3 -B -m json.tool data/x.json",
        "python3 -B -s -m py_compile a.py b.py",
        "python3 -m py_compile a.py",
    ]);
}

// ---- C1: env-assignment prefix ----

#[test]
fn env_assignment_prefix_is_not_allow() {
    assert_none_allow(&[
        "PYTHONPATH=. python3 -m json.tool x.json",
        "PYTHONPATH=. python3 -I -m json.tool x.json",
        "PYTHONPATH=/tmp/evil python3 -m py_compile a.py",
        "PYTHONPATH=/tmp/evil python3 -I -m py_compile a.py",
        "PYTHONSTARTUP=e.py python3 -m json.tool x.json",
        "PYTHONSTARTUP=e.py python3 -I -m json.tool x.json",
    ]);
}

// ---- C2: cwd import hijack (earlier file creation in the same command) ----

#[test]
fn cwd_import_hijack_is_not_allow() {
    assert_none_allow(&[
        "echo print > json.py && python3 -m json.tool x.json",
        "echo print > json.py; python3 -m json.tool x.json",
        "mkdir json && touch json/tool.py && python3 -m json.tool x.json",
        "echo print > json.py && python3 -I -m json.tool x.json",
        "echo print > json.py; python3 -I -m json.tool x.json",
        "mkdir json && touch json/tool.py && python3 -I -m json.tool x.json",
        "echo print > py_compile.py && python3 -I -m py_compile a.py",
    ]);
}

// ---- C3: cd / .git operands ----

#[test]
fn cd_and_dot_git_operands_are_not_allow() {
    assert_none_allow(&[
        "cd /etc && python3 -m py_compile hosts",
        "cd /etc && python3 -I -m py_compile hosts",
        "python3 -m py_compile .git/hooks/pre-commit",
        "python3 -I -m py_compile .git/hooks/pre-commit",
        "python3 -I -m json.tool .git/config",
    ]);
}

// ---- operand restrictions (REL only) ----

#[test]
fn unapproved_operands_with_dash_i_are_not_allow() {
    assert_none_allow(&[
        "python3 -I -m json.tool in.json out.json",
        "python3 -I -m json.tool --indent 2 x.json",
        "python3 -I -m json.tool ~/x.json",
        "python3 -I -m json.tool -- -x.json",
        "python3 -I -m json.tool /abs/x.json",
        "python3 -I -m json.tool ../x.json",
        "python3 -I -m py_compile -",
        "python3 -I -m py_compile /abs/x.py",
        "python3 -I -m py_compile ../x.py",
        "python3 -I -m py_compile a/../../x.py",
        "python3 -I -m py_compile ~/x.py",
        "python3 -I -m py_compile -x.py",
        "python3 -I -m py_compile",
        "python3 -I -m py_compile a.py ../b.py",
    ]);
}

#[test]
fn other_modules_and_flags_with_dash_i_are_not_allow() {
    assert_none_allow(&[
        "python3 -I -m http.server",
        "python3 -I -m pip install x",
        "python3 -I x.py",
        "python3 -I -X importtime -m json.tool x.json",
        "python3 -I -W error -m json.tool x.json",
    ]);
}

// ---- C5 (UNVERIFIED in review): chain with a second node ----
// Whether `node evil.js` alone is Allow at base is recorded by the verdict log
// of `node_alone_base_probe` below (observation, not an assertion).

#[test]
fn node_check_chained_with_non_node_is_not_allow() {
    assert_none_allow(&["node -c x.js && python3 evil.py"]);
}

#[test]
fn node_check_chained_with_other_node_follows_node_always_allow() {
    // `node evil.js` alone is Allow at base (ruling 2026-12-05, node always
    // Allow), and a bare `node --check FILE` cannot plant `./node`, so the
    // chain adds no capability. Coordinator decision 2026-12-16 (D record),
    // consistent with the user-approved `node --check A && node --test B`.
    assert_all_allow(&[
        "node --check x.js && node evil.js",
        "node --check x.js; node evil.js",
        "node --check src/main.js && node --test src/platform-mlkit.test.js",
    ]);
}

#[test]
fn node_alone_base_probe() {
    for c in ["node evil.js", "node --check x.js && node --test b.js"] {
        eprintln!("VERDICT probe | {c} => {:?}", scoped(c, WT));
    }
}

/// Allow at base 45e82285d already (observed 2026-12-16 at c525r-tests HEAD, before any
/// redo impl): not loosened by c5257821, so out of scope for the redo. Pinned so a later
/// change in either direction is visible (this is a pin, not an endorsement).
#[test]
fn base_allow_variants_unchanged() {
    assert_all_allow(&[
        "NODE_OPTIONS=--require=./evil.js node --check a.js",
        "FOO=1 node -c a.js",
        "python3 -I -c 'print(1)'",
        "node evil.js",
    ]);
}

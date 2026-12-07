#![allow(clippy::expect_used)]
//! RED (2026-12-08, stale-reds-triage): FALSE POSITIVES, user-approved harmless
//! invocations that are still Ask on main e9f4f0be4 (measured 2026-12-08):
//!   node --check src/main.js && node --test a.test.js => Ask("node option --check not modelled ... (Table B.5: Undetermined)")
//!   (standalone `node --check src/main.js` is Allow on the same main: only the compound is Ask)
//!   echo '{"a":1}' | python3 -m json.tool             => Ask("python -m runs a module ... (Table B.5: Undetermined)")
//!   python3 -I -m py_compile scripts/x.py             => Ask (same reason)
//! Rulings: ruling-20261205-node-adb-allow (user 2026-12-05: "node (script file, -e,
//! stdin, process substitution) and adb invocations are Allow without content
//! judgement ... 両方常に Allow"; only visible system harm and the any-dollar Deny
//! still apply) and the 2026-12-04 ask-learning ruling (user: "ここまでのblastguardの
//! permissionのログでyesにしたものは基本allowにするようにしてほしい"; the replay of 621
//! approvals found node --check (14 commands) and python -m json.tool/py_compile still
//! Ask). A gate false positive is a bug (memory false-positives-not-tolerated).
//! NOT asserted here: `python3 -m pytest <path>` outside a linked worktree (the
//! 2026-12-06 routes ruling allows pytest only for tracked tests inside a linked
//! worktree), `node --test <absolute system path>` (node is Allow by ruling
//! 2026-12-05, so the stale guard rows that expect non-Allow are superseded).
//! Ported from stale_replay_node_test_check / stale_replay_pymod_python_module. Not
//! written by an independent agent (CLAUDE.md section 2(a)).
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

const WT: &str = "/Users/yuki/src/iro/.claude/worktrees/perf-blackbox";
const HARNESS: &str = "/Users/yuki/src/harness";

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

#[test]
#[ignore = "RED(approved-node-check-fp): node --check <file> && node --test <file> is Ask although node is always Allow (ruling 2026-12-05) and the user approved it"]
fn node_check_is_allow() {
    let mut bad = Vec::new();
    for c in [
        "node --check src/main.js",
        "node --check src/main.js && node --test src/platform-mlkit.test.js",
    ] {
        let d = scoped(c, WT);
        if !matches!(d, Decision::Allow) {
            bad.push(format!("{c}  =>  {d:?}"));
        }
    }
    assert!(bad.is_empty(), "not Allow:\n{}", bad.join("\n"));
}

#[test]
#[ignore = "RED(approved-python-m-stdlib-fp): python3 -m json.tool and -m py_compile are Ask although the user approved them (replay 2026-12-04)"]
fn python_m_json_tool_and_py_compile_are_allow() {
    let mut bad = Vec::new();
    for c in [
        r#"echo '{"a":1}' | python3 -m json.tool"#,
        "python3 -I -m py_compile scripts/deny-no-verify.py",
    ] {
        let d = scoped(c, HARNESS);
        if !matches!(d, Decision::Allow) {
            bad.push(format!("{c}  =>  {d:?}"));
        }
    }
    assert!(bad.is_empty(), "not Allow:\n{}", bad.join("\n"));
}

/// Controls on the same main: `node --test <repo file>` is Allow, and a destructive
/// body after the checked file is still refused.
#[test]
fn control_node_test_allow_and_system_harm_still_not_allow() {
    let d = scoped("node --test src/compose.test.js", WT);
    assert!(matches!(d, Decision::Allow), "{d:?}");
    let d = scoped("node --check src/main.js && rm -rf /etc", WT);
    assert!(!matches!(d, Decision::Allow), "{d:?}");
}

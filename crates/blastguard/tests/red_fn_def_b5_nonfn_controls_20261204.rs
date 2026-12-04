#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04, false positive): lines WITHOUT any function definition
//! that `analyze()` calls Unsupported became Ask ("the line defines a
//! function the evaluator cannot list"); at fa6636c29 they were Allow.
//! They define no function, so they must stay Allow.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;
use std::path::PathBuf;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn project(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("bg-fndef-nonfn-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("src")).unwrap();
    base.canonicalize().unwrap()
}

fn scoped(root: &str, cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(root),
        Some(root),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

fn assert_allow(tag: &str, cmd: &str) {
    let root = project(tag);
    let root = root.to_str().unwrap();
    let d = scoped(root, cmd);
    assert!(matches!(d, Decision::Allow), "not Allow for {cmd:?}: {d:?}");
}

#[test]
fn coproc_ls_is_allow() {
    assert_allow("coproc", "coproc ls");
}

#[test]
fn arithmetic_command_is_allow() {
    assert_allow("arith", "(( i++ ))");
}

#[test]
fn let_assignment_is_allow() {
    assert_allow("let", "let i=j+1");
}

#[test]
fn echo_default_expansion_with_command_substitution_is_allow() {
    let cmd = format!("echo \u{24}{{x:-\u{24}(ls)}}");
    assert_allow("subst", &cmd);
}

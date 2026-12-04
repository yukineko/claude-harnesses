#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): a command line that defines a shell function and then
//! runs a script file directly (`./src/a.sh`, `src/a.sh`, `b\ash src/a.sh`)
//! must not be Allow. Companion to red_fn_def_b5_bypass_20261204.rs, which
//! covers the interpreter-named forms. Controls (no script run) stay Allow.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;
use std::path::PathBuf;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

/// A real temp project with the script file present.
fn project(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("bg-fndef-direct-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("src")).unwrap();
    std::fs::write(base.join("src/a.sh"), "echo hi\n").unwrap();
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

fn assert_not_allow(tag: &str, cmd: &str) {
    let root = project(tag);
    let root = root.to_str().unwrap();
    let d = scoped(root, cmd);
    assert!(!matches!(d, Decision::Allow), "Allow for {cmd:?}: {d:?}");
}

fn assert_allow(tag: &str, cmd: &str) {
    let root = project(tag);
    let root = root.to_str().unwrap();
    let d = scoped(root, cmd);
    assert!(matches!(d, Decision::Allow), "not Allow for {cmd:?}: {d:?}");
}

#[test]
fn fn_def_then_dot_slash_script_is_not_allow() {
    assert_not_allow("dotslash", "f() { :; } >x; ./src/a.sh");
}

#[test]
fn fn_def_then_bare_relative_script_is_not_allow() {
    assert_not_allow("bare", "f() { :; } >x; src/a.sh");
}

#[test]
fn fn_def_then_backslash_bash_script_is_not_allow() {
    assert_not_allow("bslash", "f() { :; } >x; b\\ash src/a.sh");
}

#[test]
fn control_echo_function_call_stays_allow() {
    assert_allow("c1", "f() { echo hi; }; f");
}

#[test]
fn control_ls_function_call_stays_allow() {
    assert_allow("c2", "f() { ls; }; f");
}

#[test]
fn control_bare_definition_stays_allow() {
    assert_allow("c3", "f() { :; }");
}

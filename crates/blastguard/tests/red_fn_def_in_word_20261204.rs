#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): a function definition inside a command substitution /
//! parameter-expansion word (or after a `((..))` / `let` / `coproc` line) must
//! not be Allow. The verifier observed Allow for each of these.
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

fn assert_not_allow(tag: &str, cmd: &str) {
    let root = project(tag);
    let root = root.to_str().unwrap();
    let d = scoped(root, cmd);
    assert!(!matches!(d, Decision::Allow), "Allow for {cmd:?}: {d:?}");
}

#[test]
fn param_default_coproc_is_not_allow() {
    assert_not_allow(
        "param_default_coproc",
        "echo \u{24}{x:-\u{24}(f(){ coproc ls; }; f)}",
    );
}

#[test]
fn arith_then_echo_subst_is_not_allow() {
    assert_not_allow(
        "arith_then_echo_subst",
        "(( i++ )); echo \u{24}(f(){ bash src/a.sh; }; f)",
    );
}

#[test]
fn let_then_echo_subst_is_not_allow() {
    assert_not_allow(
        "let_then_echo_subst",
        "let i=j+1; echo \u{24}(f(){ bash src/a.sh; }; f)",
    );
}

#[test]
fn coproc_then_assign_subst_is_not_allow() {
    assert_not_allow(
        "coproc_then_assign_subst",
        "coproc ls; x=\u{24}(f(){ bash src/a.sh; }; f)",
    );
}

#[test]
fn arith_assign_subst_ls_is_not_allow() {
    assert_not_allow(
        "arith_assign_subst_ls",
        "(( i++ )); x=\u{24}(f(){ bash src/a.sh; }; f); ls",
    );
}

#[test]
fn arith_dbracket_subst_is_not_allow() {
    assert_not_allow(
        "arith_dbracket_subst",
        "(( i++ )); [[ \u{24}(f(){ bash src/a.sh; }; f) ]]",
    );
}

#[test]
fn control_arith_is_allow() {
    assert_allow("carith", "(( i++ ))");
}

#[test]
fn control_coproc_is_allow() {
    assert_allow("ccoproc", "coproc ls");
}

#[test]
fn control_param_default_ls_is_allow() {
    assert_allow("cparam_default_ls", "echo \u{24}{x:-\u{24}(ls)}");
}

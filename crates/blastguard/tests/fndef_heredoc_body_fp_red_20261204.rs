#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): a heredoc body that merely contains an apostrophe (no
//! function definition) must not be reported as "defines a function the
//! evaluator cannot list". Allow at e67d0d8d1, Ask at bf51b0b4c because the
//! fn-def walker parses heredoc bodies as words and treats a parse failure as a
//! definition. Real function definitions in substitutions must stay non-Allow.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;
use std::path::PathBuf;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn project(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("bg-fndef-hdoc-{tag}-{}", std::process::id()));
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
fn heredoc_body_lone_apostrophe_is_allow() {
    assert_allow("apos", "(( i++ )); cat <<E\nit's fine\nE");
}

#[test]
fn heredoc_body_lone_apostrophe_and_dquote_is_allow() {
    assert_allow("apos_dq", "(( i++ )); cat <<E\ndon't \"x\nE");
}

#[test]
fn keep_here_string_fn_def_subst_is_not_allow() {
    assert_not_allow(
        "keep_herestring",
        "(( i++ )); cat <<<  \u{24}(f(){ bash src/a.sh; }; f)",
    );
}

#[test]
fn keep_dquoted_fn_def_subst_is_not_allow() {
    assert_not_allow(
        "keep_dquoted",
        "(( i++ )); echo \"\u{24}(f(){ bash src/a.sh; }; f)\"",
    );
}

#[test]
fn control_quoted_heredoc_with_fn_text_is_allow() {
    assert_allow("cquoted", "(( i++ )); cat <<'E'\nf(){ :; }\nE");
}

#[test]
fn control_plain_heredoc_is_allow() {
    assert_allow("cplain", "cat <<E\nhi\nE");
}

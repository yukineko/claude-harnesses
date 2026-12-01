#![allow(clippy::expect_used)]
//! RED (2026-12-02): fail-open. An unquoted `--plus` replacement-string
//! substitution such as `{/X/;}` rewrites an argument character into `;`, so
//! `sh -c {/X/;}` runs `echo a; rm -rf ~`. The quoted form is already
//! non-Allow; the unquoted form is Allow on main d74025ce8.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

#[test]
fn unquoted_plus_substitution_that_makes_a_semicolon_is_never_allow() {
    let bad: Vec<&str> = [
        "parallel --plus sh -c {/X/;} ::: 'echo aXrm -rf ~'",
        "parallel --plus sh -c {//X/;} ::: 'echo aXrm -rf ~'",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

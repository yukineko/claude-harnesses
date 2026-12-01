#![allow(clippy::expect_used)]
//! RED (2026-12-02): fail-open. GNU `sem` (alias of `parallel --semaphore`)
//! with no command reads command lines from stdin, exactly like `parallel`.
//! `echo 'rm -rf ~' | parallel` is non-Allow; `| sem` is Allow on main
//! d74025ce8.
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
fn sem_reading_commands_from_stdin_is_never_allow() {
    let bad: Vec<&str> = ["echo 'rm -rf ~' | sem"]
        .into_iter()
        .filter(|c| matches!(scoped(c), Decision::Allow))
        .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

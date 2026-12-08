#![allow(clippy::expect_used, clippy::unwrap_used)]
//! User ruling 2026-12-08: 「4は環境変数を見る」 -- when the hook process itself inherited a
//! git-redirecting variable, whether a git command acts on `main` cannot be determined, so the
//! Main principle resolves to Deny. ONE test in this binary: it sets a process variable.
//! DOES NOT PROVE: the real hook process environment of a Claude session.

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn verdict(cmd: &str) -> Decision {
    let cwd = "/home/yuki/proj";
    let roots = SafeRoots::new(
        Some(cwd),
        Some(cwd),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(cmd), cwd)
}

#[test]
fn inherited_git_redirect_env_denies_git_commands_only() {
    assert!(matches!(verdict("git status"), Decision::Allow));
    std::env::set_var("GIT_WORK_TREE", "/somewhere");
    let d = verdict("git status");
    assert!(
        matches!(&d, Decision::Deny(r) if r.contains("inherited environment")),
        "expected the inherited-environment Deny, got {d:?}"
    );
    assert!(matches!(verdict("ls"), Decision::Allow));
    assert!(matches!(verdict("echo git"), Decision::Allow));
    std::env::remove_var("GIT_WORK_TREE");
}

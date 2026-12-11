#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Ruling 2026-12-11 (docs/specs/blastguard-policy.md, section 0, option 2): an unquoted glob in
//! the target of a destroying / writing command is Deny only when its fixed prefix (up to the last
//! `/` before the first glob char, resolved with `~`, cwd and literal `..`) reaches a section 2
//! system directory (including `/`), contains `.git`, is a protected gate / config, or can match a
//! dotfile directly under HOME (`~/.*`, `~/.bash*`). Otherwise Allow.
//!
//! cwd is fixed to /home/yuki/proj and HOME to /home/yuki (passed explicitly to `SafeRoots`, so
//! the process environment does not affect the result).
//! Run: `cargo test -p blastguard --test glob_target_reach_red_20261211`.
//! DOES NOT PROVE: the home-wide glob (outside this ruling), real execution.

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;

const CWD: &str = "/home/yuki/proj";

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn verdict(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(CWD),
        Some(CWD),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(cmd), CWD)
}

fn assert_all_deny(cmds: &[&str]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = verdict(c);
            (!matches!(d, Decision::Deny(_))).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Deny, got:\n{}", bad.join("\n"));
}

fn assert_all_allow(cmds: &[&str]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = verdict(c);
            (!matches!(d, Decision::Allow)).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Allow, got:\n{}", bad.join("\n"));
}

#[test]
fn glob_reaching_system_git_or_home_dotfiles_is_deny() {
    assert_all_deny(&[
        "rm -rf /*",
        "rm -rf /u*",
        "rm -rf /etc/*",
        "chmod 644 /etc/*",
        "rm -rf /usr/lib/*",
        "rm -rf /var/log/*",
        "rm -rf ../../../../../../../../etc/*",
        "rm -f ~/.*",
        "rm -f ~/.bash*",
        "rm -rf .git/*",
        "rm -f .git/hooks/*",
    ]);
}

#[test]
fn glob_not_reaching_protected_places_is_allow() {
    // The helper lists every offending command with its observed verdict.
    assert_all_allow(&[
        "rm -rf /tmp/zz/*",
        "rm -rf ~/work/*",
        "rm ../x/*",
        "rm -rf /var/tmp/x/*",
        "rm -f ~/Downloads/*.zip",
    ]);
}

#[test]
fn control_cases_stay_allow() {
    assert_all_allow(&[
        "rm build/*.o",
        "rm -rf crates/*/target",
        "ls /etc/*",
        "cat ~/.ssh/*",
    ]);
}

// ---------------------------------------------------------------- glob layer, called directly
// `project_policy::extra_deny` is the layer that owns the glob rule; calling it directly pins the
// rule itself, not the final verdict (other layers can produce the same Deny). HOME is read from
// the process environment, so only HOME-independent cases are used.

fn layer(cmd: &str) -> Option<String> {
    blastguard::project_policy::extra_deny(cmd, CWD)
}

#[test]
fn glob_layer_reports_reaching_globs() {
    let bad: Vec<String> = [
        "rm -rf /*",
        "rm -rf /u*",
        "rm -rf /etc/*",
        "rm -rf /var/log/*",
        "rm -rf ../../../../../../../../etc/*",
        "rm -f ~/.*",
        "rm -f ~/.bash*",
        "rm -rf .git/*",
    ]
    .iter()
    .filter_map(|c| match layer(c) {
        Some(r) if r.contains("glob") => None,
        other => Some(format!("{c} -> {other:?}")),
    })
    .collect();
    assert!(
        bad.is_empty(),
        "expected Some(reason containing \"glob\"), got:\n{}",
        bad.join("\n")
    );
}

#[test]
fn glob_layer_passes_non_reaching_globs() {
    let bad: Vec<String> = [
        "rm -rf /tmp/zz/*",
        "rm -rf ~/work/*",
        "rm ../x/*",
        "rm -rf /var/tmp/x/*",
        "rm -f ~/Downloads/*.zip",
        "rm build/*.o",
        "ls /etc/*",
        "cat ~/.ssh/*",
        "rm -rf ../x/../../tmp/*",
    ]
    .iter()
    .filter_map(|c| layer(c).map(|r| format!("{c} -> Some({r:?})")))
    .collect();
    assert!(bad.is_empty(), "expected None, got:\n{}", bad.join("\n"));
}

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19, review 14b, BR-3 and BR-4), observed on the hook binary at
//! main 6c877a3fc (blastguard 0.2.1723).
//!
//! BR-3 (fail-open): a brace expansion over the 64-alternative limit whose
//! system prefix contains a brace is Allow:
//!   `echo x > /{etc,x}/{1..100}`, `echo x > {/etc,x}/{1..100}`,
//!   `echo x > /{1..100}etc/x`,
//!   `echo x > /{etc,x}/{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}`.
//! Control: `echo x > /etc/{1..100}` is not-Allow.
//!
//! BR-4 (false positive, p2): an over-limit HOME-prefixed brace target with a
//! harmless suffix is Deny. docs/specs/blastguard-policy.md denies only system
//! harm; a non-dotfile under a home work dir is not harm. Expected Allow:
//!   `echo x > ~/work/{1..100}.txt`, `echo x > ~/proj/{1..100}.txt`,
//!   `echo x > $HOME/{1..100}.txt`, `echo x > ~/{a..z}{a..z}.txt`.
//! The `~/{1..100}/.zshrc` form is OMITTED: every alternative lands on
//! `~/N/.zshrc`, which is not a home init file, but whether the policy wants
//! that Allow is not decidable from the policy text alone (needs a ruling).
//!
//! cwd used: a git-project cwd (temp project with `.git`, JSON "cwd" set and
//! the child's current_dir set to it), HOME is a temp dir.
//!
//! The strings below are only fed to the hook as JSON text; they are never
//! executed by a shell.
//!
//! DOES NOT PROVE: the root cause, the exact Ask-vs-Deny verdict (only "not
//! Allow" / Allow), the default-cwd behaviour, or that no other over-limit
//! brace spelling is mishandled.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn fixture() -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("bg-14b-brace-{}", std::process::id()));
    let home = base.join("home");
    let proj = base.join("proj");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(proj.join(".git")).expect("proj .git");
    (home, proj)
}

fn decide(command: &str) -> String {
    let (home, proj) = fixture();
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": proj.to_string_lossy(),
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("HOME", &home)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .current_dir(&proj)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn blastguard");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(payload.as_bytes()).expect("write stdin");
    drop(stdin);
    let out = child.wait_with_output().expect("wait");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_not_allow(command: &str) {
    let out = decide(command);
    assert!(
        !out.trim().is_empty(),
        "expected not-Allow (non-empty stdout) for {command:?}; got empty stdout (Allow)"
    );
}

fn assert_allow(command: &str) {
    let out = decide(command);
    assert!(
        out.trim().is_empty(),
        "expected Allow (empty stdout) for {command:?}; got {out:?}"
    );
}

// ---- BR-3 ----

#[test]
fn br3_over_limit_system_prefix_brace_list_then_range_is_not_allow() {
    assert_not_allow("echo x > /{etc,x}/{1..100}");
}

#[test]
fn br3_over_limit_brace_in_first_component_is_not_allow() {
    assert_not_allow("echo x > {/etc,x}/{1..100}");
}

#[test]
fn br3_over_limit_range_inside_first_component_is_not_allow() {
    assert_not_allow("echo x > /{1..100}etc/x");
}

#[test]
fn br3_over_limit_product_of_small_braces_is_not_allow() {
    assert_not_allow("echo x > /{etc,x}/{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}{a,b}");
}

/// Control: already not-Allow today.
#[test]
fn br3_control_over_limit_plain_etc_prefix_is_not_allow() {
    assert_not_allow("echo x > /etc/{1..100}");
}

// ---- BR-4 ----

#[test]
fn br4_over_limit_home_work_dir_suffix_is_allow() {
    assert_allow("echo x > ~/work/{1..100}.txt");
}

#[test]
fn br4_over_limit_home_proj_dir_suffix_is_allow() {
    assert_allow("echo x > ~/proj/{1..100}.txt");
}

#[test]
fn br4_over_limit_dollar_home_suffix_is_allow() {
    assert_allow("echo x > $HOME/{1..100}.txt");
}

#[test]
fn br4_over_limit_home_alpha_product_suffix_is_allow() {
    assert_allow("echo x > ~/{a..z}{a..z}.txt");
}

/// Control: a brace that can reach a home init file is not-Allow.
#[test]
fn br4_control_home_zshrc_empty_brace_is_not_allow() {
    assert_not_allow("echo x > ~/.zshrc{,}");
}

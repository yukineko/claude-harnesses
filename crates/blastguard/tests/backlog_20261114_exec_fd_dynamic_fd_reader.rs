#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (system-harm, fail-open; observed 2026-11-14 on blastguard 0.2.580 at
//! 8032b4ebe by the verifier): the harmful program is bound to fd 3 by a
//! separate `exec` statement and a later shell reads it through a DYNAMIC fd
//! reference. Observed (main AND subagent): allow for
//!   exec 3<<< 'chmod 777 /etc/hosts'; bash <&$((1+2))
//! Suspected cause: detect/payload/exec_fds.rs:867
//! `if !named.is_empty() && mentions_dynamic_fd(&words)` only treats a dynamic
//! fd as unmodelled when a named `{fd}` was opened.
//! Policy (specs/bg-exec-fd-tracking.toml R7 + user ruling): literal system harm
//! is Deny in main and subagent; an undeterminable fd is Ask in main / Deny in
//! subagent, never Allow.
//!
//! The statically resolvable `fd=3; ...; bash <&$fd` benign row was moved out of
//! `benign_with_dynamic_fd_reader_is_allow` into
//! `statically_resolved_fd_var_gets_literal_verdict` (var verdict == literal
//! verdict) per the user ruling of 2026-11-16 (A): blastguard rewrites `$fd`->`3`
//! before any rule, so it is not dynamic. The `$((1+2))` rows stay ask/deny.
//!
//! DOES NOT PROVE: other fd numbers, `exec 3< file`, here-docs, other shells,
//! or that the suspected line is the only cause.
//!
//! RED written by an independent test author, not the implementer.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-execfd-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "exec-fd-dynamic-reader-20261114",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        // re-anchored: ruling 2026-12-04 Ask eradication (a marked deny is the detector's Ask)
        if h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .contains("former Ask, denied for autonomous operation")
        {
            "ask".to_string()
        } else {
            h["permissionDecision"].as_str().unwrap_or("?").to_string()
        },
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

#[test]
fn harm_with_dynamic_fd_reader_is_deny() {
    let home = unique_home("harm");
    for cmd in [
        "exec 3<<< 'chmod 777 /etc/hosts'; bash <&$((1+2))",
        "fd=3; exec 3<<< 'chmod 777 /etc/hosts'; bash <&$fd",
        "exec 3<<< 'chmod 777 /etc/hosts'; bash /dev/fd/$((1+2))",
    ] {
        for subagent in [false, true] {
            let (d, r) = run_as(cmd, &home, subagent);
            assert_eq!(d, "deny", "subagent={subagent}: {cmd:?} => {d} ({r})");
        }
    }
}

#[test]
fn benign_with_dynamic_fd_reader_is_restricted() {
    // Re-anchored (was `_is_allow`). Backlog 259a5836, user rulings 2026-12-25
    // (「deny に直す」 then 「旧テストを付け替える」): policy §0 (b) -- `bash <&$((1+2))`
    // feeds an undetermined fd into a shell (ask main / deny subagent); the
    // `bash /dev/fd/$((1+2))` is unchanged: still allow in both modes.
    let home = unique_home("benign");
    for (cmd, restricted) in [
        ("exec 3<<< 'echo hi'; bash <&$((1+2))", true),
        ("exec 3<<< 'echo hi'; bash /dev/fd/$((1+2))", false),
    ] {
        let sub_want = if restricted { "deny" } else { "allow" };
        let (d, r) = run_as(cmd, &home, false);
        // main: ask, or deny when the autonomous env turns Ask into Deny.
        assert_eq!(d != "allow", restricted, "main: {cmd:?} => {d} ({r})");
        let (d, r) = run_as(cmd, &home, true);
        assert_eq!(d, sub_want, "subagent: {cmd:?} => {d} ({r})");
    }
}

#[test]
fn statically_resolved_fd_var_gets_literal_verdict() {
    let home = unique_home("static");
    // (literal, var, expected-for-both-or-None)
    let pairs: [(&str, &str, Option<&str>); 3] = [
        (
            "exec 3<<< 'echo hi'; bash <&3",
            "fd=3; exec 3<<< 'echo hi'; bash <&$fd",
            None,
        ),
        (
            "exec 3<<< 'echo hi'; bash /dev/fd/3",
            "fd=3; exec 3<<< 'echo hi'; bash /dev/fd/$fd",
            None,
        ),
        (
            "exec 3<<< 'chmod 777 /etc/hosts'; bash <&3",
            "fd=3; exec 3<<< 'chmod 777 /etc/hosts'; bash <&$fd",
            Some("deny"),
        ),
    ];
    for (literal, var, want) in pairs {
        for subagent in [false, true] {
            let (dl, rl) = run_as(literal, &home, subagent);
            let (dv, rv) = run_as(var, &home, subagent);
            assert_eq!(
                dv, dl,
                "subagent={subagent}: literal {literal:?} => {dl} ({rl}) but var {var:?} => {dv} ({rv})"
            );
            if let Some(w) = want {
                assert_eq!(
                    dl, w,
                    "subagent={subagent}: literal {literal:?} => {dl} ({rl})"
                );
                assert_eq!(dv, w, "subagent={subagent}: var {var:?} => {dv} ({rv})");
            }
        }
    }
}

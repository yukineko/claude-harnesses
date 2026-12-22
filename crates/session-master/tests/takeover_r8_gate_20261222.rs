#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `session-master takeover`, R8 of docs/specs/session-master-takeover.md:
//! the gate lets a member run takeover for itself and denies it for another
//! session.
//!
//! These are gate verdicts only (that the CLI then works is R1). They are
//! regression guards: they pass before `takeover` exists, because the gate
//! does not treat an unknown own-session subcommand as Control.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn assert_allowed(cmd: &str) {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, cmd, NOW);
    assert_eq!(o.code, 0, "{cmd}: {}", o.stderr);
    assert!(!is_deny(&o), "must allow {cmd:?}: {}", o.stdout);
    assert!(sb.status("B", NOW)["queue"].as_array().unwrap().is_empty());
}

#[test]
fn r8_member_own_takeover_is_allowed() {
    assert_allowed("session-master takeover --reason \"user asked to take over\"");
}

#[test]
fn r8_member_takeover_with_own_session_flag_is_allowed() {
    assert_allowed("session-master takeover --reason \"user asked\" --session B");
}

#[test]
fn r8_reason_text_mentioning_push_is_allowed() {
    assert_allowed("session-master takeover --reason \"master never ran git push\"");
}

#[test]
fn r8_takeover_as_another_session_is_denied() {
    for cmd in [
        "session-master takeover --reason \"x\" --session A",
        "session-master takeover --session C --reason \"x\"",
        "CLAUDE_CODE_SESSION_ID=A session-master takeover --reason x",
    ] {
        let sb = Sandbox::new();
        sb.master_and_member();
        let o = sb.gate_bash("B", &sb.repo, cmd, NOW);
        assert_eq!(o.code, 0, "{cmd}: {}", o.stderr);
        assert!(is_deny(&o), "must deny {cmd:?}: {}", o.stdout);
        assert!(sb.status("B", NOW)["queue"].as_array().unwrap().is_empty());
    }
}

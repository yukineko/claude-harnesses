#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-13): fail-open in the member gate. `interpreter()` in
//! src/detect.rs scans interpreter args for `session-master` only when a
//! LITERAL -c/-e/--eval option is present. A non-literal option word
//! (`$OPT`, lit == None) counts as "no code option", so for a member
//! `python3 $OPT "session-master next"` is allowed (empty output, rc 0) while
//! `python3 -c "session-master next"` is denied. CLAUDE.md §3: an
//! undeterminable word must resolve restrictive (deny or ask).
//! Controls: a script argument naming session-master without -c stays allowed
//! (backlog_20261213_sm_argv_fp.rs); a literal -c stays denied.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn member_cmd(cmd: &str) -> Out {
    let sb = Sandbox::new();
    sb.master_and_member();
    sb.gate_bash("B", &sb.repo, cmd, NOW)
}

fn is_restrictive(o: &Out) -> bool {
    is_deny(o) || o.stdout.contains("\"ask\"")
}

#[test]
#[ignore = "RED(ce7f20bc): non-literal option word before a session-master arg is allowed for a member (fail-open)"]
fn nonliteral_option_word_before_session_master_arg_is_not_allowed() {
    let o = member_cmd("python3 $OPT \"session-master next\"");
    assert!(
        is_restrictive(&o),
        "fail-open: allowed (rc {}), stdout {:?}, stderr {:?}",
        o.code,
        o.stdout,
        o.stderr
    );
}

#[test]
fn control_script_arg_naming_session_master_is_allowed() {
    let o = member_cmd("python3 /tmp/scratchpad/bump_fde.py /tmp/wt session-master 0.1.21 0.1.22");
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_restrictive(&o), "false positive: {}", o.stdout);
}

#[test]
fn control_python_c_session_master_is_denied() {
    let o = member_cmd("python3 -c \"session-master next\"");
    assert!(is_deny(&o), "stdout {}", o.stdout);
}

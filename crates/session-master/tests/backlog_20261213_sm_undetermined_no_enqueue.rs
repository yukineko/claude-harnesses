#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-13): when the member gate cannot determine whether an
//! interpreter's code runs a master-only command, it denies (fail-closed,
//! correct) AND enqueues the whole command to the master. Observed: a
//! read-only `python3 -c "...installed_plugins.json...('condukt',...)"` was
//! queued as q30; earlier junk items q12, q16-q22 came the same way. The
//! master then has to discard them by hand.
//! Decision (AI, reversible, recorded as a judgment): an UNDETERMINED verdict
//! denies without enqueuing; only a positively detected master-only command
//! (control below) is queued.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn queue_len(sb: &Sandbox) -> usize {
    sb.status("A", NOW + 1)["queue"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(usize::MAX)
}

#[test]
#[ignore = "RED(b770b76d): undetermined member command is enqueued to the master"]
fn undetermined_interpreter_code_is_denied_but_not_enqueued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash(
        "B",
        &sb.repo,
        "python3 -c \"print(('condukt','flow'))\"",
        NOW,
    );
    assert!(is_deny(&o), "stdout {}", o.stdout);
    assert_eq!(queue_len(&sb), 0, "undetermined command was enqueued: {}", o.stdout);
}

#[test]
fn control_positive_master_only_push_is_enqueued() {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, "git push origin main", NOW);
    assert!(is_deny(&o), "stdout {}", o.stdout);
    assert_eq!(queue_len(&sb), 1, "push was not enqueued: {}", o.stdout);
}

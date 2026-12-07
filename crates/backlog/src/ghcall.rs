//! `gh_probe` / `gh_probe_stdout` and their tests, moved out of main.rs
//! unchanged on 2026-12-07 to keep main.rs under its file-growth cap. The
//! bounded spawn itself (`gh_run`, `GH_TIMEOUT`) stays in main.rs.

use crate::gh_run;
#[cfg(test)]
use crate::GH_TIMEOUT;
#[cfg(test)]
use harness_core::boundary;
#[cfg(test)]
use harness_core::verdict::Determination;
#[cfg(test)]
use std::time::Duration;

/// Spawn `gh <argv>` and map it to the injected-runner shape
/// `github::decide_issue_create` expects: `Some((success, combined_output))`,
/// or `None` when the binary can't be spawned OR doesn't finish within
/// `GH_TIMEOUT` (gh absent / hung — both are the same fail-soft "absent"
/// signal to the caller, since either way there is no answer to act on).
/// Never panics. Mirrors condukt::main's `gh_probe` for the same
/// `gh_status`-style detection pattern, plus the timeout bound from
/// `boundary::run_with_timeout` (kills the whole process group on timeout).
pub(crate) fn gh_probe(argv: &[&str]) -> Option<(bool, String)> {
    gh_run(argv).map(|(ok, out, err)| (ok, format!("{out}{err}")))
}

/// [`gh_probe`] for callers that PARSE the output (`gh issue view --json`):
/// on success only stdout, so a stderr warning is not mistaken for part of the
/// JSON; on failure stdout+stderr, as `gh_probe`.
pub(crate) fn gh_probe_stdout(argv: &[&str]) -> Option<(bool, String)> {
    gh_run(argv).map(|(ok, out, err)| (ok, if ok { out } else { format!("{out}{err}") }))
}

#[cfg(test)]
#[allow(clippy::panic)]
mod gh_probe_tests {
    use super::*;

    // ── gh-probe-timeout: gh_probe must be timeout-bounded ──────────────────
    //
    // Before this fix, `gh_probe` spawned `gh` with no timeout at all. Since
    // `add` then called it from inside the tasks-file lock's critical
    // section (it now runs after the lock is released), a hung `gh` (e.g. stuck on an interactive
    // network-auth prompt) would hold that lock indefinitely and block every
    // other session's `backlog add`/`next --claim`. Actually reproducing a
    // hung `gh` binary is too heavy for a unit test, so this checks the two
    // things done_criteria calls out instead: the timeout bound is set to a
    // concrete, sane value, and the underlying mechanism `gh_probe` wires
    // through (`boundary::run_with_timeout`) really does bound a hung
    // subprocess rather than blocking forever — mirroring
    // `propguard::git`'s equivalent regression test for the same mechanism.

    #[test]
    fn gh_timeout_is_a_concrete_bounded_value() {
        assert!(
            GH_TIMEOUT > Duration::from_secs(0),
            "GH_TIMEOUT must be a real bound, not zero/disabled"
        );
        assert!(
            GH_TIMEOUT <= Duration::from_secs(60),
            "GH_TIMEOUT must stay well under the tasks-file lock's own stale-reap window, \
             got {GH_TIMEOUT:?}"
        );
    }

    #[test]
    fn hung_subprocess_via_run_with_timeout_returns_promptly_undetermined() {
        // Exercises the exact mechanism `gh_probe` calls
        // (`boundary::run_with_timeout`) against a deliberately hanging
        // command, with a short local timeout override so the test doesn't
        // have to wait out the production `GH_TIMEOUT` (20s) or depend on a
        // real slow `gh` binary being available.
        let marker = format!("backlog-gh-probe-hang-marker-{}", std::process::id());
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", &format!("sh -c 'sleep 30' {marker}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let short_timeout = Duration::from_millis(300);

        let start = std::time::Instant::now();
        let outcome = boundary::run_with_timeout(&mut cmd, short_timeout);
        let elapsed = start.elapsed();

        assert!(
            matches!(outcome, Determination::Undetermined(_)),
            "a timed-out invocation must fall back gracefully (Undetermined), matching the \
             `None` that gh_probe maps it to, not fabricate a Known result: {outcome:?}"
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "must return promptly on timeout, took {elapsed:?}"
        );
    }
}

//! P-branch: the fourth predicate of `fde stop-gate` (user ruling 2026-12-15
//! 「ゴールまで止まらない」, AI judgment D2/D3).
//!
//! A session that OWNS a committed branch whose tip is not an ancestor of
//! `main` has not reached its goal (the work is not integrated), so its stop
//! is blocked. Ownership, as `scripts/session-worktree-init.py` creates it:
//! the session's record `<drivers root>/session-worktrees/<fnv1a64(session)>.driver`
//! names the worktree path in `project`; the owned branch is the branch checked
//! out in that worktree.
//!
//! | observation | outcome |
//! |---|---|
//! | explicit user stop, no session id, no record, or the worktree directory is gone | silent allow (nothing owned) |
//! | branch tip is an ancestor of `main` | silent allow (merged) |
//! | branch tip is not an ancestor of `main` | **block**, naming the branch and the worktree |
//! | record unreadable / branch unreadable / `main` unresolvable | allow **with a systemMessage** naming the expected branch `session-<id8>` and the worktree path (D2: this axis does not block, never silent) |
//!
//! D3: pending `session-master` queue items are not consulted at all: they are
//! neither work that blocks nor a reason to lift a block.
//!
//! Reuses [`crate::p_condukt::Outcome`] (AllowSilent / Allow(msg) / Block) so
//! `stop_gate` can fold it in with `combine_condukt`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use harness_core::boundary;
use harness_core::verdict::Determination;
use serde_json::Value;

use crate::p_condukt::Outcome;

const GIT_TIMEOUT: Duration = Duration::from_secs(8);

/// `session_id.split("-")[0][:8]`, the name `session-worktree-init.py` uses.
pub fn id8(session: &str) -> String {
    session
        .split('-')
        .next()
        .unwrap_or("")
        .chars()
        .take(8)
        .collect()
}

/// The recorded worktree of `session`, `Ok(None)` when no record exists.
fn recorded_worktree(root: &Path, session: &str) -> Result<Option<PathBuf>, String> {
    let file = root.join("session-worktrees").join(format!(
        "{:016x}.driver",
        harness_core::hash::fnv1a64(session.as_bytes())
    ));
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read {}: {e}", file.display())),
    };
    let v: Value =
        serde_json::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", file.display()))?;
    match v.get("project").and_then(Value::as_str) {
        Some(p) if !p.trim().is_empty() => Ok(Some(PathBuf::from(p))),
        _ => Err(format!("{} has no usable `project`", file.display())),
    }
}

fn git(wt: &Path, args: &[&str]) -> Determination<boundary::CommandOutput> {
    let mut cmd = Command::new("git");
    harness_core::git_env::scrub(&mut cmd);
    cmd.current_dir(wt)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT)
}

fn checked_out_branch(wt: &Path) -> Result<String, String> {
    match git(wt, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        Determination::Known(out) => match out.stdout_on_success() {
            Determination::Known(t) if !t.trim().is_empty() => Ok(t.trim().to_owned()),
            Determination::Known(_) => Err("no branch is checked out (detached HEAD)".to_owned()),
            Determination::Undetermined(w) => Err(w.as_str().to_owned()),
        },
        Determination::Undetermined(w) => Err(w.as_str().to_owned()),
    }
}

/// `Ok(true)` merged into main, `Ok(false)` not merged, `Err` undeterminable.
fn merged_into_main(wt: &Path) -> Result<bool, String> {
    match git(
        wt,
        &["merge-base", "--is-ancestor", "HEAD", "refs/heads/main"],
    ) {
        Determination::Known(out) => match out.code() {
            0 => Ok(true),
            1 => Ok(false),
            c => Err(format!(
                "`git merge-base --is-ancestor` exited {c}: {}",
                out.stderr().trim()
            )),
        },
        Determination::Undetermined(w) => Err(w.as_str().to_owned()),
    }
}

/// Judge the owned-branch axis for one stop.
pub fn evaluate_at(root: &Path, session: Option<&str>, user_stop: bool) -> Outcome {
    let Some(session) = session.map(str::trim).filter(|s| !s.is_empty()) else {
        return Outcome::AllowSilent;
    };
    if user_stop {
        return Outcome::AllowSilent;
    }
    let expected = format!("session-{}", id8(session));
    let wt = match recorded_worktree(root, session) {
        Ok(Some(w)) => w,
        Ok(None) => return Outcome::AllowSilent,
        Err(why) => {
            return Outcome::Allow(format!(
                "fde stop-gate: could not determine whether this session owns an unmerged \
                 branch ({expected}); not blocking on that axis: {why}"
            ))
        }
    };
    if !wt.exists() {
        return Outcome::AllowSilent;
    }
    let undetermined = |why: String| {
        Outcome::Allow(format!(
            "fde stop-gate: could not determine whether branch {expected} (worktree {}) is \
             merged into main; not blocking on that axis: {why}",
            wt.display()
        ))
    };
    let branch = match checked_out_branch(&wt) {
        Ok(b) => b,
        Err(why) => return undetermined(why),
    };
    match merged_into_main(&wt) {
        Ok(true) => Outcome::AllowSilent,
        Ok(false) => Outcome::Block(format!(
            "fde stop-gate: this session owns branch {branch} (worktree {}), which has \
             commits not merged into main. The goal is not reached: merge it (or hand it to \
             the session-master queue and keep working on the backlog); a pending queue item \
             alone does not lift this block.",
            wt.display()
        )),
        Err(why) => undetermined(why),
    }
}

/// Judge the owned-branch axis against the real driver registry.
pub fn evaluate(session: Option<&str>, user_stop: bool) -> Outcome {
    let root = harness_core::config::base_dir("backlog").join("drivers");
    evaluate_at(&root, session, user_stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id8_matches_the_init_script() {
        assert_eq!(id8("a1b2c3d4-0000-4000-8000-000000000001"), "a1b2c3d4");
        assert_eq!(id8("abcdefghijkl-x"), "abcdefgh");
        assert_eq!(id8("short"), "short");
    }

    #[test]
    fn no_session_or_no_record_is_silent() {
        let d = std::env::temp_dir().join(format!("fde-pb-{}", std::process::id()));
        assert!(matches!(evaluate_at(&d, None, false), Outcome::AllowSilent));
        assert!(matches!(
            evaluate_at(&d, Some("s-1"), false),
            Outcome::AllowSilent
        ));
    }

    #[test]
    fn unreadable_record_is_a_visible_allow_not_silent() {
        let d = std::env::temp_dir().join(format!("fde-pb-bad-{}", std::process::id()));
        let wt = d.join("session-worktrees");
        std::fs::create_dir_all(&wt).unwrap();
        let f = wt.join(format!(
            "{:016x}.driver",
            harness_core::hash::fnv1a64(b"abcd1234-x")
        ));
        std::fs::write(&f, "not json").unwrap();
        let o = evaluate_at(&d, Some("abcd1234-x"), false);
        assert!(
            matches!(&o, Outcome::Allow(m) if m.contains("session-abcd1234")),
            "{o:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}

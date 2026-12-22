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
//! | branch tip is not an ancestor of `main` | **block**, naming the branch and the worktree; but while the Stop payload's `background_tasks` has >= 1 element (fde-stopgate-bg R1, ruling 2026-12-22 「動いている間は通知だけ」) an advisory `systemMessage` (background, no `decision`), recorded in the advisory ledger. The initial block returns once the work ends |
//! | record unreadable / branch unreadable / `main` unresolvable | allow **with a systemMessage** naming the expected branch `session-<id8>` and the worktree path (D2: this axis does not block, never silent) |
//!
//! Background tasks (fde-stopgate-bg R1, ruling 2026-12-22 「動いている間は通知だけ」):
//! while the Stop payload's `background_tasks` has >= 1 element, an unmerged
//! P-branch is an advisory `systemMessage` (no `decision`) instead of a block;
//! when the work ends the block returns. This applies only to the determined
//! unmerged case: when ownership cannot be determined the first stop still
//! blocks (初回 block), and only a `stop_hook_active` re-entry is a bounded allow.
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
///
/// Undeterminable ownership (record, branch or main unreadable) is fail-closed
/// (CLAUDE.md §3): the first stop BLOCKS; only a `stop_hook_active` re-entry is
/// allowed, visibly — the same bound as P-condukt's `block_undetermined_bounded`.
#[cfg(test)]
pub fn evaluate_at(
    root: &Path,
    session: Option<&str>,
    user_stop: bool,
    stop_hook_active: bool,
) -> Outcome {
    judge(root, session, user_stop, stop_hook_active, 0, &mut None)
}

/// Like [`evaluate_at`], with the number of running background tasks of the
/// Stop payload (fde-stopgate-bg R1). Only the determined "unmerged" arm
/// reacts to `background >= 1`: it becomes an advisory `Allow` and the owned
/// worktree is returned (for the advisory ledger). Every undeterminable path
/// is unchanged (first stop blocks, re-entry is a bounded allow).
pub fn evaluate_at_background(
    root: &Path,
    session: Option<&str>,
    user_stop: bool,
    stop_hook_active: bool,
    background: usize,
) -> (Outcome, Option<PathBuf>) {
    let mut advisory = None;
    let o = judge(
        root,
        session,
        user_stop,
        stop_hook_active,
        background,
        &mut advisory,
    );
    (o, advisory)
}

fn judge(
    root: &Path,
    session: Option<&str>,
    user_stop: bool,
    stop_hook_active: bool,
    background: usize,
    advisory: &mut Option<PathBuf>,
) -> Outcome {
    let Some(session) = session.map(str::trim).filter(|s| !s.is_empty()) else {
        return Outcome::AllowSilent;
    };
    if user_stop {
        return Outcome::AllowSilent;
    }
    let expected = format!("session-{}", id8(session));
    let bounded = |what: String| {
        if stop_hook_active {
            Outcome::Allow(format!(
                "fde stop-gate: {what}（判定不能のまま、再入のため通しました）"
            ))
        } else {
            Outcome::Block(format!(
                "fde stop-gate: {what}（判定不能）。これは「未 merge の branch が無い」という観測では\
                 ありません。原因を確認して解消してください。"
            ))
        }
    };
    let wt = match recorded_worktree(root, session) {
        Ok(Some(w)) => w,
        Ok(None) => return Outcome::AllowSilent,
        Err(why) => {
            return bounded(format!(
                "could not determine whether this session owns an unmerged branch \
                 ({expected}): {why}"
            ))
        }
    };
    if !wt.exists() {
        // Removing the worktree does not delete the branch: say so, visibly.
        return Outcome::Allow(format!(
            "fde stop-gate: the recorded worktree {} of branch {expected} no longer exists; \
             not blocking on that axis, but the branch may still hold unmerged commits.",
            wt.display()
        ));
    }
    let undetermined = |why: String| {
        bounded(format!(
            "could not determine whether branch {expected} (worktree {}) is merged into \
             main: {why}",
            wt.display()
        ))
    };
    let branch = match checked_out_branch(&wt) {
        Ok(b) => b,
        Err(why) => return undetermined(why),
    };
    match merged_into_main(&wt) {
        Ok(true) => Outcome::AllowSilent,
        Ok(false) if background > 0 => {
            *advisory = Some(wt.clone());
            Outcome::Allow(format!(
                "fde stop-gate: advisory only: {background} background task(s) are still \
                 running, so this stop is allowed although this session owns branch {branch} \
                 (worktree {}) with commits not merged into main. The goal is not reached \
                 until it is merged: when the background work ends, merge it.",
                wt.display()
            ))
        }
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
pub fn evaluate(
    session: Option<&str>,
    user_stop: bool,
    stop_hook_active: bool,
    background: usize,
) -> (Outcome, Option<PathBuf>) {
    let root = harness_core::config::base_dir("backlog").join("drivers");
    evaluate_at_background(&root, session, user_stop, stop_hook_active, background)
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
        assert!(matches!(
            evaluate_at(&d, None, false, false),
            Outcome::AllowSilent
        ));
        assert!(matches!(
            evaluate_at(&d, Some("s-1"), false, false),
            Outcome::AllowSilent
        ));
    }

    #[test]
    fn unreadable_record_blocks_first_stop_and_allows_visibly_on_reentry() {
        let d = std::env::temp_dir().join(format!("fde-pb-bad-{}", std::process::id()));
        let wt = d.join("session-worktrees");
        std::fs::create_dir_all(&wt).unwrap();
        let f = wt.join(format!(
            "{:016x}.driver",
            harness_core::hash::fnv1a64(b"abcd1234-x")
        ));
        std::fs::write(&f, "not json").unwrap();
        // SG-1: first stop (stop_hook_active=false) blocks, naming branch + 判定不能.
        let o = evaluate_at(&d, Some("abcd1234-x"), false, false);
        assert!(
            matches!(&o, Outcome::Block(m)
                if m.contains("session-abcd1234") && m.contains("判定不能")),
            "{o:?}"
        );
        // Re-entry: bounded allow with a visible message (not silent).
        let o = evaluate_at(&d, Some("abcd1234-x"), false, true);
        assert!(
            matches!(&o, Outcome::Allow(m) if m.contains("session-abcd1234")),
            "{o:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn removed_worktree_is_a_visible_allow_not_silent() {
        let d = std::env::temp_dir().join(format!("fde-pb-gone-{}", std::process::id()));
        let wt = d.join("session-worktrees");
        std::fs::create_dir_all(&wt).unwrap();
        let f = wt.join(format!(
            "{:016x}.driver",
            harness_core::hash::fnv1a64(b"abcd1234-x")
        ));
        let gone = d.join("no-such-worktree");
        std::fs::write(&f, format!("{{\"project\":\"{}\"}}", gone.display())).unwrap();
        for active in [false, true] {
            let o = evaluate_at(&d, Some("abcd1234-x"), false, active);
            assert!(
                matches!(&o, Outcome::Allow(m) if m.contains("session-abcd1234")),
                "stop_hook_active={active}: {o:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}

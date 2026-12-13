//! Read-only view of backlog's per-project driver liveness.
//!
//! autoflow's Stop hook auto-drives `/condukt` and `/backlog`. If that auto-loop
//! fires while a `/flow` or `/backlog` driver is already running the same
//! project's queue, the queue gets driven twice. autoflow therefore stands down
//! whenever another live session is driving the same project.
//!
//! `backlog lock status --project <p>` is the signal. It used to report only the
//! *exclusive* `~/.backlog/locks/<hash-of-project>.lock`, which `/flow` held for
//! its whole loop. `/flow` no longer takes that lock (holding it monopolised the
//! queue: a second session on the same project stood down entirely, even though
//! `backlog next --claim` already guarantees two drivers get disjoint tasks).
//! It now registers *non-exclusive* presence instead, and `lock status` reports
//! the union of the two — so the answer this module reads is unchanged in shape
//! and meaning, but can now describe 2+ simultaneous drivers via the `drivers`
//! array. Everything is still asked of the `backlog` binary rather than read off
//! disk, so the path/hash scheme lives in exactly one place.
//!
//! Liveness is per-project: two unrelated projects' loops may run concurrently,
//! so this asks "is a driver active for *my* project", not "anywhere".

use std::path::Path;
use std::process::Command;

use harness_core::verdict::Determination;

use super::backlog::{find_backlog_binary, repo_project_path};

/// Whether another live session is currently driving the queue for the project
/// rooted at `cwd`.
///
/// * `Known(true)` — `backlog lock status` positively reported a live driver.
///   The caller stands down silently: that is an observation, not a guess.
/// * `Known(false)` — positively observed idle (`none`, or only a stale
///   holder/registration), or `backlog` observably not installed (no queue, no
///   registry, no `/flow` driver to collide with).
/// * `Undetermined` — every failure to observe: the plugin-cache scan could not
///   tell whether backlog is installed, `backlog` could not be spawned, exited
///   non-zero, printed output that cannot be interpreted, or explicitly reported
///   that it could not read its own registry.
///
/// `Undetermined` used to collapse into `true`, and the caller then stood down
/// *silently* — stdout empty, exit 0, which Claude Code reads as "allow the
/// stop", byte-identical to a clean pass. The user ruled that a fail-open, so
/// the third answer is now returned to the caller, which surfaces it (a block,
/// bounded by `stop_hook_active`) instead of picking a side quietly.
pub fn backlog_driver_active(cwd: &Path) -> Determination<bool> {
    match lock_status_stdout(cwd) {
        Determination::Known(None) => Determination::Known(false),
        Determination::Known(Some(stdout)) => driver_active_from_status(&stdout),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Run `backlog lock status --project <p>` for `cwd`'s project.
///
/// `Known(None)` is the observation that backlog is not installed;
/// `Known(Some(stdout))` is the stdout of a run that exited 0; anything else
/// (an undeterminable install, a spawn failure, a non-zero exit) is
/// `Undetermined`. The exit status is part of the answer: a checker that
/// failed is not a checker that reported "idle".
fn lock_status_stdout(cwd: &Path) -> Determination<Option<String>> {
    let binary = match find_backlog_binary() {
        Determination::Known(Some(b)) => b,
        Determination::Known(None) => return Determination::Known(None),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let project = repo_project_path(cwd);
    match Command::new(&binary)
        .args(["lock", "status", "--project", &project])
        .output()
    {
        Ok(out) if out.status.success() => {
            Determination::Known(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
        }
        Ok(out) => Determination::undetermined(format!(
            "`backlog lock status --project {project}` が失敗しました ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Err(e) => Determination::undetermined(format!(
            "`backlog lock status` を起動できませんでした ({}): {e}",
            binary.display()
        )),
    }
}

/// Interpret `backlog lock status --project <p>` stdout.
///
/// * `none` → `Known(false)`. This is the ONLY bare output that means "free":
///   backlog prints it as a positive observation, never as a fallback.
/// * a JSON object with a truthy `stale` field → only a dead holder or dead
///   registration remains → `Known(false)`.
/// * the explicit `{"undetermined": true, ...}` object backlog emits when it
///   could not read its registry → `Undetermined` (backlog itself says it does
///   not know; reading that as either answer would be a guess).
/// * any other JSON object → a live driver → `Known(true)` (an exclusive lock
///   holder or one-or-more registered drivers).
/// * anything else (empty, non-JSON, JSON that is not an object) →
///   `Undetermined`.
///
/// `daily` carries a parser for the same CLI contract.
fn driver_active_from_status(stdout: &str) -> Determination<bool> {
    let trimmed = stdout.trim();
    if trimmed == "none" {
        return Determination::Known(false);
    }
    let v = match parse_status_json(stdout) {
        Some(v) if v.is_object() => v,
        _ => {
            return Determination::undetermined(format!(
                "`backlog lock status` の出力を解釈できません: {:?}",
                truncate(trimmed)
            ))
        }
    };
    if v.get("undetermined").and_then(|u| u.as_bool()) == Some(true) {
        return Determination::undetermined(format!(
            "backlog が driver の登録状況を判定できないと報告しました: {}",
            v.get("reason")
                .and_then(|r| r.as_str())
                .unwrap_or("(理由なし)")
        ));
    }
    Determination::Known(!v.get("stale").and_then(|s| s.as_bool()).unwrap_or(false))
}

fn truncate(s: &str) -> String {
    s.chars().take(200).collect()
}

/// Parse `backlog lock status` stdout into JSON, or `None` for
/// `none`/empty/unparseable output. Callers decide what `None` means.
fn parse_status_json(stdout: &str) -> Option<serde_json::Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() || trimmed == "none" {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

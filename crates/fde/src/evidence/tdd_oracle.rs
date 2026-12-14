//! `fde evidence green --tdd-task TASK`: after the GREEN CMD passed and before
//! anything is recorded, ask `tdd oracle --task TASK` (run in the target root)
//! whether the tdd evidence for TASK holds. fde's ledger stays the only
//! record; tdd is an engine fde refers to (DESIGN-fde-stage3-flow-integration
//! D1 / D-6).
//!
//! Answers: exit 0 = clean; exit 1 = violation (nothing recorded); anything
//! else (exit 2, other nonzero, a signal, a missing or unspawnable binary) =
//! undetermined, which resolves restrictively (fde exit 2, nothing recorded).
//! This runs outside the CMD sandbox and never touches HEAD; the HEAD guard
//! around the CMD is unchanged.

use std::path::Path;
use std::process::Command;

use harness_core::verdict::{Determination, Verdict};

use super::Kind;

/// fde-t16 R4: `--tdd-task` on a PASS or RED (any value, the empty string
/// included) is a misuse, refused (exit 1) before CMD runs; silently ignoring
/// it would hide the mistake. `None` for GREEN or no flag.
pub(super) fn reject_non_green(kind: Kind, task: Option<&str>, req: &str) -> Option<Verdict> {
    task?;
    if kind == Kind::Green {
        return None;
    }
    Some(Verdict::violation(format!(
        "{} not recorded for {req}: --tdd-task is accepted only on `fde evidence green` \
         (the tdd oracle confirms a GREEN); drop --tdd-task, or record the GREEN with it",
        kind.label()
    )))
}

/// The refusing verdict, or `None` when no check is due (not a GREEN, no
/// `--tdd-task`) or tdd confirmed TASK. Runs outside the CMD sandbox; cannot
/// move the HEAD that was observed around the CMD.
pub(super) fn gate(kind: Kind, task: Option<&str>, root: &Path, req: &str) -> Option<Verdict> {
    let (Kind::Green, Some(task)) = (kind, task) else {
        return None;
    };
    match check(task, root, req, kind.label()) {
        Verdict::Clean(_) => None,
        other => Some(other),
    }
}

/// The value the ledger row carries: only a GREEN records its task.
pub(super) fn row(kind: Kind, task: Option<&str>) -> Option<String> {
    task.filter(|_| kind == Kind::Green)
        .map(|t| t.trim().to_owned())
}

/// `Clean` when tdd confirms TASK; otherwise the refusing verdict.
fn check(task: &str, root: &Path, req: &str, label: &str) -> Verdict {
    if task.trim().is_empty() {
        return Verdict::undetermined(format!(
            "{label} not recorded for {req}: --tdd-task is empty; the tdd task cannot be determined"
        ));
    }
    let bin = match harness_core::plugin_bin::resolve("tdd") {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => {
            return Verdict::undetermined(format!(
                "{label} not recorded for {req}: --tdd-task {task:?} needs `tdd`, which is neither \
                 in the plugin cache nor on PATH"
            ))
        }
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "{label} not recorded for {req}: the `tdd` binary cannot be resolved: {}",
                why.as_str()
            ))
        }
    };
    let out = match Command::new(&bin)
        .args(["oracle", "--task", task])
        .current_dir(root)
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            return Verdict::undetermined(format!(
                "{label} not recorded for {req}: `tdd oracle --task {task}` could not be run: {e}"
            ))
        }
    };
    let tail = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    match out.status.code() {
        Some(0) => Verdict::from_findings(Vec::new()),
        Some(1) => Verdict::violation(format!(
            "refused: {label} not recorded for {req}: `tdd oracle --task {task}` exited 1 \
             (the tdd evidence for {task:?} does not hold). {} {}",
            tail(&out.stdout),
            tail(&out.stderr)
        )),
        other => Verdict::undetermined(format!(
            "{label} not recorded for {req}: `tdd oracle --task {task}` ended {} (not a clean \
             0 or a definite 1); undeterminable, so nothing is recorded. {}",
            other.map_or_else(
                || "abnormally (signal)".to_owned(),
                |c| format!("with exit {c}")
            ),
            tail(&out.stderr)
        )),
    }
}

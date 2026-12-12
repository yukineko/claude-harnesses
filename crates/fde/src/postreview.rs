//! The completion review entry (spec fde-delegate-all R7/R8).
//!
//! The final confirmation (`同意する`) is abolished: a delegated target that is
//! RED -> GREEN everywhere is complete, and the human reviews afterwards. The
//! "afterwards" has a place: one `overwatch record-finding` entry (source
//! `fde-deliver`, finding-id = the spec fingerprint, verdict `unverified`)
//! carrying the assumptions, the verifier's findings, the unresolved /
//! undetermined items and the rationale.
//!
//! The entry is recorded at the FIRST of: `fde report` first reaching exit 0,
//! a delegated push-grant for the repo ([`record_on_push_grant`]), or
//! `fde deliver`. Once per fingerprint: the state file
//! `review-entry.json` names the fingerprint whose entry overwatch confirmed
//! (`recorded == true`, parsed strictly). A failed attempt writes nothing, so
//! the next trigger retries.
//!
//! `fde deliver` also leaves a `delivered-<fingerprint>` symlink to the
//! directory holding the three documents. The model may run `fde forget` only
//! when that link resolves to the three documents and the entry is recorded
//! for the current spec fingerprint ([`forget_ready`]).
//!
//! The merge block for an undetermined item is prose-only (a SKILL.md rule);
//! no code enforces it. The entry says so.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use harness_core::verdict::Determination;
use serde_json::{json, Value};

use crate::target::ResolvedTarget;
use crate::{evidence, git, state};

/// State file: the spec fingerprint whose review entry is recorded.
pub const ENTRY_FILE: &str = "review-entry.json";
/// State entry prefix: `delivered-<spec fingerprint>` is a SYMLINK to the
/// directory `fde deliver` wrote the documents into. A symlink, not a file:
/// `fde deliver` must leave the state directory's file contents byte for byte
/// unchanged (deliver_placement.rs, whose snapshot compares regular files), and
/// the link also says where the documents are, so a removed / emptied
/// directory (a dangling or incomplete link) reads as "not delivered".
pub const DELIVERED_PREFIX: &str = "delivered-";
/// The `--source` of the entry.
pub const SOURCE: &str = "fde-deliver";
/// The documents `fde deliver` writes.
const DOCUMENTS: [&str; 3] = ["test-spec.md", "test-report.md", "traceability.csv"];

fn file(state_dir: &Path, key: &str, name: &str) -> PathBuf {
    state::target_dir(state_dir, key).join(name)
}

fn read_fp(path: &Path, field: &str) -> Option<(String, Value)> {
    let bytes = std::fs::read(path).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let fp = v.get(field)?.as_str()?.to_owned();
    Some((fp, v))
}

/// The fingerprint whose entry is recorded for `key`, when the state file is
/// readable. An unreadable / corrupt file is `None` (= not recorded).
pub fn recorded_fingerprint(state_dir: &Path, key: &str) -> Option<String> {
    read_fp(&file(state_dir, key, ENTRY_FILE), "fingerprint").map(|(f, _)| f)
}

/// Whether the entry for `fingerprint` is recorded.
pub fn is_recorded(state_dir: &Path, key: &str, fingerprint: &str) -> bool {
    recorded_fingerprint(state_dir, key).as_deref() == Some(fingerprint)
}

/// Record `fde deliver` having written the documents into `out` (replaces an
/// earlier link for the same fingerprint).
pub fn mark_delivered(
    state_dir: &Path,
    key: &str,
    fingerprint: &str,
    out: &Path,
) -> Result<(), String> {
    let link = file(state_dir, key, &format!("{DELIVERED_PREFIX}{fingerprint}"));
    match std::fs::remove_file(&link) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot replace {}: {e}", link.display())),
    }
    std::os::unix::fs::symlink(out, &link)
        .map_err(|e| format!("cannot record the delivery at {}: {e}", link.display()))
}

/// Whether the model may run `fde forget` on this target: the documents were
/// delivered for the current fingerprint, still exist, and the review entry
/// is recorded. `Known(Some(why))` is a determined no.
pub fn forget_ready(target: &ResolvedTarget, state_dir: &Path) -> Determination<Option<String>> {
    // The same judgement `fde report` prints: an undeterminable report (e.g.
    // an unreadable env-runs.json) is undetermined, a finished one is needed.
    match evidence::report(target, state_dir) {
        Determination::Known(r) => match r.verdict {
            harness_core::verdict::Verdict::Clean(_) => {}
            harness_core::verdict::Verdict::Violation(why) => {
                return Determination::known(Some(why.to_string()))
            }
            harness_core::verdict::Verdict::Undetermined(why) => {
                return Determination::undetermined(why.to_string())
            }
        },
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    let view = match evidence::delivery_view(target, state_dir) {
        Determination::Known(v) => v,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if view.spec.delegated.is_none() {
        return Determination::known(Some(
            "a human-ratified target has no review entry (only a delegated ratification does)"
                .to_owned(),
        ));
    }
    let fp = &view.spec.fingerprint;
    let link = file(
        state_dir,
        &target.state_key,
        &format!("{DELIVERED_PREFIX}{fp}"),
    );
    let docs_ok = match std::fs::read_link(&link) {
        Ok(out) => DOCUMENTS.iter().all(|n| out.join(n).is_file()),
        // No link (or an unreadable one): not delivered, the restrictive side.
        Err(_) => false,
    };
    if !docs_ok {
        return Determination::known(Some(
            "`fde deliver` has not written the documents for the current spec (or they are gone)"
                .to_owned(),
        ));
    }
    if !is_recorded(state_dir, &target.state_key, fp) {
        return Determination::known(Some(
            "the completion review entry is not recorded for the current spec".to_owned(),
        ));
    }
    Determination::known(None)
}

/// Strict parse of `overwatch record-finding` stdout: exactly the JSON value
/// `recorded: true`. Anything else (false, missing key, non-JSON) is an error.
fn parse_recorded(stdout: &[u8]) -> Result<(), String> {
    let v: Value = serde_json::from_slice(stdout)
        .map_err(|e| format!("overwatch printed non-JSON output ({e})"))?;
    match v.get("recorded") {
        Some(Value::Bool(true)) => Ok(()),
        Some(Value::Bool(false)) => Err(format!(
            "overwatch did not record the entry (recorded:false): {v}"
        )),
        _ => Err(format!("overwatch output has no `recorded: true`: {v}")),
    }
}

/// The main worktree of the repo containing `root` (overwatch stores per main
/// worktree).
fn main_worktree(root: &Path, mk_git: git::GitCmd) -> Result<PathBuf, String> {
    match git::common_dir_with(root, mk_git) {
        Determination::Known(c) => c
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("git common dir {} has no parent", c.display())),
        Determination::Undetermined(why) => Err(why.to_string()),
    }
}

/// Record the review entry of `target` unless it is already recorded for the
/// current fingerprint. `Ok(true)` = newly recorded, `Ok(false)` = already
/// recorded or nothing to record (a human-ratified target). `Err` = it could
/// not be recorded (never remembered as done).
pub fn ensure_recorded(target: &ResolvedTarget, state_dir: &Path) -> Result<bool, String> {
    ensure_recorded_with(target, state_dir, git::path_git, path_overwatch)
}

/// `overwatch` resolved through PATH (every caller except the delegated
/// push-grant flow).
pub fn path_overwatch() -> Result<Command, String> {
    Ok(Command::new("overwatch"))
}

/// [`ensure_recorded`] with explicit spawners for git and overwatch (the
/// delegated push-grant flow passes its trusted, environment-cleared ones).
pub fn ensure_recorded_with(
    target: &ResolvedTarget,
    state_dir: &Path,
    mk_git: git::GitCmd,
    mk_overwatch: git::GitCmd,
) -> Result<bool, String> {
    let view = match evidence::delivery_view_with(target, state_dir, mk_git) {
        Determination::Known(v) => v,
        Determination::Undetermined(why) => return Err(why.to_string()),
    };
    let spec = &view.spec;
    let Some(d) = &spec.delegated else {
        return Ok(false);
    };
    if is_recorded(state_dir, &target.state_key, &spec.fingerprint) {
        return Ok(false);
    }
    let grounds =
        crate::delegate::grounds(state_dir, &target.state_key, &spec.path, &spec.bytes, d);
    let grounds = match grounds {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return Err(why.to_string()),
    };
    let summary = format!(
        "fde completed {} (spec {}, delegated ratification, author {}, verifier {} — verifier \
         identity self-declared). Assumptions: {}. Verifier findings, unresolved / undetermined \
         items and rationale follow. Note: the merge block for an undetermined item is \
         prose-only (a SKILL.md rule); no code enforces it.",
        target.root.display(),
        spec.fingerprint,
        d.author,
        d.verifier,
        d.assumption_count
    );
    let rationale = format!("{}\n{}", d.rationale, grounds);
    let cwd = main_worktree(&target.root, mk_git)?;
    let out = mk_overwatch()?
        .current_dir(&cwd)
        .args([
            "record-finding",
            "--finding-id",
            &spec.fingerprint,
            "--source",
            SOURCE,
            "--summary",
            &summary,
            "--rationale",
            &rationale,
            "--verdict",
            "unverified",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run overwatch record-finding: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "overwatch record-finding exited with {}",
            out.status
        ));
    }
    parse_recorded(&out.stdout)?;
    let body = serde_json::to_vec_pretty(
        &json!({"fingerprint": spec.fingerprint, "finding_id": spec.fingerprint}),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(file(state_dir, &target.state_key, ENTRY_FILE), body)
        .map_err(|e| format!("cannot write {ENTRY_FILE}: {e}"))?;
    Ok(true)
}

/// Entry point for a delegated push-grant (`fde push-grant --delegated`): record
/// the review entry for the target of the repo containing `repo` when its
/// `fde report` is exit 0 (clean) and no entry exists yet for its fingerprint.
/// `Err` means the entry could not be recorded: the caller must exit 2 and
/// write no grant. This includes a target that cannot be resolved from `repo`
/// (undeterminable is never "nothing to record"). A resolved target whose
/// report is not clean has nothing to record (`Ok(false)`).
pub fn record_on_push_grant(
    repo: &Path,
    state_dir: &Path,
    mk_git: git::GitCmd,
    mk_overwatch: git::GitCmd,
) -> Result<bool, String> {
    let target = match crate::target::resolve_with(None, repo, mk_git) {
        Determination::Known(t) => t,
        // Cannot tell which target the repo is: not "nothing to record" but
        // undeterminable, so the grant is refused (CLAUDE.md section 3, R5/R8).
        Determination::Undetermined(why) => {
            return Err(format!(
                "the target of the repo could not be resolved: {why}"
            ))
        }
    };
    match evidence::report_with(&target, state_dir, mk_git) {
        Determination::Known(r) => {
            if !matches!(r.verdict, harness_core::verdict::Verdict::Clean(_)) {
                return Ok(false);
            }
        }
        Determination::Undetermined(why) => return Err(why.to_string()),
    }
    ensure_recorded_with(&target, state_dir, mk_git, mk_overwatch)
}

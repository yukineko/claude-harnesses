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
//! `fde deliver`. Once per fingerprint + ratification epoch (rulings F20b,
//! 2026-12-13): the state file `review-entry.json` names the fingerprint and
//! the epoch whose entry overwatch confirmed (`recorded == true`, parsed
//! strictly). The epoch is the target HEAD the ratification was taken at
//! ([`epoch_of`]): re-ratifying the same spec bytes at another HEAD discards
//! the evidence (change.rs), so it is a new epoch and records a new entry. A
//! state file without an `epoch` (older) does not count: it records again. A
//! failed attempt writes nothing, so the next trigger retries. If recording
//! fails when `fde report` would exit 0, the report prints its text and exits
//! 2 (ruling F22).
//!
//! A halted run (ruling F20a): `fde report` on a ratified delegated target
//! with an undetermined requirement records one `stopped` entry
//! ([`ensure_stopped_recorded`]; same source, finding-id `<fingerprint>:stopped`,
//! state file `review-stopped.json`, once per fingerprint + epoch). The exit
//! code stays non-zero. The epoch definition (ratified HEAD), the finding-id
//! and the state-file name are AI-decided details under the user ruling.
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

/// The ratification epoch of a spec: the target HEAD the ratification was
/// taken at. Re-ratifying the same spec bytes at another HEAD discards all
/// evidence (change.rs), i.e. starts a new epoch. A legacy ratification has no
/// recorded HEAD, so no epoch: `Err` (undeterminable, never a default).
pub fn epoch_of(p: &crate::ratify::Provenance) -> Result<String, String> {
    match p {
        crate::ratify::Provenance::Recorded { head, .. } => Ok(head.clone()),
        crate::ratify::Provenance::Legacy => {
            Err("the ratification records no HEAD, so its epoch cannot be determined".to_owned())
        }
    }
}

/// Whether the entry for `fingerprint` in epoch `epoch` is recorded. The key is
/// fingerprint + epoch; a state file without an `epoch` (written before the
/// epoch key) does NOT count: the restrictive side, it records again.
pub fn is_recorded(state_dir: &Path, key: &str, fingerprint: &str, epoch: &str) -> bool {
    read_fp(&file(state_dir, key, ENTRY_FILE), "fingerprint").is_some_and(|(f, v)| {
        f == fingerprint && v.get("epoch").and_then(Value::as_str) == Some(epoch)
    })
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
    let epoch = match epoch_of(&view.spec.provenance) {
        Ok(e) => e,
        Err(why) => return Determination::undetermined(why),
    };
    if !is_recorded(state_dir, &target.state_key, fp, &epoch) {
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

/// `overwatch` resolved through [`harness_core::plugin_bin::resolve`] (plugin
/// cache first, `$PATH` second; every caller except the delegated push-grant
/// flow). "Not installed" and "could not look" are both `Err`, never a command.
pub fn path_overwatch() -> Result<Command, String> {
    use harness_core::verdict::Determination;
    match harness_core::plugin_bin::resolve("overwatch") {
        Determination::Known(Some(p)) => Ok(Command::new(p)),
        Determination::Known(None) => {
            Err("cannot locate overwatch: not in the plugin cache and not on $PATH".to_owned())
        }
        Determination::Undetermined(why) => {
            Err(format!("cannot locate overwatch: {}", why.as_str()))
        }
    }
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
    let epoch = epoch_of(&spec.provenance)?;
    if is_recorded(state_dir, &target.state_key, &spec.fingerprint, &epoch) {
        return Ok(false);
    }
    let grounds =
        crate::delegate::grounds(state_dir, &target.state_key, &spec.path, &spec.bytes, d);
    let grounds = match grounds {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return Err(why.to_string()),
    };
    // fde-t22 R3: the entry names the imported (self-declared) records.
    let mut total = 0usize;
    let mut per_req: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (id, recs) in &view.reqs {
        let from: Vec<(String, String)> = recs
            .iter()
            .filter_map(|r| Some((r.imported_os.clone()?, r.imported_host.clone()?)))
            .collect();
        total += from.len();
        if !from.is_empty() {
            per_req.push((id.clone(), from));
        }
    }
    let imported = evidence::imported_section(&per_req, total)
        .map(|s| format!(" {s}"))
        .unwrap_or_default();
    // fde-t15 R3: the entry names the regression guards (complete on a PASS).
    let guards = match crate::kind::guards_of(&spec.path, &spec.bytes) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return Err(why.to_string()),
    };
    let guard_note = if guards.is_empty() {
        String::new()
    } else {
        let ids: Vec<&str> = guards.iter().map(String::as_str).collect();
        format!(" 回帰ガード（PASS で完了）: {}.", ids.join(", "))
    };
    // fde-t11 R2: a spec without a task type is not passed silently.
    let smoke_note = match evidence::review_line(state_dir, &target.state_key, spec) {
        Determination::Known(Some(l)) => format!(" {l}."),
        Determination::Known(None) => String::new(),
        Determination::Undetermined(why) => return Err(why.to_string()),
    };
    let summary = format!(
        "fde completed {} (spec {}, delegated ratification, author {}, verifier {} — verifier \
         identity self-declared). Assumptions: {}. Verifier findings, unresolved / undetermined \
         items and rationale follow. Note: the merge block for an undetermined item is \
         prose-only (a SKILL.md rule); no code enforces it.{imported}{guard_note}{smoke_note}",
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
        &json!({"fingerprint": spec.fingerprint, "epoch": epoch, "finding_id": spec.fingerprint}),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(file(state_dir, &target.state_key, ENTRY_FILE), body)
        .map_err(|e| format!("cannot write {ENTRY_FILE}: {e}"))?;
    Ok(true)
}

/// State file: the fingerprint + epoch whose `stopped` entry is recorded.
pub const STOPPED_FILE: &str = "review-stopped.json";

/// Record the `stopped` review entry of a halted delegated run (ruling F20a):
/// `fde report` on a ratified delegated target with an undetermined
/// requirement. One entry per fingerprint + epoch (the state file
/// [`STOPPED_FILE`], same key as the completion entry); a failed attempt
/// writes nothing, so the next report retries. `Ok(true)` = recorded now,
/// `Ok(false)` = already recorded in this epoch.
pub fn ensure_stopped_recorded(
    target: &ResolvedTarget,
    state_dir: &Path,
    stopped: &evidence::Stopped,
) -> Result<bool, String> {
    ensure_stopped_recorded_with(target, state_dir, stopped, git::path_git, path_overwatch)
}

/// [`ensure_stopped_recorded`] with explicit spawners for git and overwatch.
pub fn ensure_stopped_recorded_with(
    target: &ResolvedTarget,
    state_dir: &Path,
    stopped: &evidence::Stopped,
    mk_git: git::GitCmd,
    mk_overwatch: git::GitCmd,
) -> Result<bool, String> {
    let path = file(state_dir, &target.state_key, STOPPED_FILE);
    let done = read_fp(&path, "fingerprint").is_some_and(|(f, v)| {
        f == stopped.fingerprint
            && v.get("epoch").and_then(Value::as_str) == Some(stopped.epoch.as_str())
    });
    if done {
        return Ok(false);
    }
    let items: Vec<String> = stopped
        .undetermined
        .iter()
        .map(|(id, why)| format!("{id}: undetermined: {why}"))
        .collect();
    let d = &stopped.delegated;
    let summary = format!(
        "fde stopped {} (spec {}, delegated ratification, author {}, verifier {}): the run is \
         stopped, not complete; undetermined requirement(s): {}",
        target.root.display(),
        stopped.fingerprint,
        d.author,
        d.verifier,
        items.join("; ")
    );
    let rationale = format!(
        "stopped on an undetermined item; a human decides how to continue. {}",
        d.rationale
    );
    let cwd = main_worktree(&target.root, mk_git)?;
    let out = mk_overwatch()?
        .current_dir(&cwd)
        .args([
            "record-finding",
            "--finding-id",
            &format!("{}:stopped", stopped.fingerprint),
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
        &json!({"fingerprint": stopped.fingerprint, "epoch": stopped.epoch}),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(&path, body).map_err(|e| format!("cannot write {STOPPED_FILE}: {e}"))?;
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

//! Charter-refill record (user ruling 2026-12-28): a /fde:loop driver that has drained its queue
//! must refill from the charter before its stop is allowed, and a charter compass says is not
//! clear is re-carved by the loop itself (no Ask).
//!
//! The record is `<state dir>/charter-refill/<session id>.json`,
//! `{"result": "produced"|"nothing_to_refill"|"needs_recarve"|"recarved"|"undetermined",
//! "charter": "clear"|"not_clear"}`. It is written by `fde spec refill --record` (fde itself, so the
//! model never writes the state dir) and read by the P-driver stop predicate only when the queue
//! is empty ([`judge`]). Missing, unreadable, unparsable or unknown content is a block (fail
//! closed). A `produced` / `nothing_to_refill`+clear record also carries `store_fingerprint`
//! (SHA-256 of tasks.toml ++ wants.toml); a mismatch, absence or unreadable store is stale -> block.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

const DIR: &str = "charter-refill";

/// Where the record for `session` lives; `None` when the id cannot be a file name.
pub fn record_path(state: &Path, session: &str) -> Option<PathBuf> {
    let ok = !session.is_empty()
        && session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then(|| state.join(DIR).join(format!("{session}.json")))
}

fn must_refill(why: &str) -> String {
    format!(
        "no charter refill was recorded for this session ({why}). The queue is empty, so refill from \
         the charter now (/fde:loop 3-1b): run `fde spec refill --record`; if the charter is not \
         clear, re-carve it yourself in a linked worktree via compass, record `fde decide`, and \
         refill again"
    )
}

/// `Ok(())` when the stop of an empty-queue driver may proceed; `Err(reason)` is a block reason.
pub fn judge(state: &Path, project: &Path, session: &str) -> Result<(), String> {
    let Some(path) = record_path(state, session) else {
        return Err(must_refill("the session id is not usable as a record name"));
    };
    let text = std::fs::read_to_string(&path)
        .map_err(|e| must_refill(&format!("cannot read {}: {e}", path.display())))?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| must_refill(&format!("{} is not JSON: {e}", path.display())))?;
    let result = v.get("result").and_then(Value::as_str);
    let charter = v.get("charter").and_then(Value::as_str);
    match (result, charter) {
        (Some("produced"), _) | (Some("nothing_to_refill"), Some("clear")) => {
            fresh(project, v.get("store_fingerprint").and_then(Value::as_str))
        }
        (Some("nothing_to_refill"), Some("not_clear")) | (Some("needs_recarve"), _) => Err(
            "the charter is not clear (compass): re-carve it yourself now: in a linked worktree \
             carve the charter via compass, record the choice with `fde decide`, merge, then refill \
             from the charter again with `fde spec refill --record`"
                .to_owned(),
        ),
        (Some("recarved"), _) => Err(
            "the charter was re-carved but the refill from it has not been redone: run \
             `fde spec refill --record` and queue what it proposes"
                .to_owned(),
        ),
        (Some("undetermined"), _) => Err(must_refill(
            "the last charter refill was undetermined (fde spec refill or compass could not be read)",
        )),
        _ => Err(must_refill(&format!(
            "{} has an unknown result/charter pair",
            path.display()
        ))),
    }
}

/// Lowercase hex SHA-256 of `<project>/.backlog/tasks.toml` bytes then `wants.toml` bytes (a
/// missing file counts as empty; any other read error is `Err`, never an empty hash).
pub fn store_fingerprint(project: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for n in ["tasks.toml", "wants.toml"] {
        let p = project.join(".backlog").join(n);
        match std::fs::read(&p) {
            Ok(b) => h.update(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot read {}: {e}", p.display())),
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The record is only good for the queue/wants store it was written against.
fn fresh(project: &Path, recorded: Option<&str>) -> Result<(), String> {
    let stale = |why: String| {
        Err(format!(
            "the charter refill record is stale ({why}): the queue was refilled/changed after it \
             was written, so refill from the charter again with `fde spec refill --record`"
        ))
    };
    let Some(rec) = recorded else {
        return stale("it has no store_fingerprint".to_owned());
    };
    match store_fingerprint(project) {
        Ok(now) if now == rec => Ok(()),
        Ok(_) => stale("tasks.toml/wants.toml changed since it was written".to_owned()),
        Err(e) => stale(format!("the store fingerprint cannot be recomputed: {e}")),
    }
}

/// `compass evaluate` -> clear / not clear; `Err` = could not be determined.
pub fn charter_clear(root: &Path) -> Result<bool, String> {
    let exe = crate::intake::writeback::find("compass")?;
    let out = crate::intake::writeback::exec(&exe, &["evaluate"], Some(root))?;
    let v: Value = serde_json::from_str(&out.stdout)
        .map_err(|e| format!("`compass evaluate` printed no JSON: {e}"))?;
    let status = v
        .get("status")
        .and_then(Value::as_str)
        .ok_or("`compass evaluate` printed no status")?;
    let open = v
        .get("open_questions")
        .and_then(Value::as_array)
        .ok_or("`compass evaluate` printed no open_questions array")?;
    Ok(status == "resolved" && open.is_empty())
}

/// Write the record atomically (temp file + rename).
pub fn write(
    state: &Path,
    project: &Path,
    session: &str,
    result: &str,
    charter: &str,
) -> Result<(), String> {
    let fp = store_fingerprint(project)?;
    let path = record_path(state, session)
        .ok_or_else(|| format!("session id {session:?} is not usable as a record name"))?;
    let dir = path.parent().ok_or("record path has no parent")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{session}.tmp"));
    let body = json!({"result": result, "charter": charter, "store_fingerprint": fp}).to_string();
    std::fs::write(&tmp, body).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

//! Rank check for `next --claim --id` (backlog 33a86b1b): p0 > p1 > want > p2 >
//! untagged. Naming a task while something of a higher rank is claimable is
//! refused; `--out-of-order <reason>` allows it and records the jump in an
//! append-only file beside the claim ledger:
//! `~/.backlog/claims/<project-slug>.out-of-order.jsonl`. Anything that cannot
//! be determined refuses, with or without the flag.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};

use crate::store::row_identity::{self, RowRepo};
use crate::{ask, claim_ledger, claim_recheck, live_lease_view, store, task, wants};

const REFUSED: &str = "backlog next --claim REFUSED (nothing was claimed)";

/// The named claim being judged.
pub(crate) struct Named<'a> {
    pub tasks_path: &'a Path,
    pub id: &'a str,
    pub tag: Option<&'a str>,
    pub project: Option<&'a str>,
    pub identity: &'a str,
    pub session_id: Option<&'a str>,
    pub store_root: Option<&'a Path>,
}

/// A recorded jump over higher-ranked items.
pub(crate) struct Jump {
    path: PathBuf,
    task_id: String,
    session_id: Option<String>,
    reason: String,
    skipped: Vec<String>,
}

impl Jump {
    /// The `out_of_order` value of the claimed task's JSON.
    pub(crate) fn json(&self) -> serde_json::Value {
        serde_json::json!({ "reason": self.reason, "skipped": self.skipped })
    }

    /// The claim did not happen after the jump was recorded: say so in the
    /// record (appended, never rewritten).
    pub(crate) fn not_claimed(&self) {
        let line = serde_json::json!({
            "event": "not_claimed",
            "task_id": self.task_id,
            "session_id": self.session_id,
        });
        if let Err(e) = append(&self.path, line) {
            eprintln!(
                "backlog next --claim: WARNING: {} was not claimed, but that could not be \
                 appended to {} ({e})",
                self.task_id,
                self.path.display()
            );
        }
    }
}

/// `Err` = refused. `Ok(Some)` = the jump was recorded and the claim may go on.
/// `Ok(None)` = nothing higher to jump over (or the named task is not claimable
/// anyway, which the claim itself refuses).
///
/// The record is written BEFORE the claim, so no jump is ever claimed without
/// one.
pub(crate) fn check(
    n: &Named<'_>,
    in_scope: impl Fn(&str) -> bool,
    reason: Option<&str>,
) -> Result<Option<Jump>> {
    let skipped = higher(n, in_scope)?;
    if skipped.is_empty() {
        return Ok(None);
    }
    let Some(reason) = reason else {
        bail!(
            "{REFUSED}: {} is not next in rank (p0 > p1 > want > p2 > untagged). Claimable \
             items ranked higher: {}. Take those first, or pass --out-of-order <reason> (the \
             reason is recorded).",
            n.id,
            skipped.join(", ")
        );
    };
    let jump = Jump {
        path: claim_ledger::out_of_order_path(n.identity),
        task_id: n.id.to_string(),
        session_id: n.session_id.map(str::to_string),
        reason: reason.to_string(),
        skipped,
    };
    let line = serde_json::json!({
        "event": "out_of_order",
        "task_id": jump.task_id,
        "reason": jump.reason,
        "skipped": jump.skipped,
        "session_id": jump.session_id,
    });
    append(&jump.path, line).map_err(|e| {
        anyhow!(
            "{REFUSED}: the out-of-order record {} could not be written ({e})",
            jump.path.display()
        )
    })?;
    Ok(Some(jump))
}

/// Ids of the claimable items ranked above the named task.
fn higher(n: &Named<'_>, in_scope: impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let all = store::load(n.tasks_path)?;
    let Some(named) = all.iter().find(|t| t.id == n.id) else {
        return Ok(Vec::new());
    };
    let (open, answered) = ask::queue_sets(n.identity)
        .map_err(|e| anyhow!("{REFUSED}: the ask store could not be read: {e:#}"))?;
    if answered.iter().any(|a| a == n.id) {
        return Ok(Vec::new());
    }
    let mut excluded: HashSet<String> = live_lease_view(n.project, "next")?
        .into_keys()
        .chain(open)
        .collect();

    // Not claimable for its own reasons: leave the refusal to the claim.
    let mut others = excluded.clone();
    others.extend(all.iter().filter(|t| t.id != n.id).map(|t| t.id.clone()));
    if store::next_excluding(n.tasks_path, n.tag, n.project, &others)?.is_none() {
        return Ok(Vec::new());
    }
    // The same ancestry check, in the same checkout, as the claim itself.
    let landed = |t: &task::Task| claim_recheck::fix_landed(t, n.store_root);
    if matches!(landed(named), Ok(true)) {
        return Ok(Vec::new());
    }

    let mut skipped = Vec::new();
    excluded.insert(named.id.clone());
    // No tag filter: `--tag` must not narrow the comparison.
    while let Some(cand) = store::next_excluding(n.tasks_path, None, n.project, &excluded)? {
        if cand.priority() >= named.priority() {
            break;
        }
        // A row provably another repo's is outside this project: the claim
        // never hands it out either.
        if n.store_root.is_some_and(|root| {
            matches!(
                row_identity::row_repo(&cand.project, root),
                RowRepo::Other(_)
            )
        }) {
            excluded.insert(cand.id);
            continue;
        }
        let fixed = landed(&cand).map_err(|why| {
            anyhow!(
                "{REFUSED}: whether the fix of higher-ranked {} already landed could not be \
                 determined: {why}",
                cand.id
            )
        })?;
        if !fixed {
            skipped.push(cand.id.clone());
        }
        excluded.insert(cand.id);
    }
    // A want ranks between p1 and p2.
    if named.priority() >= 2 {
        skipped.extend(
            wants::open_ids(n.tasks_path, in_scope).map_err(|why| anyhow!("{REFUSED}: {why}"))?,
        );
    }
    Ok(skipped)
}

/// Append one JSON line, stamped with the unix time `at`.
fn append(path: &Path, mut line: serde_json::Value) -> std::io::Result<()> {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(std::io::Error::other)?
        .as_secs();
    line["at"] = at.into();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.write_all(format!("{line}\n").as_bytes())?;
    f.sync_all()
}

//! `red_witness`: a current-epoch RED record for `fde intake done`.

use std::path::Path;

use harness_core::verdict::{Determination, Verdict};

use super::{in_epoch, ledger_path, ratification_head, ratified, read_ledger_judging, Kind};
use crate::target::ResolvedTarget;

/// A RED record of the current evidence epoch (own record, not carried over)
/// with the HEAD observed before its command ran: `(cmd, head)`. Used by
/// `fde intake done` for `backlog done --test CMD --red-rev HEAD`. Not
/// ratified / unreadable ledger / no such record (a record without `head`
/// cannot name a revision) is `Undetermined`, never an empty answer.
pub fn red_witness(target: &ResolvedTarget, state_dir: &Path) -> Determination<(String, String)> {
    let spec = match ratified(target, state_dir) {
        Ok((s, _)) => s,
        Err(Verdict::Undetermined(why)) => return Determination::Undetermined(why),
        Err(_) => {
            return Determination::undetermined(
                "no RED witness: the target is not ratified or its spec cannot be read",
            )
        }
    };
    let (ratified_head, _) = match ratification_head(&spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let (ledger, _) = match read_ledger_judging(&ledger_path(target, state_dir)) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    for rec in &ledger.records {
        if rec.kind == Kind::Red && in_epoch(rec, &spec.fingerprint, &ratified_head) {
            if let Some(head) = &rec.head {
                return Determination::known((rec.cmd.clone(), head.clone()));
            }
        }
    }
    Determination::undetermined(
        "no RED witness: the ledger has no RED record of the current evidence epoch with a HEAD",
    )
}

/// What `fde intake done` reports to hypothesis / compass after `backlog done`:
/// the spec id and, per requirement that holds a GREEN record of the current
/// evidence epoch, `(requirement id, GREEN command)`. Not ratified / unreadable
/// ledger / spec without `[spec] id` / no GREEN record at all is
/// `Undetermined`, never an empty answer (an empty list would read as "no
/// requirement is GREEN").
pub fn green_summary(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Determination<(String, Vec<(String, String)>)> {
    let spec = match ratified(target, state_dir) {
        Ok((s, _)) => s,
        Err(Verdict::Undetermined(why)) => return Determination::Undetermined(why),
        Err(_) => {
            return Determination::undetermined(
                "no GREEN summary: the target is not ratified or its spec cannot be read",
            )
        }
    };
    let spec_id = match std::str::from_utf8(&spec.bytes)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|d| d.get("spec")?.get("id")?.as_str().map(str::to_owned))
    {
        Some(id) if !id.trim().is_empty() => id,
        _ => {
            return Determination::undetermined(
                "no GREEN summary: the ratified spec has no readable [spec] id",
            )
        }
    };
    let (ratified_head, _) = match ratification_head(&spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let (ledger, _) = match read_ledger_judging(&ledger_path(target, state_dir)) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for rec in &ledger.records {
        if rec.kind == Kind::Green
            && in_epoch(rec, &spec.fingerprint, &ratified_head)
            && !out.iter().any(|(r, c)| r == &rec.req && c == &rec.cmd)
        {
            out.push((rec.req.clone(), rec.cmd.clone()));
        }
    }
    if out.is_empty() {
        return Determination::undetermined(
            "no GREEN summary: the ledger has no GREEN record of the current evidence epoch",
        );
    }
    Determination::known((spec_id, out))
}

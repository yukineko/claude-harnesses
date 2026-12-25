//! `red_witness`: the RED record `fde intake done` names as its witness —
//! one that `fde report` counts (backlog c710d6d1).

use std::path::Path;

use harness_core::verdict::{Determination, Verdict};

use super::{
    counting, in_epoch, ledger_path, ratification_head, ratified, read_ledger_judging, transfer,
    Kind,
};
use crate::target::ResolvedTarget;

/// A RED record that `fde report` counts, with the HEAD observed before its
/// command ran: `(cmd, head)`. Used by `fde intake done` for `backlog done
/// --test CMD --red-rev HEAD`. A record counts by the same rule as `evaluate`
/// ([`counting`]): a RED of the current evidence epoch, or a RED the current
/// ratification lists as carried over (A3). A current-epoch RED is preferred
/// over a carried one; a `platforms` requirement's record with an unknown os
/// ([`transfer::uncounted_unknown_os`]) is never a witness, as `report` never
/// counts it. Not ratified / unknown ratification head / unreadable spec
/// platforms or ledger / no such record (a record without `head` cannot name a
/// revision) is `Undetermined`, never an empty answer.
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
    let plat = match transfer::platform_reqs(&spec) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut carried_pick: Option<(String, String)> = None;
    for (i, rec) in ledger.records.iter().enumerate() {
        if rec.kind != Kind::Red {
            continue;
        }
        let Some(how) = counting(i, rec, &spec.fingerprint, &ratified_head, &spec.carried) else {
            continue;
        };
        if transfer::uncounted_unknown_os(rec, &plat) {
            continue;
        }
        let Some(head) = &rec.head else {
            continue;
        };
        match how {
            // Current epoch: preferred, return at once.
            None => return Determination::known((rec.cmd.clone(), head.clone())),
            Some(_) => {
                if carried_pick.is_none() {
                    carried_pick = Some((rec.cmd.clone(), head.clone()));
                }
            }
        }
    }
    if let Some(pick) = carried_pick {
        return Determination::known(pick);
    }
    Determination::undetermined(
        "no RED witness: the ledger has no RED record with a HEAD that `fde report` counts \
         (neither of the current evidence epoch nor carried over by the current ratification)",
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

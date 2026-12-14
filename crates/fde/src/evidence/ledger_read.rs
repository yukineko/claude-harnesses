//! Reading the evidence ledger (split out of `evidence.rs`, which is at its
//! line cap). `read_ledger` is the strict reader every writer uses;
//! `read_ledger_judging` is the tolerant one the judgement paths use
//! (fde-delegate-all R9).

use super::*;

/// Read the ledger: absent is the empty ledger; unreadable, corrupt or an
/// unknown schema is `Undetermined`. A schema-1 ledger (no record carries
/// `head` / `dirty` / `ratified_head`) is returned as schema 2 with head-less
/// records, so the next write upgrades it without inventing a head. In schema
/// 2 a record with only one of `head` / `dirty`, a `ratified_head` without
/// both of them, or a `head` / `ratified_head` that is not 40 lowercase hex,
/// is `Undetermined`.
#[track_caller]
pub(super) fn read_ledger(path: &Path) -> Determination<Ledger> {
    read_ledger_impl(path, None)
}

/// Requirement id and the verbatim reason one of its ledger records cannot be
/// read (fde-delegate-all R9).
pub(super) type Unreadable = (String, String);

/// [`read_ledger`] for JUDGING (report / verify / next / deliver): a record
/// whose own fields are unreadable (e.g. an `exit_code` that is not a number)
/// but whose `req` is readable makes only THAT requirement undetermined; its
/// records are replaced by an ignored placeholder (ledger positions stay
/// stable) and listed in the second value. Writers keep [`read_ledger`] and
/// never see (or rewrite) such a ledger.
#[track_caller]
pub(super) fn read_ledger_judging(path: &Path) -> Determination<(Ledger, Vec<Unreadable>)> {
    let mut un = Vec::new();
    match read_ledger_impl(path, Some(&mut un)) {
        Determination::Known(l) => Determination::known((l, un)),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Salvage a ledger whose strict parse failed: every record that does not
/// parse but names its requirement becomes a placeholder. `None` when the
/// failure is not of that kind (the caller keeps the original reason).
fn salvage_ledger(path: &Path, un: &mut Vec<Unreadable>) -> Option<Ledger> {
    let bytes = std::fs::read(path).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let schema = u32::try_from(v.get("schema")?.as_u64()?).ok()?;
    let mut records = Vec::new();
    let mut found = Vec::new();
    for (i, r) in v.get("records")?.as_array()?.iter().enumerate() {
        match serde_json::from_value::<Record>(r.clone()) {
            Ok(rec) => records.push(rec),
            Err(e) => {
                // A field that does not exist in this schema is corruption of the
                // whole ledger (the strict reason stays), not one requirement's problem.
                if schema < SCHEMA
                    && ["os", "recorded_at", "imported_from"]
                        .iter()
                        .any(|k| r.get(k).is_some())
                {
                    return None;
                }
                let req = r.get("req")?.as_str()?.to_owned();
                found.push((req.clone(), format!("record #{i} is unreadable: {e}")));
                records.push(Record {
                    fingerprint: String::new(),
                    req,
                    kind: Kind::Pass,
                    cmd: String::new(),
                    exit_code: 0,
                    head: None,
                    dirty: None,
                    ratified_head: None,
                    confinement: None,
                    author: None,
                    tdd_task: None,
                    os: None,
                    recorded_at: None,
                    imported_from: None,
                });
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    un.extend(found);
    Some(Ledger { schema, records })
}

#[track_caller]
fn read_ledger_impl(path: &Path, tolerant: Option<&mut Vec<Unreadable>>) -> Determination<Ledger> {
    let mut ledger: Ledger = match state::read_json(path) {
        Determination::Known(Some(l)) => l,
        Determination::Known(None) => {
            return Determination::known(Ledger {
                schema: SCHEMA,
                records: Vec::new(),
            })
        }
        Determination::Undetermined(why) => match tolerant.and_then(|u| salvage_ledger(path, u)) {
            Some(l) => l,
            None => return Determination::Undetermined(why),
        },
    };
    if let Some((i, c)) = ledger
        .records
        .iter()
        .enumerate()
        .find_map(|(i, r)| r.confinement.as_deref().map(|c| (i, c)))
        .filter(|(_, c)| {
            ledger.schema < CONFINEMENT_SCHEMA
                || crate::sandbox_cfg::Confinement::parse(c).is_none()
        })
    {
        return Determination::undetermined(format!(
            "evidence ledger {} is corrupt: record #{i} has confinement {c:?} (schema {}; \
             schema {CONFINEMENT_SCHEMA} and later allow only \"outside\" / \"undetected\", \
             earlier schemas none)",
            path.display(),
            ledger.schema
        ));
    }
    // fde-t22 R1: `os` / `recorded_at` / `imported_from` exist from schema 4 on.
    if let Some((i, what)) = ledger
        .records
        .iter()
        .enumerate()
        .find_map(|(i, r)| {
            let what = if r.os.is_some() {
                "os"
            } else if r.recorded_at.is_some() {
                "recorded_at"
            } else if r.imported_from.is_some() {
                "imported_from"
            } else {
                return None;
            };
            Some((i, what))
        })
        .filter(|_| ledger.schema < SCHEMA)
    {
        return Determination::undetermined(format!(
            "evidence ledger {} is corrupt: record #{i} has `{what}` (schema {}; that field \
             exists from schema {SCHEMA} on)",
            path.display(),
            ledger.schema
        ));
    }
    match ledger.schema {
        SCHEMA | CONFINEMENT_SCHEMA | PRE_CONFINEMENT_SCHEMA => {
            for (i, rec) in ledger.records.iter().enumerate() {
                let well_formed = match (&rec.head, rec.dirty, &rec.ratified_head) {
                    (Some(h), Some(_), Some(r)) => {
                        crate::git::is_commit_id(h) && crate::git::is_commit_id(r)
                    }
                    (Some(h), Some(_), None) => crate::git::is_commit_id(h),
                    (None, None, None) => true,
                    _ => false,
                };
                if !well_formed {
                    return Determination::undetermined(format!(
                        "evidence ledger {} is corrupt: record #{i} has head {:?}, dirty {:?} and \
                         ratified_head {:?} (expected: head and dirty both present with a \
                         40-digit lowercase hex head, optionally with a 40-digit lowercase hex \
                         ratified_head; or none of the three)",
                        path.display(),
                        rec.head,
                        rec.dirty,
                        rec.ratified_head
                    ));
                }
            }
            // A schema 2 / 3 ledger is rewritten as schema 4 on the next write; its
            // records keep no confinement / os / recorded_at (unknown, never invented).
            ledger.schema = SCHEMA;
        }
        LEGACY_SCHEMA => {
            if let Some(i) = ledger
                .records
                .iter()
                .position(|r| r.head.is_some() || r.dirty.is_some() || r.ratified_head.is_some())
            {
                return Determination::undetermined(format!(
                    "evidence ledger {} has schema {LEGACY_SCHEMA}, but record #{i} carries \
                     head/dirty/ratified_head fields that schema never had",
                    path.display()
                ));
            }
            ledger.schema = SCHEMA;
        }
        other => {
            return Determination::undetermined(format!(
                "evidence ledger {} has unknown schema {other}{}",
                path.display(),
                crate::schema_hint::newer_schema_hint(u64::from(other), SCHEMA)
            ))
        }
    }
    Determination::known(ledger)
}

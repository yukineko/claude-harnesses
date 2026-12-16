//! Which RED records a re-ratification carries over (spec fde-change).

use super::*;

/// The RED records of one requirement chosen to be carried over.
pub(crate) struct Selected {
    pub recs: Vec<crate::change::CarriedRec>,
    /// RED records of it that were determinately not on the line
    /// `R_old <= H <= R_new` (not carried).
    pub rejected: usize,
}

/// Which RED records of the `same` (unchanged) requirements are carried into
/// a ratification at `new_head` that replaces the one at (`old_fp`,
/// `old_head`). A RED counts when it was recorded under that ratification (or
/// was itself carried into it: `old_carried`) and its head `H` satisfies
/// `R_old <= H <= new_head` (ancestor or equal, [`crate::git::is_ancestor`]).
/// The outer `Err` is an unreadable ledger; a requirement whose comparison
/// fails is an inner `Err` (it counts as changed: nothing of it is carried).
pub(crate) fn carry_select(
    ledger_path: &Path,
    old_fp: &str,
    old_head: &str,
    old_carried: &[crate::change::CarriedRec],
    same: &BTreeSet<String>,
    new_head: &str,
    root: &Path,
) -> Result<BTreeMap<String, Result<Selected, String>>, String> {
    let ledger = match read_ledger(ledger_path) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => {
            return Err(format!(
                "the evidence ledger cannot be read: {}",
                why.as_str()
            ))
        }
    };
    let mut out: BTreeMap<String, Result<Selected, String>> = same
        .iter()
        .map(|id| {
            (
                id.clone(),
                Ok(Selected {
                    recs: Vec::new(),
                    rejected: 0,
                }),
            )
        })
        .collect();
    for (i, rec) in ledger.records.iter().enumerate() {
        if rec.kind != Kind::Red || !same.contains(&rec.req) {
            continue;
        }
        let origin = if rec.fingerprint == old_fp && rec.ratified_head.as_deref() == Some(old_head)
        {
            Some(old_head)
        } else {
            counting(i, rec, "", "", old_carried).flatten()
        };
        let Some(origin) = origin else { continue };
        if !matches!(out.get(&rec.req), Some(Ok(_))) {
            continue;
        }
        let mut on_line = true;
        let mut failed = None;
        match rec.head.as_deref() {
            None => on_line = false,
            Some(h) => {
                for (a, b) in [(origin, h), (h, new_head)] {
                    match crate::git::is_ancestor(a, b, root) {
                        Determination::Known(true) => {}
                        Determination::Known(false) => on_line = false,
                        Determination::Undetermined(why) => {
                            failed = Some(format!(
                                "cannot compare commits {a} and {b}: {}",
                                why.as_str()
                            ));
                            break;
                        }
                    }
                }
            }
        }
        if let Some(why) = failed {
            out.insert(rec.req.clone(), Err(why));
        } else if let Some(Ok(sel)) = out.get_mut(&rec.req) {
            if on_line {
                sel.recs.push(crate::change::CarriedRec {
                    index: i,
                    req: rec.req.clone(),
                    fingerprint: rec.fingerprint.clone(),
                    ratified_head: origin.to_string(),
                });
            } else {
                sel.rejected += 1;
            }
        }
    }
    Ok(out)
}

/// How many ledger records count under the ratification at (`old_fp`,
/// `old_head`) (recorded under it, or RED records carried into it:
/// `old_carried`). `Err` = the ledger cannot be read (the count is unknown,
/// never 0).
pub(crate) fn epoch_record_count(
    ledger_path: &Path,
    old_fp: &str,
    old_head: &str,
    old_carried: &[crate::change::CarriedRec],
) -> Result<usize, String> {
    let ledger = match read_ledger(ledger_path) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => {
            return Err(format!(
                "the evidence ledger cannot be read: {}",
                why.as_str()
            ))
        }
    };
    Ok(ledger
        .records
        .iter()
        .enumerate()
        .filter(|(i, rec)| counting(*i, rec, old_fp, old_head, old_carried).is_some())
        .count())
}

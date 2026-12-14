//! fde-t8: the newest evidence record time of the current epoch, for
//! `fde run stall`. Read-only: nothing is written.

use super::*;

/// The largest `recorded_at` among the ledger records of the current evidence
/// epoch of `spec` (RED, GREEN and PASS all count; the author and the session
/// do not matter). A record that was imported from another machine
/// (`imported_from`: it carries that machine's clock) and a record without a
/// `recorded_at` do not count. `Known(None)`: no such record. `Undetermined`:
/// the ledger cannot be read, or the epoch cannot be placed (a legacy
/// ratification without a HEAD).
#[track_caller]
pub(crate) fn last_record_at(
    target: &ResolvedTarget,
    state_dir: &Path,
    spec: &RatifiedSpec,
) -> Determination<Option<u64>> {
    let ratified_head = match ratification_head(spec) {
        Determination::Known((h, _)) => h,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let ledger = match read_ledger_judging(&ledger_path(target, state_dir)) {
        Determination::Known((l, _)) => l,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    Determination::known(
        ledger
            .records
            .iter()
            .filter(|r| in_epoch(r, &spec.fingerprint, &ratified_head))
            .filter(|r| r.imported_from.is_none())
            .filter_map(|r| r.recorded_at)
            .max(),
    )
}

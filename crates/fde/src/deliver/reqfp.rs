//! The per-requirement fingerprints `fde deliver` prints (DoD-C1 A2, want
//! a4aec83a): exactly the values recorded in `ratification.json`'s
//! `requirements`, never recomputed. A requirement whose recorded value cannot
//! be read (file unreadable, written for another spec fingerprint, no entry,
//! a duplicate entry, not 64 lowercase hex) makes `deliver` refuse; an empty
//! cell is never printed.

use std::collections::BTreeMap;
use std::path::Path;

use super::{undet, Res};
use crate::change::{self, Old};
use crate::state;

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Requirement id to its recorded fingerprint. `spec_fp` is the whole-spec
/// fingerprint the evidence view was built for; a ratification record for any
/// other one is not the record these documents describe.
pub(super) fn recorded(
    state_dir: &Path,
    state_key: &str,
    spec_fp: &str,
) -> Res<BTreeMap<String, String>> {
    let path = state::target_dir(state_dir, state_key).join(crate::ratify::RATIFICATION_FILE);
    let old = match change::read_old(&path) {
        Old::Present(o) => o,
        Old::Absent => return undet(format!("{} is absent", path.display())),
        Old::Unreadable(why) => return undet(why),
    };
    if old.fingerprint != spec_fp {
        return undet(format!(
            "{} records another spec fingerprint than the one being delivered",
            path.display()
        ));
    }
    let Some(reqs) = old.requirements else {
        return undet(format!(
            "{} records no per-requirement fingerprints",
            path.display()
        ));
    };
    let mut m = BTreeMap::new();
    for r in reqs {
        let Some(fp) = r.fingerprint.filter(|f| is_hex64(f)) else {
            return undet(format!(
                "requirement {} has no readable 64-hex fingerprint in {}",
                r.id,
                path.display()
            ));
        };
        if m.insert(r.id.clone(), fp).is_some() {
            return undet(format!(
                "requirement {} is recorded twice in {}",
                r.id,
                path.display()
            ));
        }
    }
    Ok(m)
}

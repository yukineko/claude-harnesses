//! The glob half of the state-directory guard (reviews R35-3 / R37-1): a guarded (write /
//! delete) operand with an unquoted glob that could match the state directory, an ancestor of
//! it or a path inside it is denied, whatever directory the command expands it in. The pattern
//! matching lives in [`crate::bashwords::GuardedGlob`]; here the possible directories are
//! resolved against the real (canonical) hook cwd.

use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};

use crate::gate::{canonical_lenient, Checked};

fn comps(p: &Path) -> Vec<String> {
    p.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// `Some(violation)` when a guarded glob of the Bash command may match `state` (canonical).
pub(crate) fn verdict(checked: &Checked, state: &Path) -> Option<Verdict> {
    let Checked::Bash { cwd, command, .. } = checked else {
        return None;
    };
    let home = std::env::var("HOME").ok();
    let st = comps(state);
    for g in crate::bashwords::guarded_globs(command, home.as_deref()) {
        for d in &g.dirs {
            let dir: Option<Vec<String>> = d.as_ref().map(|r| {
                let p: PathBuf = if r.starts_with('/') {
                    PathBuf::from(r)
                } else if r.is_empty() {
                    cwd.clone()
                } else {
                    cwd.join(r)
                };
                match canonical_lenient(&p) {
                    Determination::Known(c) => comps(&c),
                    Determination::Undetermined(_) => comps(&p),
                }
            });
            if g.reaches(dir.as_deref(), &st) {
                return Some(Verdict::violation(format!(
                    "the Bash word `{}` is a glob that can match the fde state directory {} (or \
                     a path inside it) in a write / delete operand: the state directory is not \
                     writable by the model; only the `fde` commands and the human change it",
                    g.spelled,
                    state.display()
                )));
            }
        }
    }
    None
}

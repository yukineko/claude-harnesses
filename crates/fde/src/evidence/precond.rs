//! Step-5 precondition for recording (split out of `evidence.rs`, at its line cap).

use super::*;

/// Step-5 precondition for recording `kind` of `cmd` for `req`. `None` = met.
/// Records that [`transfer::uncounted_unknown_os`] excludes from completion
/// do not count here either, so the precondition and `evaluate` agree.
#[allow(clippy::too_many_arguments)]
pub(super) fn precondition_unmet(
    kind: Kind,
    req: &str,
    cmd: &str,
    ledger: &Ledger,
    fingerprint: &str,
    ratified_head: &str,
    carried: &[crate::change::CarriedRec],
    author: Option<&str>,
    platform_reqs: &BTreeSet<String>,
) -> Option<String> {
    let mut current = ledger
        .records
        .iter()
        .enumerate()
        .filter(|(i, r)| {
            counting(*i, r, fingerprint, ratified_head, carried).is_some()
                && r.req == req
                && !transfer::uncounted_unknown_os(r, platform_reqs)
        })
        .map(|(_, r)| r);
    match kind {
        Kind::Red => None,
        Kind::Green => {
            let reds: Vec<&Record> = current
                .filter(|r| r.kind == Kind::Red && r.cmd == cmd)
                .collect();
            if let Some(a) = author {
                // D-6: the GREEN author must differ from the RED author.
                let a = a.trim();
                if reds.iter().any(|r| {
                    r.author
                        .as_deref()
                        .is_some_and(|x| x.trim().to_lowercase() == a.to_lowercase())
                }) {
                    return Some(format!(
                        "refused: the GREEN author must differ from the RED author, but {a:?} \
                         recorded the RED of requirement {req} with the command {cmd:?}"
                    ));
                }
            }
            if !reds.is_empty() {
                None
            } else {
                Some(format!(
                    "refused: no RED is recorded for requirement {req} with the command {cmd:?} \
                     under the current ratification; a GREEN must follow a recorded RED of the \
                     same requirement and command"
                ))
            }
        }
        Kind::Pass => {
            if current.any(|r| r.kind == Kind::Red) {
                Some(format!(
                    "refused: requirement {req} has a recorded RED; close it with a GREEN of \
                     that command, not a PASS"
                ))
            } else {
                None
            }
        }
    }
}

//! Backlog e6f92af2: in mission (subagent) mode the adb unresolved-destination Ask must be kept
//! Deny BY RULE ID (`syspaths-adb-unresolved-ask`), not by what the reason text happens to say.
//!
//! Seam: `Decision` carries no rule id. `mission::apply` finds the id by looking the exact
//! reason string up in the registry that `RuleSet::evaluate_system_paths` fills. The rule's
//! reason is the template `{syspaths.detail}`, so we vary the reason text independently of the
//! id by feeding facts with the `adb_unresolved` class and an arbitrary `detail`. No src edit.
//!
//! DOES NOT PROVE: that the real `detect::system_paths` detector emits that class for any given
//! adb spelling (see adb_pull_*_20261228.rs); the hook binary path (reason there is the real
//! text); that the registry survives a reason rewritten after evaluation (an Ask whose text was
//! changed after `evaluate_system_paths` is absent from the registry and cannot be reached
//! from a test without editing src); that other ids are or are not kept.

use blastguard::facts::system_paths::{class, SystemPathsFacts};
use blastguard::model::Decision;
use blastguard::ruleengine::{Outcome, RuleSet};

fn facts(class_name: &str, detail: &str) -> SystemPathsFacts {
    SystemPathsFacts {
        cmd: "adb".to_string(),
        classes: vec![class_name.to_string()],
        detail: detail.to_string(),
    }
}

#[allow(clippy::panic)]
fn ask_for(f: &SystemPathsFacts) -> (String, Option<String>) {
    let (out, id) = RuleSet::bundled().evaluate_system_paths(f);
    let Outcome::Covered(Decision::Ask(reason)) = out else {
        panic!("want Covered(Ask), got {out:?}");
    };
    (reason, id)
}

#[test]
fn adb_class_is_kept_deny_even_when_reason_text_matches_no_keep_prefix() {
    // A reason that is neither the current text nor any KEEP_SRC_REASON_PREFIXES entry.
    let detail = "zzq-e6f92af2-reworded: destination of the transfer is not knowable here";
    let (reason, id) = ask_for(&facts(class::ADB_UNRESOLVED, detail));
    assert_eq!(id.as_deref(), Some("syspaths-adb-unresolved-ask"));
    assert!(reason.contains("zzq-e6f92af2-reworded"), "reason: {reason}");
    let d = blastguard::mission::apply(Decision::Ask(reason), Some("adb -x pull a b"), "/tmp");
    assert!(
        matches!(d, Decision::Deny(_)),
        "mission must keep the adb unresolved Ask Deny by rule id, got {d:?}"
    );
}

#[test]
fn control_unrelated_id_with_non_keep_reason_is_not_forced_deny() {
    let detail = "zzq-e6f92af2-control: some expansion-dependent path";
    let (reason, id) = ask_for(&facts(class::UNRESOLVED, detail));
    assert_eq!(id.as_deref(), Some("syspaths-unresolved-ask"));
    let d = blastguard::mission::apply(Decision::Ask(reason), Some("echo hi"), "/tmp");
    assert!(
        !matches!(d, Decision::Deny(_)),
        "an unrelated, non-KEEP id must not be forced to Deny, got {d:?}"
    );
}

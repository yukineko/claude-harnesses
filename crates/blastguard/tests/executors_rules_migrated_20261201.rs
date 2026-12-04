#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! executors-migrate (2026-12-01): the executor call sites (awk / git -c / env vars /
//! env -S) are judged by `rules/executors.toml`, not by hand-written code.
//! The author of the migration wrote these; they pin the rule table's contract and a
//! few end-to-end shapes, and are not an independent verification.

use blastguard::facts::executors::{
    ExecutorsFacts, CLASS_COMPUTED_COMMAND, CLASS_SPLIT_UNRESOLVABLE, PAYLOAD_ASK, PAYLOAD_DENY,
    SITE_AWK, SITE_ENV_SPLIT, SITE_GIT_CONFIG,
};
use blastguard::model::Decision;
use blastguard::ruleengine::{Family, Outcome, RuleSet};
use serde_json::json;

fn detect(cmd: &str) -> Decision {
    blastguard::detect::detect("Bash", Some(&json!({ "command": cmd })))
}

fn eval(f: &ExecutorsFacts) -> (Decision, Option<String>) {
    let rs = RuleSet::bundled_for(Family::Executors);
    match rs.evaluate_executors(f) {
        (Outcome::Covered(d), id) => (d, id),
        other => panic!("executors must be covered, got {other:?}"),
    }
}

#[test]
fn clean_sites_are_allowed_by_their_own_rule() {
    for (tool, site, id) in [
        ("awk", SITE_AWK, "awk-clean"),
        ("git", SITE_GIT_CONFIG, "git-config-clean"),
        ("env", SITE_ENV_SPLIT, "env-split-clean"),
    ] {
        let (d, rid) = eval(&ExecutorsFacts::new(tool, site));
        assert_eq!(d, Decision::Allow, "{tool}");
        assert_eq!(rid.as_deref(), Some(id));
    }
}

#[test]
fn payload_deny_passes_its_reason_verbatim() {
    let mut f = ExecutorsFacts::new("awk", SITE_AWK);
    f.note_payload(PAYLOAD_DENY, "rm -rf ~/x [marked reason]".into());
    let (d, rid) = eval(&f);
    assert_eq!(d, Decision::Deny("rm -rf ~/x [marked reason]".into()));
    assert_eq!(rid.as_deref(), Some("executors-payload-deny"));
}

#[test]
fn deny_outranks_a_class_ask() {
    let mut f = ExecutorsFacts::new("awk", SITE_AWK);
    f.note_class(CLASS_COMPUTED_COMMAND, "computed".into());
    f.note_payload(PAYLOAD_DENY, "refused".into());
    assert!(matches!(eval(&f).0, Decision::Deny(_)));
}

#[test]
fn an_observed_class_is_never_allowed() {
    let mut f = ExecutorsFacts::new("awk", SITE_AWK);
    f.note_class_arg(
        CLASS_COMPUTED_COMMAND,
        "awk".into(),
        "assembled at run time".into(),
    );
    let (d, rid) = eval(&f);
    // R1b: the rule owns the sentence; the fact carries only the names.
    assert_eq!(
        d,
        Decision::Ask(
            "`awk` runs a shell command from its program (assembled at run time) — the command \
is assembled when awk runs, so blastguard cannot see what would actually execute"
                .into()
        )
    );
    assert_eq!(rid.as_deref(), Some("awk-computed-command"));

    let mut g = ExecutorsFacts::new("env", SITE_ENV_SPLIT);
    g.note_class(CLASS_SPLIT_UNRESOLVABLE, "cannot split".into());
    assert!(matches!(eval(&g).0, Decision::Ask(_)));
}

#[test]
fn payload_ask_is_an_ask_and_an_unknown_site_is_not_allowed() {
    let mut f = ExecutorsFacts::new("git", SITE_GIT_CONFIG);
    f.note_payload(PAYLOAD_ASK, "cannot tell".into());
    assert_eq!(eval(&f).0, Decision::Ask("cannot tell".into()));

    // No allow rule covers an unknown site: it falls to the family default Ask.
    let (d, _) = eval(&ExecutorsFacts::new("env", "no-such-site"));
    assert!(matches!(d, Decision::Ask(_)), "{d:?}");
}

#[test]
fn end_to_end_system_harm_through_executors_stays_deny() {
    for cmd in [
        "awk 'BEGIN{system(\"rm -rf /usr\")}'",
        "git -c core.pager='rm -rf /usr' log",
        "GIT_PAGER='rm -rf /usr' git log",
        "env -S 'rm -rf /usr'",
    ] {
        let d = detect(cmd);
        assert!(matches!(d, Decision::Deny(_)), "{cmd}: {d:?}");
    }
}

#[test]
fn end_to_end_computed_awk_command_asks_and_plain_awk_allows() {
    let ask = detect("awk '{system($1)}' f");
    assert!(matches!(ask, Decision::Ask(_)), "{ask:?}");
    let ok = detect("awk '{print $1}' f");
    assert_eq!(ok, Decision::Allow);
}

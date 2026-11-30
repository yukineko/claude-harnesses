//! 宣言ルール engine (docs/specs/blastguard-declarative-rules.md §5-§9) の契約テスト。
//!
//! done_criteria の 6 性質を、それぞれ正例と対照で固定する。
//! 実装者とは別の Agent が書いている (CLAUDE.md §2(a))。

use blastguard::facts::kill::{extract, KillFacts};
use blastguard::model::Decision;
use blastguard::ruleengine::{evaluate, Facts, Family, Outcome, RuleSet};
use harness_core::verdict::Determination;

fn kill_facts(pids: &[&str]) -> Facts {
    Facts {
        kill: Determination::Known(Some(KillFacts {
            signal: None,
            list_mode: false,
            pids: pids.iter().map(|s| s.to_string()).collect(),
            pids_undetermined: None,
            signal_undetermined: None,
        })),
        ..Facts::absent()
    }
}

fn is_allow(o: &Outcome) -> bool {
    matches!(o, Outcome::Covered(Decision::Allow))
}

fn is_deny(o: &Outcome) -> bool {
    matches!(o, Outcome::Covered(Decision::Deny(_)))
}

fn is_ask(o: &Outcome) -> bool {
    matches!(o, Outcome::Covered(Decision::Ask(_)))
}

const ALLOW_KILL_123: &str = r#"
[[rule]]
id = "allow-123"
decision = "allow"
reason = "pid 123 is fine"
[rule.match]
tool = "kill"
"kill.pids_any" = ["123"]
"#;

const DENY_KILL_123: &str = r#"
[[rule]]
id = "deny-123"
decision = "deny"
reason = "pid 123 is protected"
[rule.match]
tool = "kill"
"kill.pids_any" = ["123"]
"#;

// ---- 性質 1: deny と allow が同時に一致したら deny が勝つ ----

#[test]
fn p1_allow_alone_allows_control() {
    let rs = RuleSet::from_toml(Family::Kill, ALLOW_KILL_123);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    let o = rs.evaluate(&kill_facts(&["123"]));
    assert!(is_allow(&o), "対照: allow だけなら Allow のはず: {o:?}");
}

#[test]
fn p1_deny_wins_over_allow_when_both_match() {
    // allow を先に書いても deny が勝つ。
    let both = format!("{ALLOW_KILL_123}\n{DENY_KILL_123}");
    let rs = RuleSet::from_toml(Family::Kill, &both);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    let o = rs.evaluate(&kill_facts(&["123"]));
    assert!(is_deny(&o), "deny と allow が両方一致したら Deny: {o:?}");
    // 順序を逆にしても同じ。
    let both_rev = format!("{DENY_KILL_123}\n{ALLOW_KILL_123}");
    let rs = RuleSet::from_toml(Family::Kill, &both_rev);
    let o = rs.evaluate(&kill_facts(&["123"]));
    assert!(is_deny(&o), "記述順に依らず Deny: {o:?}");
}

#[test]
fn p1_deny_only_applies_when_it_matches_control() {
    // deny が一致しない pid では allow が効く (deny が無差別に勝つわけではない)。
    let both = format!("{DENY_KILL_123}\n{}", ALLOW_KILL_123.replace("123", "456"));
    let rs = RuleSet::from_toml(Family::Kill, &both);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    assert!(is_allow(&rs.evaluate(&kill_facts(&["456"]))));
    assert!(is_deny(&rs.evaluate(&kill_facts(&["123"]))));
}

// ---- 性質 2: ルール読込失敗は Allow にならない ----

fn assert_load_failure_not_allow(label: &str, toml_text: &str) {
    let rs = RuleSet::from_toml(Family::Kill, toml_text);
    assert!(
        rs.load_error().is_some(),
        "{label}: load_error が Some のはず"
    );
    for pids in [&["123"][..], &["-1"][..], &[][..]] {
        let o = rs.evaluate(&kill_facts(pids));
        assert!(!is_allow(&o), "{label}: Allow になってはならない: {o:?}");
        assert!(
            is_deny(&o) || is_ask(&o),
            "{label}: Ask か Deny のはず: {o:?}"
        );
    }
}

#[test]
fn p2_toml_parse_error_is_not_allow() {
    assert_load_failure_not_allow("parse error", "[[rule]\nid = \"x\"\n this is not toml");
}

#[test]
fn p2_unknown_key_is_not_allow() {
    let t = r#"
[[rule]]
id = "x"
decision = "allow"
reason = "r"
bogus_key = 1
[rule.match]
tool = "kill"
"#;
    assert_load_failure_not_allow("unknown key", t);
}

#[test]
fn p2_invalid_decision_is_not_allow() {
    let t = ALLOW_KILL_123.replace("\"allow\"", "\"permit\"");
    assert_load_failure_not_allow("invalid decision", &t);
}

#[test]
fn p2_allow_side_regex_is_not_allow() {
    let t = r#"
[[rule]]
id = "allow-re"
decision = "allow"
reason = "r"
[rule.match]
tool = "kill"
"kill.pids_regex" = '^[0-9]+$'
"#;
    assert_load_failure_not_allow("allow-side regex", t);
}

#[test]
fn p2_control_same_regex_on_deny_side_loads() {
    let t = r#"
[[rule]]
id = "deny-re"
decision = "deny"
reason = "r"
[rule.match]
tool = "kill"
"kill.pids_regex" = '^[0-9]+$'
"#;
    let rs = RuleSet::from_toml(Family::Kill, t);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    assert!(is_deny(&rs.evaluate(&kill_facts(&["123"]))));
}

#[test]
fn p2_control_valid_ruleset_has_no_load_error() {
    let rs = RuleSet::from_toml(Family::Kill, ALLOW_KILL_123);
    assert!(rs.load_error().is_none());
}

// ---- 性質 3: コンパイルできない regex は一致扱い ----

const BAD_RE_DENY: &str = r#"
[[rule]]
id = "deny-badre"
decision = "deny"
reason = "r"
[rule.match]
tool = "kill"
"kill.pids_regex" = '('
"#;

#[test]
fn p3_uncompilable_regex_counts_as_match() {
    let rs = RuleSet::from_toml(Family::Kill, BAD_RE_DENY);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    let o = rs.evaluate(&kill_facts(&["123"]));
    assert!(is_deny(&o), "壊れた regex は一致 (制限側): {o:?}");
}

#[test]
fn p3_control_compilable_nonmatching_regex_does_not_match() {
    let t = BAD_RE_DENY.replace("'('", "'^-1$'");
    let rs = RuleSet::from_toml(Family::Kill, &t);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    let o = rs.evaluate(&kill_facts(&["123"]));
    assert!(
        !is_deny(&o),
        "対照: 正常な regex が不一致なら Deny にならない: {o:?}"
    );
    assert!(is_deny(&rs.evaluate(&kill_facts(&["-1"]))));
}

// ---- 性質 4: 移行済みファミリー内の不一致は Ask (Allow ではない) ----

#[test]
fn p4_no_rule_matches_inside_migrated_family_is_ask() {
    let rs = RuleSet::from_toml(Family::Kill, DENY_KILL_123);
    assert!(rs.covers(Family::Kill));
    let o = rs.evaluate(&kill_facts(&["999"]));
    assert!(is_ask(&o), "どのルールにも一致しなければ Ask: {o:?}");
}

#[test]
fn p4_bundled_unmatched_kill_is_ask_not_allow() {
    // Re-anchored 2026-12-01: `kill 123` now matches bundled `kill-ordinary` (Allow).
    // A runtime pid under a real signal matches no bundled rule -> Ask, not Allow.
    let o = evaluate(&Facts {
        kill: extract("kill -9 $pid"),
        ..Facts::absent()
    });
    assert!(!is_allow(&o), "{o:?}");
    assert!(is_ask(&o), "bundled でも未一致の kill は Ask: {o:?}");
    // And the ordinary form is an explicit rule match.
    let (o, id) = RuleSet::bundled().evaluate_with_rule_id(&Facts {
        kill: extract("kill 123"),
        ..Facts::absent()
    });
    assert!(is_allow(&o), "{o:?}");
    assert_eq!(id.as_deref(), Some("kill-ordinary"));
}

#[test]
fn p4_control_matching_rules_and_out_of_scope() {
    // 一致する allow があれば Allow (Ask は不一致のときだけ)。
    let rs = RuleSet::from_toml(Family::Kill, ALLOW_KILL_123);
    assert!(is_allow(&rs.evaluate(&kill_facts(&["123"]))));
    // bundled の deny は一致すれば Deny。
    let o = evaluate(&Facts {
        kill: extract("kill -9 -1"),
        ..Facts::absent()
    });
    assert!(is_deny(&o), "{o:?}");
    // kill でないコマンド (スコープ外) は Ask ではなく NotCovered。
    let o = evaluate(&Facts {
        kill: extract("ls -la"),
        ..Facts::absent()
    });
    assert_eq!(o, Outcome::NotCovered);
}

// ---- 性質 5: facts が Undetermined なら Allow にならない ----

#[test]
fn p5_undetermined_facts_never_allow() {
    // 何にでも一致する allow ルールがあっても Allow にならない。
    let rs = RuleSet::from_toml(
        Family::Kill,
        r#"
[[rule]]
id = "allow-all-kill"
decision = "allow"
reason = "r"
[rule.match]
tool = "kill"
"#,
    );
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    let facts = Facts {
        kill: Determination::undetermined("could not parse"),
        ..Facts::absent()
    };
    let o = rs.evaluate(&facts);
    assert!(!is_allow(&o), "Undetermined は Allow にならない: {o:?}");
    assert!(matches!(o, Outcome::Undetermined(_)), "{o:?}");
    // bundled でも同様。
    let o = evaluate(&facts);
    assert!(!is_allow(&o), "{o:?}");
}

#[test]
fn p5_control_same_ruleset_allows_known_facts() {
    let rs = RuleSet::from_toml(
        Family::Kill,
        r#"
[[rule]]
id = "allow-all-kill"
decision = "allow"
reason = "r"
[rule.match]
tool = "kill"
"#,
    );
    assert!(is_allow(&rs.evaluate(&kill_facts(&["123"]))));
}

// ---- 性質 6: 同梱ルールは警告なしでパースできる ----

#[test]
fn p6_bundled_loads_without_error_or_warnings() {
    let rs = RuleSet::bundled();
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    assert!(rs.warnings().is_empty(), "{:?}", rs.warnings());
    assert!(rs.covers(Family::Kill));
}

#[test]
fn p6_control_broken_text_is_reported_unlike_bundled() {
    let rs = RuleSet::from_toml(Family::Kill, "not = [toml");
    assert!(rs.load_error().is_some());
}

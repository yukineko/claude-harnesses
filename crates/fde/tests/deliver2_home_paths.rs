// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-deliver2: the home path rule redacts the user name in more
//! spellings of a home path.
//! Run: `cargo test -p fde --test deliver2_home_paths`.
//!
//! Each command is recorded as RED and GREEN with the name `alice` and
//! `fde deliver` runs for real; `alice` must be in none of the three
//! documents and the path tail `proj` must survive. The redaction is by the
//! shape of the text, never by looking at the file system (fde-deliver R6).
//!
//! Fails today (observed by the spec author on 0.1.96): every spelling of the
//! list except `file://example.org`, which the spec adds as the second host
//! of the rule and which may pass today. Passes today: the controls.
//!
//! Decision of A3, visible here on purpose: `GET /home/settings` becomes
//! `GET ~`. By text alone an HTTP route `/home/<x>` and a home path
//! `/home/<name>` are one shape, and a verb list that exempts paths would open
//! a leak (`cat GET /home/alice/.ssh`). A person can reverse the decision;
//! then this test (`a_home_shaped_http_route_is_redacted_like_a_home_path`)
//! changes with it.
//!
//! Not claimed (A4, re-anchored by fde-deliver3 R4(f)/A9): `/Volumes/<volume>/Users/<name>`
//! is now redacted (deliver3_home_paths asserts it); what stays unclaimed is a
//! volume name that contains a space, and `/private/...`. The test only checks
//! that section 4 of test-report.md says a space-named volume is not covered;
//! it never asserts those spellings themselves.
//!
//! Readings of the spec: "in each document ... the path tail `proj` does"
//! cannot hold for test-report.md, which carries no command text (observed),
//! so `proj` is required in test-spec.md and traceability.csv, and `alice`
//! is forbidden in all three. The sentence of section 4 is checked as: a
//! sentence (line) that holds the span and names the redaction (`伏せ`) with a
//! negation; the exact wording is not pinned by the spec.

mod common;
mod deliver2_support;
mod deliver_support;
use deliver2_support::*;
use deliver_support::*;

const NAME: &str = "alice";

const LEAKY: [&str; 9] = [
    "ls /System/Volumes/Data/Users/alice/proj",
    "ls //Users/alice/proj",
    "ls ///Users/alice/proj",
    "ls /Users//alice/proj",
    "ls /home//alice/proj",
    "open file://localhost/Users/alice/proj",
    "open file://example.org/Users/alice/proj",
    "open vscode://file/Users/alice/proj",
    "ls /System/Volumes/Data/home/alice/proj",
];

const CONTROL_LOSE: [&str; 2] = ["ls /Users/alice/proj", "ls file:///Users/alice/proj"];

const CONTROL_KEEP: [&str; 3] = [
    "ls src/Users/models",
    "ls /opt/Users/x/y",
    "curl https://host/home/index.html",
];

fn assert_no_name_but_tail(d: &Docs, what: &str) {
    for (name, text) in d.all() {
        assert!(!text.contains(NAME), "{what}: {name} still has {NAME}");
    }
    assert!(
        d.spec_md.contains("proj"),
        "{what}: the path tail survives in test-spec.md"
    );
    assert!(
        cells(d).iter().any(|c| c.contains("proj")),
        "{what}: the path tail survives in a csv cell: {:?}",
        cells(d)
    );
}

fn check_one(cmd: &str) {
    let d = fixture("s", &["a"], &[cmd]).deliver_docs();
    assert_no_name_but_tail(&d, cmd);
    assert!(
        cells(&d).iter().all(|c| c != cmd),
        "{cmd}: the raw command is not a cell"
    );
}

/// Combinations of the listed spellings (reviewer finding: the prefix was
/// stripped only once) and the scheme in any case (URL schemes are
/// case-insensitive; decision of the coordinator, reversible; `vscode-insiders://`
/// is out of scope).
const COMBINED: [&str; 7] = [
    "open file://localhost//Users/alice/proj",
    "open vscode://file//Users/alice/proj",
    "ls /System/Volumes/Data//Users/alice/proj",
    "open file://localhost/System/Volumes/Data/Users/alice/proj",
    "ls //System/Volumes/Data/Users/alice/proj",
    "open FILE://localhost/Users/alice/proj",
    "open VSCODE://file/Users/alice/proj",
];

#[test]
fn combined_prefixes_and_schemes_in_any_case_are_redacted() {
    let mut bad = Vec::new();
    for cmd in COMBINED {
        assert!(cmd.contains(NAME) && cmd.ends_with("/proj"), "{cmd}");
        let d = fixture("s", &["a"], &[cmd]).deliver_docs();
        let leaked = d.all().iter().any(|(_, t)| t.contains(NAME));
        let kept = d.spec_md.contains("proj") && cells(&d).iter().any(|c| c.contains("proj"));
        if leaked || !kept {
            bad.push(format!(
                "{cmd}: name leaked={leaked}, tail kept={kept}; cells {:?}",
                cells(&d)
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn premise_every_command_carries_the_name_and_the_tail() {
    for c in LEAKY.iter().chain(CONTROL_LOSE.iter()) {
        assert!(c.contains(NAME) && c.ends_with("/proj"), "{c}");
    }
}

#[test]
fn system_volumes_data_users_is_redacted() {
    check_one(LEAKY[0]);
}

#[test]
fn double_slash_before_users_is_redacted() {
    check_one(LEAKY[1]);
}

#[test]
fn triple_slash_before_users_is_redacted() {
    check_one(LEAKY[2]);
}

#[test]
fn a_run_of_slashes_between_users_and_the_name_is_redacted() {
    check_one(LEAKY[3]);
}

#[test]
fn a_run_of_slashes_between_home_and_the_name_is_redacted() {
    check_one(LEAKY[4]);
}

#[test]
fn a_file_url_with_host_localhost_is_redacted() {
    check_one(LEAKY[5]);
}

#[test]
fn a_file_url_with_another_host_is_redacted() {
    // May pass today: the spec adds example.org as the second host of the rule.
    check_one(LEAKY[6]);
}

#[test]
fn a_vscode_file_url_is_redacted() {
    check_one(LEAKY[7]);
}

#[test]
fn system_volumes_data_home_is_redacted() {
    check_one(LEAKY[8]);
}

#[test]
fn the_same_spellings_in_a_requirement_statement_and_an_acceptance_item_behave_the_same() {
    let text = LEAKY.join(" ; ");
    let d = fixture(&text, &[&text], &["echo x"]).deliver_docs();
    // The paths are only in the statement and the acceptance item (command is
    // `echo x`), so no csv cell can carry the tail: the name is forbidden in
    // all three documents, the tail is required in test-spec.md.
    for (name, doc) in d.all() {
        assert!(!doc.contains(NAME), "statement: {name} still has {NAME}");
    }
    assert!(
        md_code_spans(&d.spec_md)
            .iter()
            .filter(|s| s.contains("proj"))
            .count()
            >= 2,
        "the path tails survive in the statement and the acceptance spans"
    );
}

#[test]
fn control_the_plain_spellings_lose_the_name() {
    let d = fixture("s", &["a"], &CONTROL_LOSE).deliver_docs();
    assert_no_name_but_tail(&d, "plain spellings");
}

#[test]
fn control_paths_that_are_not_home_paths_are_kept_whole() {
    let pairs: Vec<(&str, &str)> = CONTROL_KEEP.iter().map(|c| (*c, *c)).collect();
    check_pairs(&pairs);
}

#[test]
fn a_home_shaped_http_route_is_redacted_like_a_home_path() {
    // Decision A3: `GET /home/settings` is the shape of a home path.
    check_pairs(&[("GET /home/settings", "GET ~")]);
}

// Re-anchored by fde-deliver3 (R4 and A9) and again by fde-deliver4 (R2, A8):
// the requirement changed, so the assertion changed; it is not weakened to
// pass. `/Volumes/<volume>/Users/<name>` is redacted, and since fde-deliver4 so
// is a volume name containing a blank. The sentence of section 4 that held the
// span `/Volumes/<ボリューム名>` no longer says a blank-containing name is not
// covered; it names what is still not covered, a volume name containing `/`
// (the span `/`), and keeps naming the redaction (`伏せ`) with a negation.
#[test]
fn section_four_says_that_volume_paths_are_not_redacted() {
    let d = fixture("s", &["a"], &["echo x"]).deliver_docs();
    let sec = section(&d.report_md, "4.");
    let span = "/Volumes/<ボリューム名>";
    let line = sec
        .lines()
        .find(|l| md_code_spans(l).iter().any(|s| s == span))
        .unwrap_or_else(|| panic!("no sentence of section 4 holds the span {span:?}:\n{sec}"));
    assert!(
        line.contains("伏せ"),
        "the sentence is about the redaction: {line}"
    );
    assert!(
        md_code_spans(line).iter().any(|s| s == "/"),
        "the sentence names the still-uncovered volume name containing `/` as a span: {line}"
    );
    assert!(
        ["ない", "されません", "対象外", "含まれ"]
            .iter()
            .any(|n| line.contains(n)),
        "the sentence says what is not covered: {line}"
    );
    assert!(
        !line.contains("伏せ字の対象に含まれず"),
        "the old sentence (a blank-containing name is not covered) must be gone: {line}"
    );
}

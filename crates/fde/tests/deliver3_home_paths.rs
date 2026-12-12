// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-deliver3: the home path rule covers `/users/<name>` in any
//! case, dot segments, `/var/home/<name>`, percent-encoded separators,
//! `vscode-insiders://file` and `/Volumes/<volume>` in front of the prefix.
//! Run: `cargo test -p fde --test deliver3_home_paths`.
//!
//! Each command is recorded as RED then GREEN in a human-ratified fixture
//! (ledger written directly, A1: no `fde evidence` inside a CMD) and
//! `fde deliver` runs for real; whole cells of traceability.csv are compared
//! and test-spec.md is read as whole code spans. `alice` must be in none of
//! the three documents.
//!
//! Decision A7, visible here on purpose: `GET /users/me` becomes `GET ~`. The
//! left boundary cannot tell an API route from a home path; the decision of
//! fde-deliver2 A3 (`GET /home/settings` becomes `GET ~`) extends to `/users/`.
//! A person can reverse the decision; then the test
//! `a_users_shaped_http_route_is_redacted_like_a_home_path` changes with it.
//!
//! Fails today: the lists of spellings (case, dot segments, `/var/home`,
//! encoded, volumes, vscode-insiders) and the statement/acceptance test.
//! Passes today: the not-changed list and the controls (except the
//! `/users/me` and the section 4 sentence, which fail today).

mod common;
mod deliver2_support;
mod deliver3_support;
mod deliver_support;
use deliver2_support::*;
use deliver3_support::*;
use deliver_support::*;

#[test]
fn users_in_any_case_and_dot_segments_and_var_home() {
    check(
        &[
            ("ls /users/alice/proj", "ls ~/proj"),
            ("ls /USERS/alice/proj", "ls ~/proj"),
            ("ls /./Users/alice/proj", "ls ~/proj"),
            ("ls /././Users/alice/proj", "ls ~/proj"),
            ("ls /Users/./alice/proj", "ls ~/proj"),
            ("ls /Users/././alice/proj", "ls ~/proj"),
            ("ls /./Users/./alice/proj", "ls ~/proj"),
            ("ls /var/home/alice/proj", "ls ~/proj"),
        ],
        &["alice"],
    );
}

#[test]
fn percent_encoded_separators() {
    check(
        &[
            ("open x?p=%2FUsers%2Falice%2Fproj", "open x?p=~%2Fproj"),
            ("open x?p=%2fUsers%2falice%2fproj", "open x?p=~%2fproj"),
            ("open x?p=%2fusers%2falice%2fproj", "open x?p=~%2fproj"),
            ("open x?p=/Users%2Falice%2Fproj", "open x?p=~%2Fproj"),
            ("open x?p=%2FUsers/alice/proj", "open x?p=~/proj"),
        ],
        &["alice"],
    );
}

#[test]
fn a_volume_in_front_of_the_prefix() {
    check(
        &[
            ("ls /Volumes/ExtDisk/Users/alice/proj", "ls ~/proj"),
            ("ls /volumes/Ext.Disk-2/Users/alice/proj", "ls ~/proj"),
            ("ls /Volumes/ExtDisk/home/alice/proj", "ls ~/proj"),
        ],
        &["alice"],
    );
}

#[test]
fn vscode_insiders_loses_the_name_and_keeps_the_tail() {
    // The exact look of the replacement (`/~`) is R5 (deliver3_url_look).
    let cmds = [
        "open vscode-insiders://file/Users/alice/proj",
        "open VSCODE-INSIDERS://file/Users/alice/proj",
    ];
    let d = fixture("s", &["a"], &cmds).deliver_docs();
    assert_absent(&d, "alice");
    let cs = cells(&d);
    assert!(
        cs.iter().all(|c| !c.contains("alice")) && cs.iter().any(|c| c.contains("proj")),
        "alice is lost and proj kept in the cells: {cs:?}"
    );
    assert!(d.spec_md.contains("proj"), "proj kept in test-spec.md");
}

#[test]
fn paths_that_are_not_home_paths_are_not_changed() {
    let same = [
        "ls /usersguide/x",
        "ls src/users/x",
        "ls /opt/users/x/y",
        "curl https://host/users/x",
        "ls src/./Users/x",
        "ls ./Users/x",
        "ls /opt/var/home/x/y",
        "ls /Volumes/ExtDisk/readme",
        "ls /Volumes/ExtDisk/data/Users/x",
        "ls src/Volumes/x/Users/y",
        "ls /users",
        "ls /var/home",
        "open x?p=src%2FUsers%2Fbob",
        "curl /api%2Fusers%2Fme",
    ];
    let pairs: Vec<(&str, &str)> = same.iter().map(|c| (*c, *c)).collect();
    check(&pairs, &[]);
}

#[test]
fn a_users_shaped_http_route_is_redacted_like_a_home_path() {
    // Decision A7: `GET /users/me` becomes `GET ~` (known over-redaction; the
    // left boundary cannot tell an API route from a home path; same trade-off
    // as fde-deliver2 A3 for `GET /home/settings`).
    check(&[("GET /users/me", "GET ~")], &[]);
}

#[test]
fn controls_that_pass_today_keep_passing() {
    check(
        &[
            ("ls /Users/alice/proj", "ls ~/proj"),
            ("ls /home/alice/proj", "ls ~/proj"),
            ("ls //Users/alice/proj", "ls ~/proj"),
            ("ls /System/Volumes/Data/Users/alice/proj", "ls ~/proj"),
            ("ls src/Users/models", "ls src/Users/models"),
            ("ls /opt/Users/x/y", "ls /opt/Users/x/y"),
        ],
        &["alice"],
    );
}

#[test]
fn a_statement_and_an_acceptance_item_behave_the_same_way() {
    let stmt =
        "list /users/alice/proj and /./Users/alice/proj and /Volumes/ExtDisk/Users/alice/proj now";
    let want = "list ~/proj and ~/proj and ~/proj now";
    let d = fixture(stmt, &[stmt], &["echo x"]).deliver_docs();
    let spans = md_code_spans(&d.spec_md);
    let n = spans.iter().filter(|s| *s == want).count();
    assert!(
        n >= 2,
        "statement and acceptance are both whole spans equal to {want:?} (found {n}); spans: {spans:?}"
    );
    assert!(
        spans.iter().all(|s| s != stmt),
        "the raw sentence is not a span"
    );
    assert_absent(&d, "alice");
}

#[test]
fn section_four_no_longer_says_that_volume_users_paths_are_not_redacted() {
    let d = fixture("s", &["a"], &["echo x"]).deliver_docs();
    let sec = section(&d.report_md, "4.");
    let old = "/Volumes/<ボリューム名>/Users/<名前>";
    assert!(
        sec.lines()
            .all(|l| !md_code_spans(l).iter().any(|s| s == old)),
        "no sentence of section 4 holds the span {old:?} any more:\n{sec}"
    );
    let span = "/Volumes/<ボリューム名>";
    let line = sec
        .lines()
        .find(|l| md_code_spans(l).iter().any(|s| s == span))
        .unwrap_or_else(|| panic!("no sentence of section 4 holds the span {span:?}:\n{sec}"));
    // Re-anchored by fde-deliver4 (R2, A8; the requirement changed, not to pass):
    // a volume name containing a blank is covered now, so the sentence no longer
    // says it is not covered; what is still not covered is a name containing `/`.
    assert!(
        !line.contains("伏せ字の対象に含まれず"),
        "the old sentence (a blank-containing volume name is not covered) must be gone: {line}"
    );
    assert!(
        md_code_spans(line).iter().any(|s| s == "/"),
        "the sentence names a volume name containing `/` as still not covered: {line}"
    );
}

#[test]
fn encoded_double_slash_and_dot_volume_spellings_lose_the_name() {
    for (cmd, name) in [
        ("cat %2F%2FUsers%2FbobE3", "bobE3"),
        ("cat x=%2F%2FUsers%2FbobE", "bobE"),
        ("a=%2F%2fhome%2FbobAS", "bobAS"),
        ("cat %2F%2fUsers/bobE19", "bobE19"),
        ("/./Volumes/V/Users/bobAU", "bobAU"),
        ("cat /./System/Volumes/Data/Users/bobE4", "bobE4"),
        ("file:///./Volumes/V/Users/bobE15", "bobE15"),
    ] {
        let d = fixture("s", &["a"], &[cmd]).deliver_docs();
        assert!(
            cells(&d).iter().all(|c| !c.contains(name)),
            "{cmd:?}: {name} survives in a cell: {:?}",
            cells(&d)
        );
        assert_absent(&d, name);
    }
}

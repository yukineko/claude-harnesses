// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-deliver3: the authentication scheme words `OAuth` and
//! `Negotiate` are skipped before a secret value, and a value that starts with
//! `-` after a whitespace-separated secret `--name` is a value (A5).
//! Run: `cargo test -p fde --test deliver3_scheme_dash`.
//!
//! Same fixture and checks as deliver3_separators (ledger written directly,
//! A1: no `fde evidence` inside any CMD; whole cells; whole spans; no
//! `sekretvalue` word in any of the three documents).
//!
//! Fails today: the scheme word group and the dash value group. Passes today:
//! the not-a-value group, the controls and the negative controls.
//!
//! Re-anchored by fde-deliver4 (R1, the requirement changed; not to make a test
//! pass): this file used to leave a secret that itself looks like a long option
//! (`--token --abc` leaving `--abc`) as "not claimed here". fde-deliver4 R1(a)
//! now decides that word is the value (tests/deliver4_values.rs), so the
//! `x --token --verbose` pin below was removed from the not-a-value list.

mod common;
mod deliver2_support;
mod deliver3_support;
mod deliver_support;
use deliver2_support::*;
use deliver3_support::*;

#[test]
fn oauth_and_negotiate_are_scheme_words() {
    check_secrets(&[
        (
            "x Authorization: OAuth sekretvalue20",
            "x Authorization: [REDACTED]",
        ),
        ("API_TOKEN: oauth sekretvalue21", "API_TOKEN: [REDACTED]"),
        (
            "x Authorization: Negotiate sekretvalue22",
            "x Authorization: [REDACTED]",
        ),
        (
            "API_TOKEN: NEGOTIATE sekretvalue23",
            "API_TOKEN: [REDACTED]",
        ),
    ]);
}

#[test]
fn a_dash_word_after_a_whitespace_separated_secret_flag_is_a_value() {
    check_secrets(&[
        ("x --token -sekretvalue24", "x --token [REDACTED]"),
        (
            "x --token -v --retries 3",
            "x --token [REDACTED] --retries 3",
        ),
        ("x --password -sekretvalue25 y", "x --password [REDACTED] y"),
    ]);
}

#[test]
fn these_dash_words_are_not_values() {
    let same = [
        "x --token -",
        "x --token-file -",
        "x --token -- run",
        "x --password-stdin -u alice",
    ];
    let pairs: Vec<(&str, &str)> = same.iter().map(|c| (*c, *c)).collect();
    check(&pairs, &["sekretvalue"]);
}

#[test]
fn controls_that_pass_today_keep_passing() {
    check_secrets(&[
        (
            "x --password-stdin sekretvalue47",
            "x --password-stdin [REDACTED]",
        ),
        ("x --token=-sekretvalue26", "x --token=[REDACTED]"),
        ("x --token sekretvalue27", "x --token [REDACTED]"),
        ("API_TOKEN: Bearer sekretvalue28", "API_TOKEN: [REDACTED]"),
        ("API_TOKEN: Digest sekretvalue29", "API_TOKEN: [REDACTED]"),
    ]);
}

#[test]
fn names_that_are_not_secret_names_are_not_changed() {
    let same = ["author: OAuth bob", "x --author -v"];
    let pairs: Vec<(&str, &str)> = same.iter().map(|c| (*c, *c)).collect();
    check(&pairs, &[]);
}

#[test]
fn a_line_break_after_a_scheme_word_or_after_triple_less_than_is_not_no_value() {
    for cmd in [
        "API_TOKEN: Bearer \nsekretA13",
        "API_TOKEN:\u{3000}Bearer\u{3000}\nsekretE9",
        "x --token <<<\nsekretE18",
    ] {
        let d = fixture("s", &["a"], &[cmd]).deliver_docs();
        for w in ["sekretA13", "sekretE9", "sekretE18"] {
            assert!(
                cells(&d).iter().all(|c| !c.contains(w)),
                "{cmd:?}: {w} survives in a cell: {:?}",
                cells(&d)
            );
            assert_absent(&d, w);
        }
    }
}

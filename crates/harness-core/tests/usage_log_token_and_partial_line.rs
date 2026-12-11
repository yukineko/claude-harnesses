//! Contract tests for `usage_log::Token` and for partial-line recovery in
//! `record_in` (a day file whose last byte is not `\n`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use chrono::{DateTime, TimeZone, Utc};
use harness_core::usage_log::{
    day_file, record_in, Event, InvalidToken, Kind, Outcome, Token, TOKEN_MAX_LEN,
};

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 7, 3, 4, 5).unwrap()
}

fn ev(name: &str) -> Event {
    Event {
        kind: Kind::Gate,
        name: Token::new(name).unwrap(),
        sub: None,
        outcome: Outcome::Allow,
        session: None,
        rule: None,
    }
}

fn rec(dir: &std::path::Path, name: &str) {
    let mut diag: Vec<u8> = Vec::new();
    record_in(dir, &ev(name), now(), &mut diag)
        .unwrap_or_else(|e| panic!("record_in({name}) must be Ok: {e}"));
}

// ---------- Token ----------

#[test]
fn token_accepts_identifier_shapes_and_as_str_roundtrips() {
    let max = "a".repeat(TOKEN_MAX_LEN);
    assert_eq!(TOKEN_MAX_LEN, 64);
    for s in [
        "blastguard",
        "specguard:run",
        "anthropic-skills:docx",
        "a",
        "x.y_z-1",
        max.as_str(),
    ] {
        let t = Token::new(s).unwrap_or_else(|e| panic!("{s:?} must be accepted: {e:?}"));
        assert_eq!(t.as_str(), s, "as_str must return the original string");
    }
}

#[test]
fn token_rejects_empty() {
    assert_eq!(Token::new("").unwrap_err(), InvalidToken::Empty);
}

#[test]
fn token_rejects_65_bytes_as_too_long() {
    let s = "a".repeat(65);
    assert_eq!(
        Token::new(&s).unwrap_err(),
        InvalidToken::TooLong { len: 65 },
        "65 bytes must be TooLong with len 65"
    );
}

#[test]
fn token_rejects_space_reporting_first_bad_char() {
    assert_eq!(
        Token::new("rm -rf /").unwrap_err(),
        InvalidToken::BadChar { ch: ' ' },
        "first disallowed char of a command-line-shaped string is the space"
    );
}

#[test]
fn token_rejects_slash_quote_newline_and_non_ascii() {
    for (s, ch) in [
        ("a/b", '/'),
        ("a\"b", '"'),
        ("a\nb", '\n'),
        ("caf\u{e9}", '\u{e9}'),
    ] {
        assert_eq!(
            Token::new(s).unwrap_err(),
            InvalidToken::BadChar { ch },
            "{s:?} must be rejected with BadChar {{ ch: {ch:?} }}"
        );
    }
}

// ---------- partial line ----------

fn lines(path: &std::path::Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    text.split_inclusive('\n')
        .map(|l| l.trim_end_matches('\n').to_string())
        .collect()
}

#[test]
fn partial_trailing_line_is_isolated_and_new_records_parse() {
    let dir = tempfile::tempdir().unwrap();
    let path = day_file(dir.path(), now());
    std::fs::write(&path, b"{\"v\":1,\"partial").unwrap();

    rec(dir.path(), "first");
    rec(dir.path(), "second");

    let ls = lines(&path);
    assert_eq!(
        ls.len(),
        3,
        "partial + 2 records must be 3 lines, got {ls:?}"
    );
    assert!(
        serde_json::from_str::<serde_json::Value>(&ls[0]).is_err(),
        "line 1 (the partial) must stay unparseable: {:?}",
        ls[0]
    );
    for (i, want) in [(1, "first"), (2, "second")] {
        let v: serde_json::Value = serde_json::from_str(&ls[i]).unwrap_or_else(|e| {
            panic!("line {} must parse independently: {e}: {:?}", i + 1, ls[i])
        });
        assert_eq!(v["name"], want, "line {} name", i + 1);
    }
}

#[test]
fn append_to_newline_terminated_file_adds_exactly_one_line_no_blank() {
    let dir = tempfile::tempdir().unwrap();
    let path = day_file(dir.path(), now());
    rec(dir.path(), "one");
    let before = lines(&path).len();
    assert_eq!(before, 1);
    rec(dir.path(), "two");
    let ls = lines(&path);
    assert_eq!(ls.len(), before + 1, "exactly one line added: {ls:?}");
    assert!(ls.iter().all(|l| !l.is_empty()), "no blank lines: {ls:?}");
}

#[test]
fn append_to_empty_file_creates_no_blank_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = day_file(dir.path(), now());
    std::fs::write(&path, b"").unwrap();
    rec(dir.path(), "solo");
    let ls = lines(&path);
    assert_eq!(ls.len(), 1, "empty file + 1 record = 1 line: {ls:?}");
    assert!(!ls[0].is_empty(), "first line must not be blank");
    let v: serde_json::Value = serde_json::from_str(&ls[0]).unwrap();
    assert_eq!(v["name"], "solo");
}

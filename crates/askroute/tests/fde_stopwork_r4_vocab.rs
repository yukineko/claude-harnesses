#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde tests for requirement R4 of spec harness-stopwork: new vocabulary lives
//! only in data/vocab.toml; no src/*.rs string literal equals a word of any
//! array that a4ed38244's vocab.toml did not have. The check is generated from
//! vocab.toml itself, so adding an array extends it automatically.
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml

use std::collections::BTreeSet;
use std::path::PathBuf;

/// Keys of data/vocab.toml at a4ed38244 (hardcoded so the test does not depend
/// on git history being present). Anything else is a "new" key.
const BASELINE_KEYS: [&str; 5] = [
    "question_marks",
    "trailing_ignored",
    "decision_heading_terms",
    "none_markers",
    "none_qualifiers",
];

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn vocab() -> toml::Table {
    let s = std::fs::read_to_string(crate_dir().join("data").join("vocab.toml")).unwrap();
    s.parse::<toml::Table>().expect("vocab.toml parses")
}

fn strings_of(v: &toml::Value, out: &mut Vec<String>) {
    match v {
        toml::Value::String(s) => out.push(s.clone()),
        toml::Value::Array(a) => a.iter().for_each(|x| strings_of(x, out)),
        toml::Value::Table(t) => t.values().for_each(|x| strings_of(x, out)),
        _ => {}
    }
}

/// (key, strings) for every array under a key that is not in the baseline.
fn new_arrays() -> Vec<(String, Vec<String>)> {
    vocab()
        .iter()
        .filter(|(k, v)| !BASELINE_KEYS.contains(&k.as_str()) && v.is_array())
        .map(|(k, v)| {
            let mut w = Vec::new();
            strings_of(v, &mut w);
            (k.clone(), w)
        })
        .collect()
}

/// True when `src` contains the token `"<word>"` (the whole literal is the word).
fn has_exact_literal(src: &str, word: &str) -> bool {
    src.contains(&format!("\"{word}\""))
}

fn src_files() -> Vec<(String, String)> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(crate_dir().join("src")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "rs") {
            v.push((
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            ));
        }
    }
    v
}

// ---- acceptance 1: generated scan; control that the scan can fail
#[test]
fn scan_control_detects_planted_literal_and_ignores_partial_match() {
    // control: the checker is able to fail (a planted exact literal is found) ...
    assert!(has_exact_literal("let x = \"残課題\";", "残課題"));
    // ... and a partial match is not an exact literal.
    assert!(!has_exact_literal("let x = \"残課題を探す\";", "残課題"));
    assert!(!has_exact_literal("let x = \"## 残課題\";", "残課題"));
}

#[test]
fn no_new_vocab_word_is_a_literal_in_src() {
    let arrays = new_arrays();
    assert!(
        !arrays.is_empty(),
        "vocab.toml has no array beyond a4ed38244's {BASELINE_KEYS:?}: nothing to generate the check from"
    );
    let files = src_files();
    let mut leaks = Vec::new();
    for (key, words) in &arrays {
        assert!(!words.is_empty(), "new array {key} is empty");
        for w in words {
            for (f, text) in &files {
                if has_exact_literal(text, w) {
                    leaks.push(format!("{f}: \"{w}\" (from vocab array {key})"));
                }
            }
        }
    }
    assert!(leaks.is_empty(), "vocabulary leaked into source: {leaks:?}");
}

// ---- acceptance 2: the three arrays exist, and the negation array is in the generated set
fn words_of_new(key_pred: impl Fn(&[String]) -> bool) -> Option<(String, Vec<String>)> {
    new_arrays().into_iter().find(|(_, w)| key_pred(w))
}

#[test]
fn vocab_has_remaining_work_array() {
    let heads = ["残課題", "残作業", "残っていること"];
    let found = words_of_new(|w| {
        heads
            .iter()
            .all(|h| w.iter().any(|x| !x.is_empty() && h.contains(x.as_str())))
    });
    assert!(
        found.is_some(),
        "no new array has a word inside each of {heads:?}; new arrays: {:?}",
        new_arrays()
    );
}

#[test]
fn vocab_has_done_qualifier_array() {
    let found = words_of_new(|w| {
        w.iter()
            .any(|x| !x.is_empty() && "完了した TODO".contains(x.as_str()))
            && !w.iter().any(|x| x == "未" || x == "not")
    });
    assert!(
        found.is_some(),
        "no done-qualifier array; new arrays: {:?}",
        new_arrays()
    );
}

#[test]
fn vocab_has_negation_marker_array_in_generated_set() {
    let want: BTreeSet<&str> = ["未", "ていない", "ない", "not"].into_iter().collect();
    let found = words_of_new(|w| {
        let have: BTreeSet<&str> = w.iter().map(String::as_str).collect();
        want.is_subset(&have)
    });
    let (key, _) = found.unwrap_or_else(|| {
        panic!(
            "no new array holds {want:?}; new arrays: {:?}",
            new_arrays()
        )
    });
    // The generated scan covers every new array, so this one is covered iff it is new.
    assert!(
        !BASELINE_KEYS.contains(&key.as_str()),
        "negation array {key} must be a new array"
    );
}

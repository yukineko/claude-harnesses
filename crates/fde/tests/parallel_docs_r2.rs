//! R2 (fde-parallel): grep-style assertions that need no sandbox and no
//! process, and that make the vacuous-run holes of the unit-test CMD
//! visible (libtest exits 0 when a filter matches nothing, so the existence of
//! the named unit tests is asserted here).
#![allow(clippy::panic)]

use std::fs;
use std::path::PathBuf;

fn crate_file(rel: &str) -> String {
    let p: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// Text of the `mod tests` block (from its header to the end of the file).
fn tests_module(rel: &str) -> String {
    let text = crate_file(rel);
    let at = text
        .find("mod tests")
        .unwrap_or_else(|| panic!("{rel} has no `mod tests`"));
    text[at..].to_string()
}

/// True when some `#[test]` is directly followed by `fn <prefix>...`.
fn has_test_fn_starting_with(module: &str, prefix: &str) -> bool {
    let lines: Vec<&str> = module.lines().map(str::trim).collect();
    lines.windows(2).any(|w| {
        w[0].starts_with("#[test]")
            && w[1]
                .strip_prefix("fn ")
                .is_some_and(|rest| rest.starts_with(prefix))
    })
}

#[test]
fn cargo_toml_declares_rust_version_1_89() {
    let t = crate_file("Cargo.toml");
    assert!(
        t.lines().any(|l| l.trim() == "rust-version = \"1.89\""),
        "crates/fde/Cargo.toml must set `rust-version = \"1.89\"` (File::try_lock needs it)"
    );
}

#[test]
fn classify_code_never_takes_the_evidence_lock() {
    let t = crate_file("src/classify.rs");
    let offenders: Vec<&str> = t
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .filter(|l| l.contains("evidence.lock"))
        .collect();
    assert!(
        offenders.is_empty(),
        "classify.rs code must not mention evidence.lock (lock order, R2(c)): {offenders:?}"
    );
}

#[test]
fn state_rs_doc_names_the_streak_lock_and_evidence_rs_doc_names_the_evidence_lock() {
    let state = crate_file("src/state.rs");
    assert!(
        state.contains("classify-streak.lock"),
        "state.rs must carry the lock-order prose naming `classify-streak.lock`"
    );
    let evidence = crate_file("src/evidence.rs");
    let module_doc: String = evidence
        .lines()
        .filter(|l| l.trim_start().starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        module_doc.contains("evidence.lock"),
        "evidence.rs module doc (`//!` lines) must name `evidence.lock`"
    );
}

#[test]
fn the_named_unit_tests_exist() {
    let state = tests_module("src/state.rs");
    assert!(
        has_test_fn_starting_with(&state, "locked_update"),
        "mod tests of src/state.rs needs a `#[test] fn locked_update...`"
    );
    let classify = tests_module("src/classify.rs");
    assert!(
        has_test_fn_starting_with(&classify, "concurrent"),
        "mod tests of src/classify.rs needs a `#[test] fn concurrent...`"
    );
}

#[test]
fn the_old_lost_append_prose_is_gone_and_the_lock_is_documented() {
    let evidence = crate_file("src/evidence.rs");
    assert!(
        !evidence
            .lines()
            .any(|l| l.contains("two concurrent recorders can lose one")),
        "evidence.rs must no longer say `two concurrent recorders can lose one`"
    );
    let readme = crate_file("README.ja.md");
    assert!(
        !readme.contains("can lose one of the two appends"),
        "README.ja.md must not say `can lose one of the two appends`"
    );
    assert!(
        !readme.contains("片方の追記が失われうる"),
        "README.ja.md must not say `片方の追記が失われうる`"
    );
    assert!(
        readme.contains("evidence.lock"),
        "README.ja.md must say what is done instead: `evidence.lock`"
    );
}

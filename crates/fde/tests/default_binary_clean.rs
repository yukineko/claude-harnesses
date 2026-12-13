//! R9 of spec env-confine (A26): the shipped (default-feature) `fde` binary must
//! not carry a grant-dir override. Run: `cargo test -p fde --test default_binary_clean`.
//!
//! The binary under test is `CARGO_BIN_EXE_fde`, i.e. the one cargo built for this
//! very test run with the default feature set (the CMD passes no `--features`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn cargo_toml() -> toml::Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let text = fs::read_to_string(&p).unwrap();
    text.parse::<toml::Value>().unwrap()
}

#[test]
fn default_binary_clean_has_no_grant_dir_flag() {
    let bin = fs::read(env!("CARGO_BIN_EXE_fde")).unwrap();
    assert!(!bin.is_empty(), "the fde binary is empty: cannot judge");
    assert!(
        !contains(&bin, b"--grant-dir"),
        "the default binary must not contain the string --grant-dir"
    );
}

#[test]
fn default_binary_clean_has_no_test_sandbox_exec_seam() {
    let bin = fs::read(env!("CARGO_BIN_EXE_fde")).unwrap();
    assert!(!bin.is_empty(), "the fde binary is empty: cannot judge");
    assert!(
        !contains(&bin, b"FDE_TEST_SANDBOX_EXEC"),
        "the default binary must not contain the FDE_TEST_SANDBOX_EXEC seam"
    );
}

#[test]
fn default_binary_clean_has_no_test_grant_home_seam() {
    let bin = fs::read(env!("CARGO_BIN_EXE_fde")).unwrap();
    assert!(!bin.is_empty(), "the fde binary is empty: cannot judge");
    assert!(
        !contains(&bin, b"FDE_TEST_GRANT_HOME"),
        "the default binary must not contain the string FDE_TEST_GRANT_HOME"
    );
}

#[test]
fn default_binary_clean_the_test_seam_is_a_feature_excluded_from_default() {
    let t = cargo_toml();
    let features = t
        .get("features")
        .and_then(|f| f.as_table())
        .expect("Cargo.toml must have a [features] table declaring test-grant-dir");
    assert!(
        features.contains_key("test-grant-dir"),
        "the non-default `test-grant-dir` feature is the only seam and must exist"
    );
    let default = features
        .get("default")
        .map(|d| d.as_array().expect("`default` must be an array").clone())
        .unwrap_or_default();
    for f in default {
        let name = f.as_str().expect("default feature names are strings");
        assert!(
            !name.contains("test-grant-dir"),
            "default features must not include test-grant-dir: {name}"
        );
    }
}

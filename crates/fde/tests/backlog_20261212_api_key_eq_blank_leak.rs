// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 2026-12-12 (N1): `x --token --api-key= sekretA4` keeps `sekretA4` in
//! the delivered documents, while the same word after `x --api-key= sekretD1`
//! alone is redacted. Run:
//! `cargo test -p fde --test backlog_20261212_api_key_eq_blank_leak`.
//!
//! Ledger written directly (no nested `fde evidence`), as deliver4b_values.rs.
//! Only absence of the secret word is asserted (the exact redacted cell is the
//! fixer's decision).

mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;
use deliver2_support::*;

#[test]
fn control_api_key_eq_blank_alone_redacts_its_value_word() {
    let d = fixture("s", &["a"], &["x --api-key= sekretD1"]).deliver_docs();
    assert_absent(&d, "sekretD1");
}

#[test]
#[ignore = "RED(bfe97266): sekretA4 survives in the delivered docs"]
fn a_secret_flag_then_api_key_eq_blank_does_not_leak_the_value_word() {
    let d = fixture("s", &["a"], &["x --token --api-key= sekretA4"]).deliver_docs();
    assert_absent(&d, "sekretA4");
}

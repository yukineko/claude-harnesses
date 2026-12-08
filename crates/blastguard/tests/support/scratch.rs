//! The fixed scratch root for tests that must place fixtures under the
//! platform's fixed temp root (backlog 00c6b369).
//!
//! These tests were written on macOS with the literal `/private/tmp`, which does
//! not exist on Linux: fixture creation failed with NotFound and the test never
//! reached a verdict. The root is the canonical form of `/tmp` (`/private/tmp`
//! on macOS, `/tmp` on Linux), via `support/fixed_tmp.rs`; `/tmp` is a fixed
//! temp root blastguard recognises (`src/scope.rs` TEMP_ROOTS), unlike
//! `std::env::temp_dir()` which can be a system path on some hosts.

#![allow(dead_code)]

#[path = "fixed_tmp.rs"]
mod fixed_tmp;

/// The scratch root as a string (no trailing slash).
pub fn scratch_root() -> String {
    fixed_tmp::canonical_fixed_temp_root_str()
}

/// `<scratch root>/<rest>`; an empty `rest` yields the root itself.
pub fn scratch_path(rest: &str) -> String {
    if rest.is_empty() {
        scratch_root()
    } else {
        format!("{}/{}", scratch_root(), rest)
    }
}

/// `s` with every `/private/tmp` spelled as the scratch root (command text and
/// expected strings that embed the fixed temp root).
pub fn fix(s: &str) -> String {
    s.replace("/private/tmp", &scratch_root())
}

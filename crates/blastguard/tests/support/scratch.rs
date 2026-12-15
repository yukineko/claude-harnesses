//! The fixed scratch root for tests that must place fixtures under the
//! platform's fixed temp root (backlog 00c6b369).
//!
//! These tests were written on macOS with the literal `/private/tmp`, which does
//! not exist on Linux: fixture creation failed with NotFound and the test never
//! reached a verdict. The root is the canonical form of `/tmp` (`/private/tmp`
//! on macOS, `/tmp` on Linux), via `support/fixed_tmp.rs`; `/tmp` is a fixed
//! temp root blastguard recognises (`src/scope.rs` TEMP_ROOTS), unlike
//! `std::env::temp_dir()` which can be a system path on some hosts.
//!
//! Exception (2026-12-15, fde-02a1dc14): when `$TMPDIR` canonicalises to a
//! directory strictly BELOW the fixed temp root, that directory is the root.
//! `fde evidence` runs its CMD with writes confined to a private
//! `TMPDIR=/tmp/fde-evidence-...` and every other part of `/tmp` read-only, so
//! the plain `/tmp/claude-wt-verify` fixtures panicked with ReadOnlyFilesystem
//! before reaching a verdict (and fde recorded that panic as a RED). A root
//! below `/tmp` is still under the fixed temp root blastguard recognises, so the
//! fixtures keep testing what they test. A `$TMPDIR` that is unset, unreadable,
//! equal to the fixed root or outside it (macOS `/var/folders/...`) changes
//! nothing: the root stays the canonical `/tmp`.

#![allow(dead_code)]

#[path = "fixed_tmp.rs"]
mod fixed_tmp;

/// The scratch root as a string (no trailing slash): `$TMPDIR` when it is a
/// directory strictly below the fixed temp root, else the fixed temp root.
pub fn scratch_root() -> String {
    let fixed = fixed_tmp::canonical_fixed_temp_root();
    let below = std::env::var_os("TMPDIR")
        .filter(|t| !t.is_empty())
        .and_then(|t| std::fs::canonicalize(t).ok())
        .filter(|c| c != &fixed && c.starts_with(&fixed) && c.is_dir());
    below.unwrap_or(fixed).display().to_string()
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

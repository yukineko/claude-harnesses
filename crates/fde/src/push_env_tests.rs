//! Unit tests for spec R13 (fde-delegate-all), final acceptance item.
//!
//! Interface the implementation must provide in `push_delegate.rs` (visible to
//! this child module via `use super::*`):
//!
//! * `fn child_env() -> Vec<(String, String)>` — the complete environment for
//!   every child process (git / overwatch) spawned by `push-grant`; nothing is
//!   inherited. HOME is the passwd `pw_dir` (never `$HOME`).
//! * `fn git_candidate_trusted(uid: u32, mode: u32) -> bool` — true only when
//!   the candidate is owned by root (uid 0) and neither group- nor
//!   world-writable (`mode` is `st_mode`).
//! * `fn select_trusted_git(candidates: &[PathBuf]) -> Option<PathBuf>` —
//!   first existing candidate that passes `git_candidate_trusted` using real
//!   metadata; `None` when none does (never falls back to PATH).

use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn child_env_is_exactly_the_fixed_set() {
    let home = harness_core::config::account_home().expect("pw_dir");
    let mut got = child_env();
    got.sort();
    let mut want: Vec<(String, String)> = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), home.display().to_string()),
        ("LANG".into(), "C".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
    ];
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn trusted_git_predicate_requires_root_and_no_group_world_write() {
    assert!(git_candidate_trusted(0, 0o100755));
    assert!(!git_candidate_trusted(501, 0o100755), "non-root owner");
    assert!(!git_candidate_trusted(0, 0o100775), "group-writable");
    assert!(!git_candidate_trusted(0, 0o100757), "world-writable");
}

#[test]
fn select_trusted_git_rejects_non_root_owned_and_writable_candidates() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("git");
    std::fs::write(&p, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Owned by the test user, not root (tests never run as root here).
    assert_eq!(select_trusted_git(&[p.clone()]), None);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(select_trusted_git(&[p]), None);
}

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
    assert_eq!(select_trusted_git(std::slice::from_ref(&p)), None);
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(select_trusted_git(&[p]), None);
}

// ---- overwatch registry resolver (spec R13 round 6) ----
//
// Interface: `fn resolve_overwatch(pw_dir: &Path) -> Result<PathBuf, String>`
// reads `<pw_dir>/.claude/plugins/installed_plugins.json`, requires exactly one
// `overwatch@<marketplace>` entry with one install record and returns
// `<installPath>/bin/overwatch`. Missing / unparseable / multi-entry registry
// is `Err(msg)` where `msg` contains "overwatch". PATH and cache scanning are
// never consulted.

fn registry_fixture(json: Option<&str>) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    if let Some(j) = json {
        let dir = d.path().join(".claude/plugins");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("installed_plugins.json"), j).unwrap();
    }
    d
}

fn entry(install: &std::path::Path) -> String {
    format!(
        r#"[{{"scope":"user","installPath":"{}","version":"1.0.0"}}]"#,
        install.display()
    )
}

#[test]
fn resolve_overwatch_returns_exact_install_path_bin() {
    let d = tempfile::tempdir().unwrap();
    let cache = d.path().join(".claude/plugins/cache/mk/overwatch");
    let installed = cache.join("1.0.0");
    let higher = cache.join("9.9.9");
    for v in [&installed, &higher] {
        std::fs::create_dir_all(v.join("bin")).unwrap();
        std::fs::write(v.join("bin/overwatch"), "#!/bin/sh\n").unwrap();
    }
    let fake_path = d.path().join("pathfirst");
    std::fs::create_dir_all(&fake_path).unwrap();
    std::fs::write(fake_path.join("overwatch"), "#!/bin/sh\n").unwrap();
    let json = format!(
        r#"{{"version":2,"plugins":{{"overwatch@mk":{},"other@mk":{}}}}}"#,
        entry(&installed),
        entry(&higher)
    );
    let plugins = d.path().join(".claude/plugins");
    std::fs::write(plugins.join("installed_plugins.json"), json).unwrap();
    let got = resolve_overwatch(d.path()).expect("resolves");
    assert_eq!(got, installed.join("bin/overwatch"));
}

#[test]
fn resolve_overwatch_missing_registry_names_overwatch() {
    let d = registry_fixture(None);
    let e = resolve_overwatch(d.path()).expect_err("missing registry");
    assert!(e.contains("overwatch"), "{e}");
}

#[test]
fn resolve_overwatch_unparseable_registry_names_overwatch() {
    let d = registry_fixture(Some("{ not json"));
    let e = resolve_overwatch(d.path()).expect_err("unparseable");
    assert!(e.contains("overwatch"), "{e}");
}

#[test]
fn resolve_overwatch_multiple_entries_names_overwatch() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a");
    let b = d.path().join("b");
    let json = format!(
        r#"{{"version":2,"plugins":{{"overwatch@m1":{},"overwatch@m2":{}}}}}"#,
        entry(&a),
        entry(&b)
    );
    let d2 = registry_fixture(Some(&json));
    let e = resolve_overwatch(d2.path()).expect_err("two entries");
    assert!(e.contains("overwatch"), "{e}");
    let two_records = format!(
        r#"{{"version":2,"plugins":{{"overwatch@m1":[{{"installPath":"{}"}},{{"installPath":"{}"}}]}}}}"#,
        a.display(),
        b.display()
    );
    let d3 = registry_fixture(Some(&two_records));
    let e = resolve_overwatch(d3.path()).expect_err("two records");
    assert!(e.contains("overwatch"), "{e}");
}

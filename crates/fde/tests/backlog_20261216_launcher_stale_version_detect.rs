// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16, DoD-C1 run1 S2): the session PATH keeps the plugin's
//! version dir from session start (e.g. ~/.claude/plugins/cache/yukineko/fde/0.1.276/bin),
//! so after a rollout and /reload-plugins a stale `fde` can still be the one invoked
//! (a later /reload-plugins moved it 0.1.288 -> 0.1.292). Nothing in the launcher
//! (crates/fde/bin/fde) tells the caller its own version dir is older than the newest
//! sibling version dir in the same cache.
//!
//! Contract fixed here: when `bin/fde` runs from `<cache>/fde/<old>/bin` and a newer
//! `<cache>/fde/<new>/bin` sibling exists, `fde --version` still runs the bundled binary
//! (exit status and stdout from the binary) and ALSO writes a stale-version notice naming
//! both versions to stderr. Control: with no newer sibling there is no notice.
//!
//! Run: `cargo test -p fde --test backlog_20261216_launcher_stale_version_detect -- --ignored`.
//!
//! Does not prove: which mechanism is chosen (stderr notice, a stable launcher path used by
//! SKILL.md, ...), that the notice reaches the model or the user (hook stderr is invisible),
//! or the behaviour of the other subcommands.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn host_binary_name() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    format!("fde-{os}-{arch}")
}

fn stub(dir: &Path) {
    let p = dir.join(host_binary_name());
    fs::write(&p, "#!/bin/sh\necho stub-fde-ran\nexit 0\n").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}

fn layout(base: &Path, with_newer: bool) -> PathBuf {
    let old = base.join("yukineko/fde/0.1.276/bin");
    fs::create_dir_all(&old).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("bin")
        .join("fde");
    fs::copy(src, old.join("fde")).unwrap();
    stub(&old);
    if with_newer {
        let new = base.join("yukineko/fde/0.1.292/bin");
        fs::create_dir_all(&new).unwrap();
        stub(&new);
    }
    old.join("fde")
}

fn run(launcher: &Path) -> (Option<i32>, String, String) {
    let o = Command::new("sh")
        .arg(launcher)
        .arg("--version")
        .output()
        .unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
#[ignore = "RED(0e4309c8): backlog 2026-12-16 S2, launcher cannot detect that a newer plugin version dir exists"]
fn launcher_reports_a_newer_sibling_version_dir() {
    let base = std::env::temp_dir().join(format!("fde-stale-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let (code, out, err) = run(&layout(&base, true));
    assert_eq!(code, Some(0), "the bundled binary must still run: {err}");
    assert!(
        out.contains("stub-fde-ran"),
        "stdout from the binary: {out}"
    );
    assert!(
        err.contains("0.1.276") && err.contains("0.1.292"),
        "stderr must name the running version 0.1.276 and the newer 0.1.292, got: {err:?}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// Control (passes today): no newer sibling means no notice.
#[test]
fn launcher_is_silent_without_a_newer_sibling() {
    let base = std::env::temp_dir().join(format!("fde-stale-ctl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let (code, out, err) = run(&layout(&base, false));
    assert_eq!(code, Some(0));
    assert!(out.contains("stub-fde-ran"));
    assert!(!err.contains("0.1.292"), "unexpected notice: {err:?}");
    let _ = fs::remove_dir_all(&base);
}

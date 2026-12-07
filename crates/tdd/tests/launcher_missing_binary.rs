// このファイルは丸ごと integration test なので unwrap/expect を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `bin/tdd` (the POSIX launcher) when NO per-platform binary is bundled for
//! the host: every subcommand exits non-zero instead of printing an empty
//! result that reads as data (`verify` / `oracle` carry their verdict in the
//! exit code, so a silent exit 0 would certify an unexamined F->P transition).
//! The Stop-hook branches were removed with the tdd Stop gate (2026-12-08).

use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug)]
#[allow(dead_code)]
struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn launcher_src() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("bin")
        .join("tdd")
}

/// Host triple the launcher computes, so the anti-vacuity control can plant a
/// stub under exactly the name the launcher looks for.
fn host_binary_name() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "windows",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    let ext = if os == "windows" { ".exe" } else { "" };
    format!("tdd-{os}-{arch}{ext}")
}

/// Run the real launcher from a directory that provably contains no
/// `tdd-<os>-<arch>` sibling, so the missing-binary path is taken on every
/// platform (the repo's own `bin/` may hold a built binary after a rollout).
fn run(args: &[&str], stdin: &str) -> Run {
    let home = tempfile::tempdir().expect("home tempdir");
    run_in(home.path(), args, stdin)
}

/// Same, but with an explicit `HOME` so several launcher runs can share one
/// failure-streak marker store. `HOME` is always a tempdir and
/// `CLAUDE_CODE_SESSION_ID` is always removed, so a test never writes a marker
/// into the real home nor keys on the live session.
fn run_in(home: &std::path::Path, args: &[&str], stdin: &str) -> Run {
    let dir = tempfile::tempdir().expect("tempdir");
    let launcher = dir.path().join("tdd");
    std::fs::copy(launcher_src(), &launcher).expect("copy launcher");

    let mut child = harness_core::git_env::scrub(&mut Command::new("sh"))
        .arg(&launcher)
        .args(args)
        .env("HOME", home)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sh");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(stdin.as_bytes())
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

// ----------------------------------------------------------------- verdict

/// A live Stop event with no binary must BLOCK, not certify the stop.
#[test]
fn cli_subcommands_exit_nonzero_rather_than_printing_an_empty_result() {
    for args in [
        vec!["verify", "--task", "t1"],
        vec!["oracle", "--task", "t1"],
        vec!["init"],
        vec![],
    ] {
        let r = run(&args, "");
        assert_ne!(
            r.code,
            0,
            "`tdd {}` must not report success it did not earn: {r:?}",
            args.join(" "),
        );
    }
}

// ------------------------------------------------------------- anti-vacuity

/// Without this control the assertions above would still pass if the launcher
/// were broken outright (syntax error, or an unconditional non-zero exit that
/// never execs). Plant a stub under the host triple and prove the launcher
/// still execs it, forwards argv, and propagates its exit code.
#[test]
fn control_launcher_still_execs_the_host_binary_when_it_is_present() {
    let dir = tempfile::tempdir().expect("tempdir");
    let launcher = dir.path().join("tdd");
    std::fs::copy(launcher_src(), &launcher).expect("copy launcher");

    let stub = dir.path().join(host_binary_name());
    std::fs::write(&stub, "#!/bin/sh\necho \"STUB-RAN:$*\"\nexit 0\n").expect("write stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    let out = harness_core::git_env::scrub(&mut Command::new("sh"))
        .arg(&launcher)
        .args(["verify"])
        .stdin(Stdio::null())
        .output()
        .expect("spawn sh");
    assert_eq!(
        out.status.code(),
        Some(0),
        "with the host binary present the launcher must exec it and pass its \
         exit code through: {}",
        String::from_utf8_lossy(&out.stderr),
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "STUB-RAN:verify",
        "argv must reach the host binary unchanged",
    );
}

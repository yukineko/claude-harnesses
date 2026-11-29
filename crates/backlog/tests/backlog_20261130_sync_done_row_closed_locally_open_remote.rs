#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `backlog sync` plans nothing for a DONE row (archived in
//! `tasks.done.toml`) whose issue is still OPEN on GitHub when the row carries
//! a stale `issue_closed_at`.
//!
//! Observed 2026-11-30 on this repo: 12 OPEN issues (#1580 #1582 #1583 #1585
//! #1586 #1894 #1897 #1898 #1908 #1909 #1927 #1928) whose rows sit in
//! `.backlog/tasks.done.toml` with `status = "done"` AND
//! `issue_closed_at = <ts>` (e.g. #1580: 1794099779), yet the dry run printed
//! "sync plan: 0 issue(s) to create, 0 issue(s) to close".
//!
//! Root cause (read, not assumed): `store::load` DOES union the done file
//! (`load_union`), so archived rows are seen. But `sync_plan`'s close arms are
//! `(STATUS_DONE, Some(n), None)` / `(STATUS_CANCELLED, Some(n), None)`: a done
//! row with `issue_closed_at = Some(_)` falls through to no action, and the
//! only remote-state read (`github::remote_reopens`) covers pending/failed
//! rows alone. The local `issue_closed_at` is trusted without confirming the
//! remote, so a stale/false record hides an open issue forever.
//!
//! The control (same store shape, no `issue_closed_at`) proves the done file is
//! read and the close arm prints; only the remote-state check is missing.
//!
//! Repro: cargo test -p backlog --test backlog_20261130_sync_done_row_closed_locally_open_remote -- --include-ignored
mod common;

use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

fn tool_path(name: &str) -> PathBuf {
    for d in std::env::var("PATH").unwrap().split(':') {
        let p = PathBuf::from(d).join(name);
        if p.exists() {
            return p;
        }
    }
    panic!("no {name} on PATH");
}

/// Dry-run `backlog sync` against a store whose only row is a done row in the
/// done file; `closed_line` is spliced in (empty or an `issue_closed_at` line).
/// The stub `gh` reports EVERY issue as OPEN on the remote.
fn dry_run_sync(tag: &str, closed_line: &str) -> String {
    let t = std::env::temp_dir().join(format!("bl-20261130-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    let (home, bin, repo) = (t.join("home"), t.join("bin"), t.join("repo"));
    for d in [&home, &bin, &repo] {
        std::fs::create_dir_all(d).unwrap();
    }
    symlink(tool_path("git"), bin.join("git")).unwrap();
    let stub = "#!/bin/sh\n\
        case \"$*\" in\n\
        *list*) echo '[{\"number\":1580,\"state\":\"OPEN\"}]' ;;\n\
        *api*) echo '[{\"number\":1580,\"state\":\"open\"}]' ;;\n\
        *) echo '{\"number\":1580,\"state\":\"OPEN\"}' ;;\n\
        esac\nexit 0\n";
    std::fs::write(bin.join("gh"), stub).unwrap();
    std::fs::set_permissions(
        bin.join("gh"),
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .unwrap();
    common::linked_checkout(&repo);
    assert!(harness_core::git_env::scrub(&mut Command::new("git"))
        .args(["remote", "add", "origin", "https://github.com/o/r.git"])
        .current_dir(&repo)
        .env("HOME", &home)
        .status()
        .unwrap()
        .success());
    std::fs::create_dir_all(repo.join(".backlog")).unwrap();
    std::fs::write(repo.join(".backlog/tasks.toml"), "").unwrap();
    std::fs::write(
        repo.join(".backlog/tasks.done.toml"),
        format!(
            r#"[[task]]
id = "done1580"
title = "done and archived, issue still open on GitHub"
project = "/repo"
tags = []
status = "done"
notes = ""
created_at = 2
updated_at = 2
weight = 0.0
issue_number = 1580
issue_url = "https://github.com/o/r/issues/1580"
{closed_line}
"#
        ),
    )
    .unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_backlog"))
        .arg("sync")
        .current_dir(&repo)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &bin)
        .output()
        .unwrap();
    let out = format!(
        "code={:?}\nstdout={}\nstderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(o.status.code(), Some(0), "dry-run sync must run: {out}");
    out
}

#[test]
fn control_done_file_row_without_recorded_close_is_planned_for_close() {
    let out = dry_run_sync("ctrl", "");
    assert!(
        out.contains("done1580") && out.contains("#1580"),
        "control: an archived done row with no issue_closed_at must be planned for close: {out}"
    );
}

#[test]
#[ignore = "RED: sync_plan trusts a stale local issue_closed_at on done rows; remote OPEN issue is never planned for close"]
fn done_row_with_stale_closed_at_and_open_remote_is_planned_for_close() {
    let out = dry_run_sync("stale", "issue_closed_at = 1794099779");
    assert!(
        out.contains("done1580") && out.contains("#1580"),
        "done1580 is done locally with issue_closed_at set, but #1580 is OPEN on \
         GitHub; the dry run must plan to close it instead of reporting nothing: {out}"
    );
}

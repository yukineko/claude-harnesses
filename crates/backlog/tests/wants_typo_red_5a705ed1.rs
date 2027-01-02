#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 5a705ed1 F2: a `wants.toml` whose table name is misspelled
//! (`[[wants]]`) is read as an EMPTY list, so `next --claim` claims a p2 past
//! the ready want it could not see. Undetermined must restrict (CLAUDE.md §3).
//! Does not prove: F3-F5 of the same backlog row, or other unknown keys.

mod want_support;
use want_support::*;

#[test]
#[ignore = "backlog RED: [[wants]] in wants.toml is read as empty and a p2 is claimed"]
fn misspelled_want_table_does_not_let_a_p2_be_claimed() {
    let fx = fixture();
    let want_id = ready_want(&fx, "export spreadsheet feature");
    let project = fx.linked.to_str().unwrap();
    let (c, o, e) = run(
        &fx,
        &fx.linked,
        &[
            "add",
            "--title",
            "tiny label typo",
            "--project",
            project,
            "--priority",
            "p2",
            "--repro-test",
            "bash tests/red.sh",
        ],
    );
    assert_eq!(c, 0, "control: issue add: {o:?} {e:?}");

    let path = wants_path(&fx.linked);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[[want]]"), "control: {want_id}: {text}");
    std::fs::write(&path, text.replace("[[want]]", "[[wants]]")).unwrap();
    commit_all(&fx, "typo");

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .args(["next", "--claim"])
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("BACKLOG_DISABLE")
        .env("CLAUDE_CODE_SESSION_ID", "sess-5a705ed1")
        .current_dir(&fx.linked)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("backlog runs");
    assert!(
        !out.status.success(),
        "an unreadable wants list must refuse the claim, got exit 0: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

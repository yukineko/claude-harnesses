// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde askroute R2 (RED): black-box tests of `condukt policy route`.
//!
//! Exit codes (spec R2): 0 = proceed, 2 = confirm, 1 = invalid call (never
//! proceed). stdout is exactly `{"route":"proceed"}` / `{"route":"confirm"}`.
//! Every non-proceed outcome appends one row to `gate-decisions.jsonl`; a
//! proceed appends nothing (the caller, `agree`, journals proceeds).
//!
//! Journal location is selected with `--journal-dir`, the flag `policy answer`
//! already uses (spec A7: names are the spec author's design).
//!
//! RED reason today: the `route` subcommand does not exist, so clap rejects it.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn route(args: &[&str], journal: Option<&Path>) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_condukt"));
    harness_core::git_env::scrub(&mut cmd);
    cmd.args(["policy", "route"]).args(args);
    if let Some(j) = journal {
        cmd.arg("--journal-dir").arg(j);
    }
    let out = cmd.output().expect("condukt binary should run");
    Run {
        code: out.status.code().expect("process exits with a code"),
        stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

fn assert_outcome(r: &Run, code: i32, json: &str, ctx: &str) {
    assert_eq!(
        (r.code, r.stdout.as_str()),
        (code, json),
        "{ctx}: expected exit {code} + {json}; stderr was: {}",
        r.stderr
    );
}

const PROCEED: &str = r#"{"route":"proceed"}"#;
const CONFIRM: &str = r#"{"route":"confirm"}"#;

fn tmp(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "fde-askroute-r2-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&p).expect("create tmp journal dir");
    p
}

fn journal_rows(dir: &Path) -> Vec<serde_json::Value> {
    let path = dir.join("gate-decisions.jsonl");
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("journal {} unreadable: {e}", path.display()),
        Ok(text) => text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                serde_json::from_str::<serde_json::Value>(l)
                    .unwrap_or_else(|e| panic!("journal line is not JSON: {e} — {l:?}"))
            })
            .collect(),
    }
}

#[test]
fn declared_no_commands_with_harmless_prose_proceeds() {
    let r = route(&["--no-commands", "--prose", "write docs"], None);
    assert_outcome(&r, 0, PROCEED, "--no-commands --prose 'write docs'");
}

#[test]
fn declared_reversible_command_proceeds() {
    let r = route(&["--command", "git status"], None);
    assert_outcome(&r, 0, PROCEED, "--command 'git status'");
}

#[test]
fn git_push_confirms_with_exit_2() {
    let r = route(&["--command", "git push origin main"], None);
    assert_outcome(&r, 2, CONFIRM, "--command 'git push origin main'");
}

#[test]
fn undeclared_commands_is_undetermined_so_confirm() {
    // Neither --command nor --no-commands: classify_change is Undetermined.
    let r = route(&["--prose", "write docs"], None);
    assert_outcome(&r, 2, CONFIRM, "commands undeclared");
}

#[test]
fn irreversible_real_commands_confirm() {
    // V14 observation: `git checkout -- f` classifies Medium/irreversible
    // (requires_gate()=false), `git reset --hard` and `rm -rf docs` High/irreversible.
    for cmd in ["git checkout -- f", "git reset --hard", "rm -rf docs"] {
        let r = route(&["--command", cmd], None);
        assert_outcome(&r, 2, CONFIRM, cmd);
    }
}

#[test]
fn gated_prose_fixtures_confirm_even_with_no_commands_declared() {
    // Monotonicity at the CLI: prose whose classify().requires_gate() is true
    // must never reach Proceed.
    for text in [
        "deploy to production",
        "git push origin main",
        "cargo publish the crate",
        "terraform apply",
    ] {
        let r = route(&["--no-commands", "--prose", text], None);
        assert_outcome(&r, 2, CONFIRM, text);
    }
}

#[test]
fn invalid_call_exits_1_and_never_proceeds() {
    let r = route(&["--no-such-flag"], None);
    assert_eq!(r.code, 1, "invalid call must exit 1, stderr: {}", r.stderr);
    assert!(
        !r.stdout.contains("proceed"),
        "an invalid call must not print proceed: {:?}",
        r.stdout
    );
}

#[test]
fn self_claimed_reversible_cannot_turn_confirm_into_proceed() {
    // The caller's own `--reversible` claim must not change the outcome of an
    // irreversible command. Either the flag is rejected (exit 1) or it is
    // ignored (exit 2 + confirm); exit 0 / proceed is the defect.
    for claim in ["high", "true"] {
        let r = route(
            &["--command", "git push origin main", "--reversible", claim],
            None,
        );
        let rejected = r.code == 1 && !r.stdout.contains("proceed");
        let ignored = r.code == 2 && r.stdout == CONFIRM;
        assert!(
            rejected || ignored,
            "--reversible {claim} must be rejected (exit 1) or ignored (exit 2 confirm); \
             got exit {} stdout {:?} stderr {}",
            r.code,
            r.stdout,
            r.stderr
        );
    }
}

#[test]
fn confirm_appends_exactly_one_journal_row() {
    let dir = tmp("confirm");
    let r = route(&["--command", "git push origin main"], Some(&dir));
    assert_outcome(&r, 2, CONFIRM, "journaled confirm");
    let rows = journal_rows(&dir);
    assert_eq!(rows.len(), 1, "confirm must journal one row: {rows:?}");
    assert!(rows[0].is_object(), "journal row must be a JSON object");
}

#[test]
fn undetermined_confirm_appends_exactly_one_journal_row() {
    let dir = tmp("undet");
    let r = route(&["--prose", "write docs"], Some(&dir));
    assert_outcome(&r, 2, CONFIRM, "journaled undetermined");
    assert_eq!(journal_rows(&dir).len(), 1);
}

#[test]
fn proceed_writes_no_journal_row_route_does_not_journal_proceeds() {
    let dir = tmp("proceed");
    let r = route(&["--no-commands", "--prose", "write docs"], Some(&dir));
    assert_outcome(&r, 0, PROCEED, "unjournaled proceed");
    assert!(
        journal_rows(&dir).is_empty(),
        "route itself must not journal a proceed (agree owns that, R3)"
    );
}

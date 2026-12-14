#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Fixed in condukt 0.7.537 (6448ad85, 40e683bc); kept as regression guards, not ignored.
//! Originally RED (2026-12-13, p2 findings 6 and 7 from fde harness-askroute verifiers),
//! both about `condukt policy agree` (crates/condukt/src/askroute.rs).
//!
//! 6. `--dry-run` "reports the agreement but tells the caller to stop", yet
//!    `run_agree` appends the auto row 「この計画で進む」 to gate-decisions.jsonl
//!    BEFORE it looks at `dry_run`. overwatch then counts an approval that was
//!    never acted on.
//! 7. A task declared `class:"gated"` ("Requires an approval gate ... Never
//!    auto-run", model.rs) with `commands: []` and prose that is not a
//!    deploy-word string resolves (exit 0): `evaluate` never reads `t.class`,
//!    so the human's Phase 3 view is skipped.

use std::path::PathBuf;
use std::process::Command;

struct Sb {
    tmp: tempfile::TempDir,
}

impl Sb {
    fn new() -> Sb {
        Sb {
            tmp: tempfile::tempdir().unwrap(),
        }
    }
    fn journal_dir(&self) -> PathBuf {
        let d = self.tmp.path().join("journal");
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

/// (exit code, stdout, stderr) of `condukt policy agree` on `dec`.
fn agree(sb: &Sb, dec: &str, extra: &[&str]) -> (i32, String, String) {
    let f = sb.tmp.path().join("dec.json");
    std::fs::write(&f, dec).unwrap();
    let j = sb.journal_dir();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_condukt"));
    harness_core::git_env::scrub(&mut cmd);
    cmd.args(["policy", "agree", "--file"])
        .arg(&f)
        .arg("--journal-dir")
        .arg(&j)
        .args(extra)
        .current_dir(sb.tmp.path())
        .env("HOME", sb.tmp.path().join("home"))
        .env("HARNESS_AUTONOMY_DIR", sb.tmp.path().join("autonomy"))
        .env("CONDUKT_AUTONOMOUS", "0")
        .env_remove("HARNESS_AUTONOMOUS");
    let out = cmd.output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    )
}

fn journal_lines(sb: &Sb) -> Vec<String> {
    let p = sb.journal_dir().join("gate-decisions.jsonl");
    match std::fs::read_to_string(p) {
        Ok(t) => t
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(str::to_string)
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn dry_run_must_not_journal_an_auto_approval() {
    let sb = Sb::new();
    let dec = r#"{"goal":"g","tasks":[{"id":"a","touched_files":["src/a.rs"],"class":"parallel","commands":[]}]}"#;
    let (code, out, err) = agree(&sb, dec, &["--dry-run"]);
    assert_eq!(
        code, 0,
        "precondition (dry-run resolves): stdout={out:?} stderr={err:?}"
    );
    assert!(
        out.contains("\"dry_run\":true"),
        "precondition: dry_run surfaced: {out:?}"
    );
    let rows = journal_lines(&sb);
    assert!(
        rows.is_empty(),
        "--dry-run journaled an auto approval that will never be acted on: {rows:?}"
    );
}

#[test]
fn gated_class_without_commands_must_not_resolve() {
    let sb = Sb::new();
    let dec = r#"{"goal":"g","tasks":[{"id":"g1","title":"push release","touched_files":["notes.md"],"class":"gated","commands":[]}]}"#;
    let (code, out, err) = agree(&sb, dec, &[]);
    assert_ne!(
        code, 0,
        "a class:gated task resolved without the human's Phase 3 view: stdout={out:?} stderr={err:?}"
    );
}

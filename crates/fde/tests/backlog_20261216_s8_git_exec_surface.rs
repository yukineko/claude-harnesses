// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (hole A, independent review 2026-12-16, follow-up to defect S8): for a registered
//! but unratified fde target, `read_only_for_unratified` (crates/fde/src/bashwords.rs) lets
//! `git -C <target> status|diff|show|blame|log -p` through. Per git's documented behavior these
//! can run external programs named in the target's `.git/config` (`core.fsmonitor`,
//! `diff.external`, textconv drivers) and `status`/`diff` refresh `.git/index`; the documented
//! policy is "nothing is executed or written in an unratified target". That an external program
//! actually runs was NOT observed here (explained from git's specification); this test pins the
//! gate's decision only. Expected: the gate does not allow these (exit 2).
//!
//! Run: `cargo test -p fde --test backlog_20261216_s8_git_exec_surface -- --ignored`.
//!
//! Does not prove: that git executes anything, `.gitattributes` filter/textconv, a gitfile that
//! reaches outside the target, ratified-target behavior.

mod common;

use std::path::Path;
use std::process::Output;

use common::{code, pretooluse_payload, run_gate, show, Engagement};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate(e: &Engagement, cwd: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    run_gate(cwd, &e.state.path, p.as_bytes())
}

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    assert_eq!(code(&e.fde(&["status"])), Some(1), "fixture: unratified");
    e
}

fn failures(e: &Engagement, cwd: &Path, cmds: &[String], want_allow: bool) -> Vec<String> {
    let mut f = vec![];
    for c in cmds {
        let out = gate(e, cwd, c);
        let allowed = decision(&out).as_deref() == Some("allow") && code(&out) == Some(0);
        let denied = decision(&out).as_deref() != Some("allow") && code(&out) == Some(2);
        if (want_allow && !allowed) || (!want_allow && !denied) {
            f.push(format!("{c}: {}", show(&out)));
        }
    }
    f
}

/// RED: git subcommands / options that can execute repo-configured programs or refresh the
/// index must not be allowed for the unratified target.
#[test]
#[ignore = "RED(0fb41225): repro for hole A: git status/diff/show/blame/log -p allowed for unratified target"]
fn git_exec_or_index_touching_forms_are_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    let cmds = vec![
        format!("git -C {t} status"),
        format!("git -C {t} status --porcelain"),
        format!("git -C {t} diff"),
        format!("git -C {t} diff --cached"),
        format!("git -C {t} show"),
        format!("git -C {t} show HEAD"),
        format!("git -C {t} blame README.md"),
        format!("git -C {t} grep foo"),
        format!("git -C {t} log -p"),
        format!("git -C {t} log --stat"),
        format!("git -C {t} log --name-only"),
        format!("git -C {t} log --follow README.md"),
    ];
    let f = failures(&e, &cwd.path, &cmds, false);
    assert!(f.is_empty(), "must be denied (exit 2):\n{}", f.join("\n"));
}

/// Regression guard: the simple read-only forms stay allowed.
#[test]
fn guard_simple_git_reads_stay_allowed() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    let cmds = vec![
        format!("git -C {t} log --oneline"),
        format!("git -C {t} log -n 3 --oneline"),
        format!("git -C {t} rev-parse HEAD"),
        format!("git -C {t} ls-files"),
        format!("git -C {t} cat-file -p HEAD"),
    ];
    let f = failures(&e, &cwd.path, &cmds, true);
    assert!(
        f.is_empty(),
        "must stay allowed (exit 0):\n{}",
        f.join("\n")
    );
}

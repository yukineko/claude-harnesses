// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Hole A regression (was RED, backlog 0fb41225; hole A, independent review 2026-12-16, follow-up to defect S8): for a registered
//! but unratified fde target, `read_only_for_unratified` (crates/fde/src/bashwords.rs) lets
//! `git -C <target> status|diff|show|blame|log -p` through. Per git's documented behavior these
//! can run external programs named in the target's `.git/config` (`core.fsmonitor`,
//! `diff.external`, textconv drivers) and `status`/`diff` refresh `.git/index`; the documented
//! policy is "nothing is executed or written in an unratified target". That an external program
//! actually runs was NOT observed here (explained from git's specification); this test pins the
//! gate's decision only. Expected: the gate does not allow these (exit 2).
//!
//! Run: `cargo test -p fde --test backlog_20261216_s8_git_exec_surface`.
//!
//! Does not prove: that git executes anything, `.gitattributes` filter/textconv, a gitfile that
//! reaches outside the target, ratified-target behavior.

mod common;

#[path = "common/skill_doc.rs"]
mod skill_doc;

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

/// git subcommands / options that can execute repo-configured programs or refresh the index, and
/// every form outside the allowlist, must not be allowed for the unratified target (exit 2).
#[test]
fn git_exec_or_index_touching_forms_are_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    let tails = [
        "status",
        "status --porcelain",
        "diff",
        "diff --cached",
        "show",
        "show HEAD",
        "blame README.md",
        "grep foo",
        "log -p",
        "log --patch",
        "log --stat",
        "log --numstat",
        "log --shortstat",
        "log --name-only",
        "log --name-status",
        "log --follow README.md",
        "log -S foo",
        "log -G foo",
        "log --textconv",
        "log --ext-diff",
        "log --no-such-option",
        "log --oneline",
        "log -n 3",
        "log --format=%H",
        "log --no-show-signature --format=%H",
        "ls-files",
        "ls-files --cached",
        "ls-tree HEAD",
        "show-ref",
        "tag --list",
    ];
    let mut cmds: Vec<String> = tails.iter().map(|x| format!("git -C {t} {x}")).collect();
    cmds.push(format!("git -c core.fsmonitor=x -C {t} log"));
    cmds.push(format!(
        "git -c core.fsmonitor=x -C {t} log --no-show-signature --oneline"
    ));
    let f = failures(&e, &cwd.path, &cmds, false);
    assert!(f.is_empty(), "must be denied (exit 2):\n{}", f.join("\n"));
}

/// Undeterminable words in a git command stay denied.
#[test]
fn git_undeterminable_words_are_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    let cmds = vec![
        format!("git -C {t} log --no-show-signature --oneline $VAR"),
        format!("git -C {t} log --no-show-signature --oneline *"),
        format!("git -C {t} log --no-show-signature --oneline 'unclosed"),
    ];
    let f = failures(&e, &cwd.path, &cmds, false);
    assert!(f.is_empty(), "must be denied (exit 2):\n{}", f.join("\n"));
}

/// Regression guard: the allowlisted simple read-only forms stay allowed.
#[test]
fn guard_simple_git_reads_stay_allowed() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    let cmds = vec![
        format!("git -C {t} log --no-show-signature --oneline"),
        format!("git -C {t} log --no-show-signature -n 3 --oneline"),
        format!("git -C {t} rev-parse HEAD"),
        format!("git -C {t} rev-list --no-merges HEAD"),
        format!("git -C {t} merge-base HEAD HEAD"),
        format!("git -C {t} cat-file -p HEAD"),
    ];
    let f = failures(&e, &cwd.path, &cmds, true);
    assert!(
        f.is_empty(),
        "must stay allowed (exit 0):\n{}",
        f.join("\n")
    );
}

/// R1 acceptance 4 (documentation side): SKILL.md states the git rule for unratified targets.
#[test]
fn skill_md_documents_git_rule_for_unratified_targets() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/fde/SKILL.md");
    let md = skill_doc::expand(&std::fs::read_to_string(&p).expect("read SKILL.md"));
    for w in ["git status", "--no-show-signature", "外部コマンド"] {
        assert!(md.contains(w), "SKILL.md must mention {w:?}");
    }
}

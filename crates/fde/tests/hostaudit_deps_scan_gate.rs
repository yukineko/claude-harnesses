// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `fde gate` contract for `hostaudit deps scan <target>` before ratification.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must match the contract, not edit these tests to pass.
//!
//! Contract: while a registered target is unratified, a Bash command that is
//! exactly one read-only `hostaudit deps scan <target>` (optionally with
//! `--json`) is allowed. Anything else that names the target stays denied:
//! redirects, chaining, unknown flags, other hostaudit subcommands
//! (including `hostaudit digest`), and other target-path Bash. A payload the
//! gate cannot determine is denied (fail-closed).
//!
//! Anti-vacuity: the allow tests fail on an always-deny gate; the deny
//! controls fail on an always-allow gate.

mod common;

use std::path::Path;
use std::process::Output;

use serde_json::{json, Value};

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempPlace};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "fixture: a begun target must be unratified: {}",
        show(&st)
    );
    e
}

fn bash(cwd: &Path, command: &str) -> String {
    pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": command, "description": "fixture command"}),
    )
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn run(e: &Engagement, payload: &[u8]) -> Output {
    let out = run_gate(&e.spec_dir.path, &e.state.path, payload);
    if code(&out) == Some(0) {
        assert_eq!(
            decision(&out).as_deref(),
            Some("allow"),
            "exit 0 must carry allow: {}",
            show(&out)
        );
    }
    out
}

fn target(e: &Engagement) -> String {
    e.root().to_str().expect("utf-8 path").to_string()
}

fn assert_allowed_cmd(cmd_of: impl Fn(&str) -> String) {
    let e = unratified();
    let t = target(&e);
    let cmd = cmd_of(&t);
    let elsewhere = TempPlace::new("fde-elsewhere-");
    let out = run(&e, bash(&elsewhere.path, &cmd).as_bytes());
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "`{cmd}` must be allowed: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "`{cmd}` allow exits 0: {}", show(&out));
}

fn assert_denied_cmd(cmd_of: impl Fn(&str) -> String) {
    let e = unratified();
    let t = target(&e);
    let cmd = cmd_of(&t);
    let elsewhere = TempPlace::new("fde-elsewhere-");
    let out = run(&e, bash(&elsewhere.path, &cmd).as_bytes());
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "`{cmd}` must stay denied: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(2), "`{cmd}` deny exits 2: {}", show(&out));
}

// ---------------------------------------------------------------- allow

#[test]
fn deps_scan_plain_is_allowed() {
    assert_allowed_cmd(|t| format!("hostaudit deps scan {t}"));
}

#[test]
fn deps_scan_json_is_allowed() {
    assert_allowed_cmd(|t| format!("hostaudit deps scan {t} --json"));
}

// ---------------------------------------------------------------- deny controls

#[test]
fn deps_scan_redirect_into_target_stays_denied() {
    assert_denied_cmd(|t| format!("hostaudit deps scan {t} > {t}/x"));
}

#[test]
fn deps_scan_chained_with_rm_stays_denied() {
    assert_denied_cmd(|t| format!("hostaudit deps scan {t} && rm -rf {t}/y"));
}

#[test]
fn deps_scan_unknown_flag_stays_denied() {
    assert_denied_cmd(|t| format!("hostaudit deps scan {t} --bogus"));
}

#[test]
fn hostaudit_digest_with_target_stays_denied() {
    assert_denied_cmd(|t| format!("hostaudit digest {t}"));
}

#[test]
fn other_hostaudit_subcommands_with_target_stay_denied() {
    for sub in ["deps fix", "deps", "scan", "report", "deps scan-all"] {
        assert_denied_cmd(|t| format!("hostaudit {sub} {t}"));
    }
}

#[test]
fn other_target_path_bash_stays_denied() {
    assert_denied_cmd(|t| format!("ls {t}"));
    assert_denied_cmd(|t| format!("cat {t}/README.md"));
    assert_denied_cmd(|t| format!("rm -rf {t}/y"));
    assert_denied_cmd(|t| format!("touch {t}/x"));
}

#[test]
fn undeterminable_payload_is_denied() {
    let e = unratified();
    for (what, payload) in [
        ("empty stdin", b"".to_vec()),
        ("not json", b"{not json".to_vec()),
        ("json without tool fields", b"{}".to_vec()),
    ] {
        let out = run(&e, &payload);
        assert_eq!(
            decision(&out).as_deref(),
            Some("deny"),
            "{what}: {}",
            show(&out)
        );
        assert_eq!(code(&out), Some(2), "{what}: deny exits 2: {}", show(&out));
    }
}

#[test]
fn deps_scan_with_unresolvable_word_is_denied() {
    assert_denied_cmd(|t| format!("hostaudit deps scan {t} $(echo x)"));
    assert_denied_cmd(|t| format!("hostaudit deps scan {t}/*"));
}

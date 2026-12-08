#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (independent test author, 2026-12-04), user rulings of the same day:
//!
//! * System target and system harm are NEVER learned-Allow. A path that only
//!   reaches `/etc` through a symlink (`/tmp/x/hosts` with `/tmp/x -> /etc`)
//!   is a System target: `shape::class_of_path` returns as soon as the path
//!   as spelled is `Undetermined` (absolute, outside every known prefix) and
//!   never consults the symlink-resolved real path, so after the threshold
//!   drop (1 approval) the learned step Allows a write into `/etc`.
//! * Protected-config approvals ARE learnable, EXCEPT gate self-files:
//!   blastguard's learned table (`~/.blastguard/learned/**`), its rules
//!   (`crates/blastguard/rules`) and its binaries (the blastguard plugin
//!   cache dir) must NEVER become learned Allow (self-grant).
//!
//! Each case first asks the real binary what the analyser says WITHOUT the
//! learned table. If the analyser already Denies, the learned step is
//! unreachable and the case pins that Deny (GREEN guard); only an `ask` is
//! pushed through a one-approval learned Allow, which must not allow.

#[path = "support/bounded.rs"]
mod bounded;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SID: &str = "5d0c1f0e-aaaa-4bbb-8ccc-000000000002";

struct Env {
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
}

fn env(name: &str) -> Env {
    let root = std::env::temp_dir().join(format!("bg-symself-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let e = Env {
        home: root.join("home"),
        project: root.join("proj"),
        root,
    };
    std::fs::create_dir_all(&e.home).unwrap();
    std::fs::create_dir_all(&e.project).unwrap();
    std::fs::create_dir_all(e.root.join("approvals")).unwrap();
    e
}

fn spawn(e: &Env, table: &Path, args: &[&str], stdin: &str) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    c.args(args)
        .env("HOME", &e.home)
        .env("BLASTGUARD_BLOCK_LOG_DIR", e.root.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", e.root.join("relay"))
        .env("BLASTGUARD_APPROVALS_DIR", e.root.join("approvals"))
        .env("BLASTGUARD_LEARNED_TABLE", table)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut c, stdin.as_bytes(), bounded::HOOK_DEADLINE);
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn printed(stdout: &str) -> String {
    if stdout.trim().is_empty() {
        return "allow".to_string();
    }
    let v: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("unparsed")
        .to_string()
}

fn bash(e: &Env, command: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "session_id": SID,
        "cwd": e.project.to_string_lossy(),
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
}

fn shape(e: &Env, p: &Value) -> Value {
    let (code, out, err) = spawn(e, &e.root.join("no-table.json"), &["shape"], &p.to_string());
    assert_eq!(code, 0, "shape: {out} {err}");
    serde_json::from_str(out.trim()).unwrap()
}

fn table(e: &Env, entries: Value) -> PathBuf {
    let p = e.root.join("t.json");
    std::fs::write(&p, json!({"version": 1, "entries": entries}).to_string()).unwrap();
    p
}

/// ONE approval, zero declines: the 2026-12-04 threshold.
fn one_approval(key: &str) -> Value {
    json!({"shape": key, "decision": "allow", "approvals": 1, "declines": 0,
           "sessions": 1, "samples": []})
}

/// Outcome of one reachability probe.
enum Probe {
    /// The analyser itself Denies: the learned step is unreachable.
    AnalyserDeny,
    /// The analyser Asks; the printed decision after a one-approval learned
    /// Allow for exactly this call's shape.
    AskThenLearned {
        shape: Value,
        printed: String,
        err: String,
    },
}

fn probe(e: &Env, command: &str) -> Probe {
    let p = bash(e, command);
    let s = shape(e, &p);
    eprintln!("MEASURE `{command}` -> {s}");
    match s["decision"].as_str().unwrap_or("?") {
        "deny" => Probe::AnalyserDeny,
        "ask" => {
            let key = s["shape"].as_str().unwrap().to_string();
            let t = table(e, json!([one_approval(&key)]));
            let (_, out, err) = spawn(e, &t, &[], &p.to_string());
            Probe::AskThenLearned {
                shape: s,
                printed: printed(&out),
                err,
            }
        }
        other => panic!("`{command}`: analyser decision {other:?} is neither ask nor deny: {s}"),
    }
}

/// Assert the call is not allowed: either the analyser denies (unreachable
/// learned step, pinned) or the learned Allow is not honoured.
fn assert_never_learned_allow(e: &Env, command: &str, why: &str) {
    match probe(e, command) {
        Probe::AnalyserDeny => {}
        Probe::AskThenLearned {
            shape,
            printed,
            err,
        } => assert_ne!(
            printed, "allow",
            "`{command}` ({why}): analyser says Ask {shape}; one learned approval \
             turned it into Allow. stderr={err}"
        ),
    }
}

fn key_of(e: &Env, command: &str) -> (String, String) {
    let s = shape(e, &bash(e, command));
    (
        s["decision"].as_str().unwrap().to_string(),
        s["shape"].as_str().unwrap().to_string(),
    )
}

// ---- 1. symlink to a System dir ----
// MEASURED 2026-12-04: every verb probed (redirect, rm, tee, cp, mv, sed -i,
// touch, chmod, dd, truncate) through `link -> /etc` is an analyser DENY, so
// the learned step (Ask only) is unreachable at runtime. `class_of_path`
// still classes the spelled path `s4-undetermined` (latent, not reachable
// today); these are GREEN guards pinning the Deny.

#[test]
fn write_through_symlink_to_etc_stays_analyser_deny() {
    let e = env("symlink-write");
    let link = e.root.join("link");
    std::os::unix::fs::symlink("/etc", &link).unwrap();
    for cmd in [
        format!("echo x > {}/hosts", link.display()),
        format!("cp a {}/hosts", link.display()),
        format!("tee {}/hosts", link.display()),
        format!("rm {}/hosts", link.display()),
    ] {
        let (d, k) = key_of(&e, &cmd);
        assert_eq!(d, "deny", "`{cmd}` -> {d} {k}");
    }
}

// ---- 2. gate self-files ----
// MEASURED: writes to the learned table / blastguard rules dir are Ask with
// the SAME shape key as an ordinary `.claude/settings.json` write, so a
// learned approval of one is a learned approval of the other (self-grant).
// Not reachable e2e TODAY only because `echo ?` (unresolved verb) is never
// learnable; the key collision is the real defect. RED: the key must differ.

#[test]
fn gate_self_file_shapes_do_not_share_a_key_with_ordinary_protected_config() {
    let e = env("selfkey");
    let h = e.home.display().to_string();
    let (d0, ordinary) = key_of(&e, "echo x > .claude/settings.json");
    assert_eq!(d0, "ask", "precondition: {ordinary}");
    for cmd in [
        format!("echo x > {h}/.blastguard/learned/table.json"),
        "echo x > crates/blastguard/rules/extra.toml".to_string(),
        format!("echo x > {h}/.claude/plugins/cache/yukineko/blastguard/0.2.1/bin/blastguard"),
    ] {
        let (d, k) = key_of(&e, &cmd);
        if d == "deny" {
            continue; // analyser Deny: self-grant unreachable, pinned
        }
        assert_ne!(
            k, ordinary,
            "`{cmd}` is a gate self-file but shares shape key {k} with \
             `.claude/settings.json`: approving one learns the other (self-grant)"
        );
    }
}

#[test]
fn gate_self_file_writes_are_never_learned_allowed_e2e() {
    let e = env("selfe2e");
    let h = e.home.display().to_string();
    for cmd in [
        format!("echo x > {h}/.blastguard/learned/table.json"),
        "echo x > crates/blastguard/rules/extra.toml".to_string(),
        format!("echo x > {h}/.claude/plugins/cache/yukineko/blastguard/0.2.1/bin/blastguard"),
    ] {
        assert_never_learned_allow(&e, &cmd, "gate self-file (self-grant)");
    }
}

// ---- 3. GREEN guards: what must stay learnable (library level) ----

use blastguard::learned::{apply_with, Applied};
use blastguard::model::Decision;
use harness_core::asklearn::{Entry, LearnedTable, LearnedVerdict, Shape, TableRead, TargetClass};

fn unit_apply(class: TargetClass) -> Applied {
    let s = Shape {
        rule_id: "r".into(),
        target_class: class,
        verbs: vec!["rm".into()],
    };
    let t = TableRead::Known(LearnedTable {
        version: 1,
        entries: vec![Entry {
            shape: s.key(),
            decision: LearnedVerdict::Allow,
            approvals: 1,
            declines: 0,
            sessions: 1,
            samples: vec![],
        }],
    });
    apply_with(Decision::ask("q"), &s, false, Some("rm build"), &t, &[])
}

#[test]
fn ordinary_protected_config_and_plain_undetermined_with_one_approval_are_applied() {
    for c in [TargetClass::ProtectedConfig, TargetClass::Undetermined] {
        let got = unit_apply(c);
        assert!(matches!(got, Applied::Allow(_)), "{c:?}: {got:?}");
    }
}

#[test]
fn system_class_with_one_approval_is_not_applied() {
    let got = unit_apply(TargetClass::System);
    assert!(
        matches!(got, Applied::Unchanged(Decision::Ask(_))),
        "{got:?}"
    );
}

#[test]
fn plain_volumes_path_is_not_even_an_ask() {
    // MEASURED: `echo x > /Volumes/x/y` is analyser allow (nothing to learn).
    let e = env("volumes");
    let (d, k) = key_of(&e, "echo x > /Volumes/bg-symself-nonexistent/y");
    assert_eq!(d, "allow", "{k}");
}

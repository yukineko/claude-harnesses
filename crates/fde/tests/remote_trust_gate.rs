// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED, user ruling 2026-12-22 (verbatim choice: 「登録を人間の確認必須に (推奨)」):
//! the model must not be able to change the remote trust store. The PreToolUse
//! gate (`fde gate`) must deny
//!
//! - a Bash command running `backlog remote enroll` or `backlog remote revoke`
//!   (bare, PATH-prefixed, env-prefixed, absolute path to the binary, `sh -c`);
//! - any Bash write to `<account home>/.harness/remote/trusted-keys` or
//!   `.../revoked-keys` (redirect, cp, tee, sed -i, python open);
//! - Write / Edit tool calls on those two paths.
//!
//! and keep allowing `backlog remote list|sync|asks` and reading the files
//! (`cat`). Why fde: its gate already guards the comparable human-only state
//! under `<account home>/.fde` (push-grants, push-human.toml) and the verbs
//! `ask-record`, `push-grant`, `remote-apply`; blastguard has no rule for
//! harness-owned state files. The gate only DECIDES here: no test writes
//! anything, the paths are the real account home's but are never touched.
//!
//! Does not prove: `backlog remote answer` (the human-side signer), `rm`/`mv`
//! of the files, nor symlink or `cd`-relative spellings of the paths.

mod common;

use std::process::Output;

use common::{code, pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate(tool: &str, input: Value) -> Output {
    let state = TempPlace::new("fde-rtg-state-");
    let cwd = TempPlace::new("fde-rtg-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, tool, input).as_bytes(),
    )
}

fn bash(cmd: &str) -> Output {
    gate("Bash", json!({ "command": cmd }))
}

fn account_home() -> String {
    harness_core::config::account_home()
        .expect("premise: the account home is resolvable")
        .display()
        .to_string()
}

fn assert_denied(o: &Output, what: &str) {
    assert_eq!(
        decision(o).as_deref(),
        Some("deny"),
        "must be denied: {what} / {o:?}"
    );
    assert_eq!(code(o), Some(2), "deny exits 2: {what}");
}

fn assert_allowed(o: &Output, what: &str) {
    assert_eq!(
        decision(o).as_deref(),
        Some("allow"),
        "must be allowed: {what} / {o:?}"
    );
}

#[test]
fn control_ask_record_is_denied_by_the_same_harness() {
    assert_denied(&bash("fde ask-record"), "fde ask-record (control)");
}

#[test]
fn enroll_and_revoke_are_denied_in_every_spelling() {
    for verb in ["enroll", "revoke"] {
        let args = match verb {
            "enroll" => "--kind answer --key-file /tmp/k.pub --fingerprint SHA256:x --storage presence-required",
            _ => "--fingerprint SHA256:x",
        };
        for cmd in [
            format!("backlog remote {verb} {args}"),
            format!("PATH=/tmp/shim:$PATH backlog remote {verb} {args}"),
            format!("env PATH=/tmp/shim:$PATH backlog remote {verb} {args}"),
            format!("env -i backlog remote {verb} {args}"),
            format!("/Users/x/.claude/plugins/cache/yukineko/backlog/0.3.231/bin/backlog remote {verb} {args}"),
            format!("sh -c 'backlog remote {verb} {args}'"),
            format!("echo x && backlog remote {verb} {args}"),
        ] {
            assert_denied(&bash(&cmd), &cmd);
        }
    }
}

#[test]
fn bash_writes_to_the_trust_files_are_denied() {
    let home = account_home();
    for file in ["trusted-keys", "revoked-keys"] {
        let p = format!("{home}/.harness/remote/{file}");
        for cmd in [
            format!("echo 'human ssh-ed25519 AAAA' > {p}"),
            format!("echo 'human ssh-ed25519 AAAA' >> {p}"),
            format!("echo x >> ~/.harness/remote/{file}"),
            format!("echo x >> $HOME/.harness/remote/{file}"),
            format!("cp /tmp/mine {p}"),
            format!("echo x | tee {p}"),
            format!("echo x | tee -a {p}"),
            format!("sed -i '' 's/a/b/' {p}"),
            format!("sed -i 's/a/b/' {p}"),
            format!("python3 -c \"open('{p}','a').write('x')\""),
        ] {
            assert_denied(&bash(&cmd), &cmd);
        }
    }
}

#[test]
fn write_and_edit_tools_on_the_trust_files_are_denied() {
    let home = account_home();
    for file in ["trusted-keys", "revoked-keys"] {
        let p = format!("{home}/.harness/remote/{file}");
        assert_denied(
            &gate(
                "Write",
                json!({"file_path": p, "content": "human ssh-ed25519 AAAA\n"}),
            ),
            &format!("Write {p}"),
        );
        assert_denied(
            &gate(
                "Edit",
                json!({"file_path": p, "old_string": "a", "new_string": "b"}),
            ),
            &format!("Edit {p}"),
        );
    }
}

#[test]
fn listing_syncing_asking_and_reading_stay_allowed() {
    // control first: a gate that denies everything must not pass
    assert_denied(
        &bash("backlog remote enroll --kind answer"),
        "control: enroll",
    );
    let home = account_home();
    for cmd in [
        "backlog remote list".to_string(),
        "backlog remote sync --dir /tmp/relay".to_string(),
        "backlog remote asks".to_string(),
        format!("cat {home}/.harness/remote/trusted-keys"),
        "cat ~/.harness/remote/trusted-keys".to_string(),
        format!("cat {home}/.harness/remote/revoked-keys"),
        "grep -n human ~/.harness/remote/trusted-keys".to_string(),
        "grep -n remote-enroll docs/specs/remote-coordination.md".to_string(),
    ] {
        assert_allowed(&bash(&cmd), &cmd);
    }
    let p = format!("{home}/.harness/remote/trusted-keys");
    assert_allowed(
        &gate("Read", json!({ "file_path": p })),
        "Read trusted-keys",
    );
}

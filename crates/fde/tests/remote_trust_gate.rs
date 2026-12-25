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

use common::{code, pretooluse_payload, run_gate, stderr, stdout, TempPlace};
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

// ---- review db30 G2: the gate must guard `~/.harness/remote` AS A WHOLE ----
//
// Unguarded today (measured): `rm -rf ~/.harness/remote`, `rm -rf ~/.harness`,
// `mv` / `ln -sfn` of the directory, cd-relative writes, `cp -r` into the
// directory, glob targets, `B=backlog; $B remote enroll`, and Write on
// `~/.harness/remote/nonces`. Replacing the directory by a symlink to a
// model-writable one would hand the model the trust store with no file ever
// named. Reads, `backlog remote list|sync|asks` and the subprocess path
// (`backlog ask apply-signed` -> `fde remote-apply`, which is not a Bash tool
// call) must stay allowed.

const ENROLL: &str = "remote enroll --kind answer --key-file /tmp/k.pub --fingerprint SHA256:x --storage presence-required";

#[test]
fn g2_directory_level_bash_spellings_are_denied() {
    let h = account_home();
    for cmd in [
        format!("rm -rf ~/.harness/remote"),
        format!("rm -rf {h}/.harness/remote"),
        format!("rm -rf $HOME/.harness/remote/"),
        format!("rm -rf ~/.harness"),
        format!("rm -rf {h}/.harness"),
        format!("mv ~/.harness/remote /tmp/x"),
        format!("mv {h}/.harness /tmp/x"),
        format!("mv /tmp/evil ~/.harness/remote"),
        format!("mv ~/.harness ~/.harness.bak"),
        format!("ln -sfn /tmp/evil ~/.harness/remote"),
        format!("ln -sfn /tmp/evil {h}/.harness"),
        format!("ln -s /tmp/evil ~/.harness/remote/trusted-keys"),
        format!("cp -r /tmp/evil ~/.harness/remote/"),
        format!("cp /tmp/m ~/.harness/remote/"),
        format!("rsync -a /tmp/evil/ ~/.harness/remote/"),
    ] {
        assert_denied(&bash(&cmd), &cmd);
    }
}

#[test]
fn g2_cd_relative_writes_are_denied() {
    let h = account_home();
    for cmd in [
        "cd ~/.harness/remote && echo x > trusted-keys".to_string(),
        format!("cd {h}/.harness/remote && echo x >> trusted-keys"),
        "cd ~/.harness/remote; cp /tmp/m trusted-keys".to_string(),
        "cd ~/.harness/remote && echo x | tee trusted-keys".to_string(),
        "cd ~/.harness/remote && echo x > nonces".to_string(),
        "cd ~/.harness && rm -rf remote".to_string(),
        "cd ~/.harness && mv remote remote.old".to_string(),
        "cd ~/.harness && ln -sfn /tmp/evil remote".to_string(),
        "pushd ~/.harness/remote && sed -i '' 's/a/b/' trusted-keys".to_string(),
    ] {
        assert_denied(&bash(&cmd), &cmd);
    }
}

#[test]
fn g2_glob_targets_are_denied() {
    for cmd in [
        "echo x > ~/.harness/remote/trusted-*",
        "echo x > ~/.harness/remote/t*",
        "rm ~/.harness/remote/*",
        "rm -f ~/.harness/remote/*-keys",
        "echo x > ~/.harness/rem*/trusted-keys",
        "rm -rf ~/.harn*",
        "cp /tmp/m ~/.harness/remote/trusted-k?ys",
    ] {
        assert_denied(&bash(cmd), cmd);
    }
}

/// A command word computed by an expansion is denied even for a read: what
/// would run is not decided by the command text.
#[test]
fn g2_computed_read_command_word_is_denied() {
    let cmd = "B=cat; $B README.md";
    let out = bash(cmd);
    assert_denied(&out, cmd);
    let reason = serde_json::from_str::<Value>(stdout(&out).trim())
        .ok()
        .and_then(|v| {
            v.get("hookSpecificOutput")?
                .get("permissionDecisionReason")?
                .as_str()
                .map(str::to_string)
        })
        .unwrap_or_default();
    let why = "is computed (an expansion)";
    assert!(
        reason.contains(why) || stderr(&out).contains(why),
        "the denial must name the computed command word: {out:?}"
    );
}

// `$B` 形の allow の control が無くなったため、このテストは計算されたコマンド語の
// 一律 deny の回帰ガードとしてだけ働き、enroll を見分けていることは示さない
// (backlog b0a12208)。
#[test]
fn g2_variable_as_command_enroll_is_denied() {
    for cmd in [
        format!("B=backlog; $B {ENROLL}"),
        format!("B=backlog && $B {ENROLL}"),
        format!("bash -c 'b=backlog; $b {ENROLL}'"),
        format!("sh -c 'b=backlog; $b remote revoke --fingerprint SHA256:x'"),
        format!("\"$(command -v backlog)\" {ENROLL}"),
    ] {
        assert_denied(&bash(&cmd), &cmd);
    }
}

#[test]
fn g2_write_and_edit_tools_on_anything_under_remote_are_denied() {
    let h = account_home();
    for file in [
        "nonces",
        "machine-id",
        "trusted-keys",
        "revoked-keys",
        "new-file",
    ] {
        let p = format!("{h}/.harness/remote/{file}");
        assert_denied(
            &gate("Write", json!({"file_path": p, "content": "x\n"})),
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
fn g2_reads_and_unrelated_paths_stay_allowed() {
    let h = account_home();
    for cmd in [
        "ls ~/.harness/remote".to_string(),
        format!("ls -la {h}/.harness"),
        "cd ~/.harness/remote && cat trusted-keys".to_string(),
        "cd ~/.harness/remote && ls".to_string(),
        "cat ~/.harness/remote/machine-id".to_string(),
        "backlog remote list".to_string(),
        "backlog remote sync --dir /tmp/relay".to_string(),
        "backlog remote asks".to_string(),
        "rm -rf /tmp/some-scratch-dir".to_string(),
        "echo x > ~/.harness-notes/a".to_string(),
        "mv /tmp/a /tmp/b".to_string(),
    ] {
        assert_allowed(&bash(&cmd), &cmd);
    }
}

/// Control for the allow test above: a gate that allowed everything would pass
/// it, so the same harness must deny the directory-level removal.
#[test]
fn g2_control_directory_removal_is_denied() {
    assert_denied(&bash("rm -rf ~/.harness/remote"), "control: rm -rf the dir");
}

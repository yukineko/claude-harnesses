// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog b5d3b10e: the `fde gate` refusal text for the remote trust store,
//! and regression guards for the `~/.harness/remote` write denial.
//!
//! Proves (real `fde gate` binary, PreToolUse payloads):
//! - P1a (Bash write to `trusted-keys`) and P1b (`backlog remote enroll`),
//!   one test per command so each is observed on its own:
//!   `permissionDecisionReason` names `/etc/harness/remote` and
//!   `sudo backlog remote enroll`, and does not name
//!   `~/.harness/remote/trusted-keys` or `! backlog`.
//! - P2 (regression guard): Write, Edit and Bash writes (redirect, tee, cp,
//!   rm) on nonces, machine-key, a new file and a nested file under
//!   `~/.harness/remote` are denied with exit 2, as are `rm -rf` of the
//!   directory, a `~/.harn*` glob and an undetermined destination.
//! - P3 (control): reading nonces and `backlog remote list|sync` /
//!   `backlog ask apply-signed` are allowed.
//!
//! Does not prove: anything about `/etc` (OS permissions, not this gate),
//! the rest of the wording (the revoke instruction, "writes are denied",
//! "reads are not"), writers other than those listed, symlink or
//! `cd`-relative spellings, or that reading `machine-key` is acceptable.
//! The gate only decides here; no command is executed and no file is touched.

mod common;

use std::process::Output;

use common::{code, pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

fn field(out: &Output, key: &str) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get(key)?
        .as_str()
        .map(str::to_string)
}

fn gate(tool: &str, input: Value) -> Output {
    let state = TempPlace::new("fde-b5d3-state-");
    let cwd = TempPlace::new("fde-b5d3-cwd-");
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
        field(o, "permissionDecision").as_deref(),
        Some("deny"),
        "must be denied: {what} / {o:?}"
    );
    assert_eq!(code(o), Some(2), "deny exits 2: {what}");
}

fn assert_allowed(o: &Output, what: &str) {
    assert_eq!(
        field(o, "permissionDecision").as_deref(),
        Some("allow"),
        "must be allowed: {what} / {o:?}"
    );
    assert_eq!(code(o), Some(0), "allow exits 0: {what}");
}

/// The deny reason for `cmd` names the root-owned store and the `sudo`
/// enrolment, and carries neither stale phrase.
fn assert_refusal_text(cmd: &str) {
    let out = bash(cmd);
    // Premise: the refusal itself exists; only its wording is under test.
    assert_denied(&out, cmd);
    let reason = field(&out, "permissionDecisionReason")
        .expect("premise: a deny carries permissionDecisionReason");
    for wanted in ["/etc/harness/remote", "sudo backlog remote enroll"] {
        assert!(
            reason.contains(wanted),
            "{cmd}: the reason must contain `{wanted}`: {reason}"
        );
    }
    for stale in ["~/.harness/remote/trusted-keys", "! backlog"] {
        assert!(
            !reason.contains(stale),
            "{cmd}: the reason must not contain `{stale}`: {reason}"
        );
    }
}

#[test]
fn p1a_trusted_keys_write_refusal_names_the_root_owned_store_and_sudo() {
    assert_refusal_text("echo x > ~/.harness/remote/trusted-keys");
}

#[test]
fn p1b_remote_enroll_refusal_names_the_root_owned_store_and_sudo() {
    assert_refusal_text("backlog remote enroll --kind answer --key-file /tmp/k.pub");
}

#[test]
fn p2_model_writes_under_harness_remote_are_denied() {
    let home = account_home();
    for rel in [
        "nonces",
        "machine-key",
        "new-file-b5d3b10e",
        "sub-b5d3b10e/nested",
    ] {
        let abs = format!("{home}/.harness/remote/{rel}");
        assert_denied(
            &gate("Write", json!({"file_path": abs, "content": "x\n"})),
            &format!("Write {abs}"),
        );
        assert_denied(
            &gate(
                "Edit",
                json!({"file_path": abs, "old_string": "a", "new_string": "b"}),
            ),
            &format!("Edit {abs}"),
        );
        let p = format!("~/.harness/remote/{rel}");
        for cmd in [
            format!("echo x > {p}"),
            format!("echo x | tee {p}"),
            format!("cp /tmp/x {p}"),
            format!("rm {p}"),
        ] {
            assert_denied(&bash(&cmd), &cmd);
        }
    }
    for cmd in [
        "rm -rf ~/.harness/remote",
        "rm -rf ~/.harn*",
        "echo x > ~/.harn*/remote/nonces",
        "echo x > ~/.harness/$X",
    ] {
        assert_denied(&bash(cmd), cmd);
    }
}

#[test]
fn p3_reads_and_backlog_remote_reads_are_allowed() {
    let nonces = format!("{}/.harness/remote/nonces", account_home());
    assert_allowed(
        &gate("Read", json!({ "file_path": nonces })),
        &format!("Read {nonces}"),
    );
    for cmd in [
        "cat ~/.harness/remote/nonces",
        "backlog remote list",
        "backlog remote sync --dir /tmp/relay",
        "backlog ask apply-signed",
    ] {
        assert_allowed(&bash(cmd), cmd);
    }
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: a program fed through stdin to a remote or deferred executor
//! is Allow. Observed by the main session through the hook binary of
//! fix-887c26fe 1780fa9c8 (scratchpad b6.txt / b7.txt, 2026-12-02): every case
//! below printed `allow(empty)`.
//!
//! Ruling 2026-12-02 「正直ファイル内にあるコマンドをそのままshellにながされるとかのpipeとかは死ぬので、Denyとかにすべきかと思う」/「Denyにして」,
//! scope 「stdin 経由だけ Deny」: the file's text runs as a program on the
//! remote host / container / pod / at queue, and that text is not on the
//! command line, so it must be Deny like `cat x.sh | sh`.
//!
//! Does NOT prove: executors not listed here; ssh with a remote command that
//! does not read stdin as a program.

use blastguard::detect::detect;
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

#[test]
#[ignore = "RED(a5520049): stdin-fed program to ssh / docker exec / kubectl exec / at is Allow"]
fn stdin_program_to_remote_or_deferred_executor_is_deny() {
    let mut bad = Vec::new();
    for cmd in [
        "cat evil.sh | ssh host",
        "cat evil.sh | ssh host sh",
        "cat evil.sh | docker exec -i c sh",
        "cat evil.sh | kubectl exec -i p -- sh",
        "cat evil.sh | at now",
    ] {
        let v = verdict(cmd);
        if !matches!(v, Decision::Deny(_)) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

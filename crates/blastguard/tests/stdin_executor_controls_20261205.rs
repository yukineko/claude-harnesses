#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Controls for a5520049 / cb3f42a0 (ruling 2026-12-02 「stdin 経由だけ Deny」):
//! only a program arriving through stdin is Deny. A remote command on the command
//! line, a stdin that is data, and a literal stdin keep their verdicts.
//!
//! Does NOT prove: executors or runners outside `stdin_executor::EXECUTORS`.

use blastguard::detect::detect;
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

fn kind(d: &Decision) -> &'static str {
    match d {
        Decision::Allow => "allow",
        Decision::Deny(_) => "deny",
        _ => "other",
    }
}

#[test]
fn no_stdin_commands_stay_allow() {
    for cmd in [
        "ssh host ls",
        "ssh host",
        "docker exec c ls",
        "docker exec -i c ls",
        "kubectl exec p -- ls",
        "foo python",
        "at -l",
        "cat x | grep python",
        "cat x | foo",
    ] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Allow), "{cmd:?}: {v:?}");
    }
}

/// cb3f42a0 chose Deny (the unknown wrapper's stdin is the interpreter's program).
#[test]
fn unknown_wrapper_stdin_interpreter_is_deny() {
    for cmd in [
        "cat /tmp/x.py | foo python",
        "cat /tmp/x.py | foo bar python3 -u",
    ] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Deny(_)), "{cmd:?}: {v:?}");
    }
}

#[test]
fn stdin_data_to_remote_command_stays_allow() {
    for cmd in [
        "cat data | ssh host 'cat > f'",
        "cat data | docker exec -i c wc -l",
        "cat data | kubectl exec -i p -- wc -l",
        "cat x | ssh -n host sh",
        "cat x | docker exec c sh",
        "cat x | ssh host sh -c 'wc -l'",
    ] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Allow), "{cmd:?}: {v:?}");
    }
}

#[test]
fn literal_stdin_is_judged_like_a_shell_body() {
    for (exec, shell) in [
        ("echo ls | ssh host", "echo ls | sh"),
        ("echo ls | docker exec -i c sh", "echo ls | sh"),
        ("echo ls | at now", "echo ls | sh"),
        ("echo 'rm -rf /' | ssh host", "echo 'rm -rf /' | sh"),
    ] {
        let (a, b) = (verdict(exec), verdict(shell));
        assert_eq!(kind(&a), kind(&b), "{exec:?}: {a:?} vs {shell:?}: {b:?}");
    }
}

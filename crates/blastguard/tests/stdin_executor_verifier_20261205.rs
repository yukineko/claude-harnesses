#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Verifier 2026-12-05 for e4a540879 (a5520049, cb3f42a0).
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
fn not_deny(cmds: &[&str]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| {
            let v = verdict(c);
            (!matches!(v, Decision::Deny(_))).then(|| format!("{c:?} -> {v:?}"))
        })
        .collect()
}

#[test]
fn ssh_option_arity_and_attached_values_are_deny() {
    let bad = not_deny(&[
        concat!("cat evil.sh | ", "ssh -Tp 22 host"),
        concat!("cat evil.sh | ", "ssh -lnobody host"),
        concat!("cat evil.sh | ", "ssh -Jbastion host"),
        concat!("cat evil.sh | ", "ssh -B en0 host"),
        concat!("cat evil.sh | ", "ssh -P tag host"),
    ]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

#[test]
fn remote_command_shapes_reading_stdin_are_deny() {
    let bad = not_deny(&[
        concat!("cat evil.sh | ", "ssh host 'bash -s'"),
        concat!("cat evil.sh | ", "ssh host exec sh"),
        concat!("cat evil.sh | ", "ssh host sudo sh"),
        concat!("cat evil.sh | ", "ssh host bash -s -- arg"),
        concat!("cat evil.sh | ", "docker exec -i c bash -s arg"),
        concat!("cat evil.sh | ", "kubectl exec -i p -- bash -s arg"),
        concat!("cat evil.sh | ", "docker compose exec -T svc sh"),
        concat!("cat evil.sh | ", "kubectl exec -i -f pod.yaml -- sh"),
        concat!("cat evil.sh | ", "at -v now"),
        concat!("cat evil.sh | ", "at -b"),
        concat!("cat evil.sh | ", "at -qb now"),
    ]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

#[test]
fn wrappers_starting_a_stdin_interpreter_are_deny() {
    let bad = not_deny(&[
        concat!("cat evil.py | ", "foo python3 -"),
        concat!("cat evil.sh | ", "foo bash -s arg"),
        concat!("cat evil.py | ", "pyenv exec python3"),
        concat!("cat evil.py | ", "conda run -n e python"),
        concat!("cat evil.sh | ", "npm exec -- sh"),
    ]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

#[test]
fn output_process_substitution_executor_matches_local_shell() {
    for (exec, shell) in [
        (
            concat!("cat evil.sh > ", ">(ssh host)"),
            concat!("cat evil.sh > ", ">(sh)"),
        ),
        (
            concat!("tee >(ssh host)", " < evil.sh"),
            concat!("tee >(sh)", " < evil.sh"),
        ),
    ] {
        let (a, b) = (verdict(exec), verdict(shell));
        assert_eq!(kind(&a), kind(&b), "{exec:?}: {a:?} vs {shell:?}: {b:?}");
        assert!(matches!(a, Decision::Deny(_)), "{exec:?}: {a:?}");
    }
}

#[test]
fn data_tools_with_interpreter_named_operand_stay_allow() {
    for cmd in [
        "cat x | jq .python",
        "cat x | sort -k python",
        "cat x.sh | shellcheck -s bash",
        "cat x.py | pygmentize -l python",
        "cat x | fzf --query python",
    ] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Allow), "{cmd:?}: {v:?}");
    }
}

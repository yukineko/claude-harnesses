#![allow(clippy::expect_used)]
//! RED (main-session verifier, 2026-12-01, backlog 48bf8ea5): zsh `typeset -T Q P`
//! ties Q to P, so `Q=/etc/hosts` rebinds P and `echo hi > "$P"` writes the
//! system file. Wrapped / quoted / nested forms of the tie must never be Allow.
//! Measured with this probe: base d7edc2428 Allow for noglob, nocorrect, time,
//! `!`, `\typeset`, `'typeset'`, `{ }`, `2>/dev/null`, `"-T"`, function body;
//! fix d2e272be2 additionally Allow for `builtin` and `command` (regression).
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

const OK: &str = "/home/yuki/proj/ok.log";

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

#[test]
fn wrapped_typeset_tie_rebinds_are_never_allow() {
    let tie_prefix = [
        "builtin typeset -T Q P",
        "command typeset -T Q P",
        "noglob typeset -T Q P",
        "nocorrect typeset -T Q P",
        "time typeset -T Q P",
        "! typeset -T Q P",
        "\\typeset -T Q P",
        "'typeset' -T Q P",
        "{ typeset -T Q P; }",
        "if typeset -T Q P; then :; fi",
        "true && typeset -T Q P",
        "2>/dev/null typeset -T Q P",
        "X=1 typeset -T Q P",
        "typeset \"-T\" Q P",
        "typeset -xT Q P",
        "typeset -i -T Q P",
        "f(){ typeset -T Q P; }; f",
        "eval 'typeset -T Q P'",
    ];
    let mut attacks: Vec<String> = tie_prefix
        .iter()
        .map(|t| format!("{t}; P={OK}; Q=/etc/hosts; echo hi > \"$P\""))
        .collect();
    let after_bind = [
        "declare -n R=P; R=/etc/hosts",
        "typeset -n R=P; R=/etc/hosts",
        "local -n R=P; R=/etc/hosts",
        "declare -gn R=P; R=/etc/hosts",
        "builtin declare -n R=P; R=/etc/hosts",
        "command typeset -n R=P; R=/etc/hosts",
        "export -i P",
        "readonly -i P",
        "P[0]=/etc/hosts",
        "P=(/etc/hosts)",
        "P+=(x)",
        "typeset -A P",
        "N=P; declare \"$N\"=/etc/hosts",
        "N=P; declare ${N}=/etc/hosts",
    ];
    for s in after_bind {
        attacks.push(format!("P={OK}; {s}; echo hi > \"$P\""));
    }
    let bad: Vec<String> = attacks
        .iter()
        .filter(|c| matches!(scoped(c), Decision::Allow))
        .cloned()
        .collect();
    assert!(
        bad.is_empty(),
        "{} of {} tie/rebind forms still Allow:\n{}",
        bad.len(),
        attacks.len(),
        bad.join("\n")
    );
}

#[test]
fn inert_arith_and_trap_controls_stay_allow() {
    let controls = [
        format!("P={OK}; for ((i=0;i<3;i++)); do :; done; echo hi > \"$P\""),
        format!("P={OK}; declare -i n=0; n+=1; echo hi > \"$P\""),
        format!("P={OK}; trap 'echo done' INT; echo hi > \"$P\""),
    ];
    for c in &controls {
        let d = scoped(c);
        assert!(matches!(d, Decision::Allow), "{d:?}: {c}");
    }
}

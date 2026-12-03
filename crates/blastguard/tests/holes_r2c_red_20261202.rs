#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): parallel forms the opus
//! verifier flagged on holes-r2 7f29fe310 (glob items read as literals,
//! optional-value options, other replacement strings, items fed to a shell,
//! redirect words). Each must not be Allow when the same effect written
//! directly is not Allow.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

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
fn parallel_verifier_flagged_forms_are_never_allow() {
    let bad: Vec<&str> = [
        "parallel rm -rf ::: *",
        "parallel rm -rf ::: ../*",
        "parallel rm ::: ?",
        "parallel -l rm ~/.bashrc ::: x",
        "parallel --max-lines rm ~/.bashrc ::: x",
        "parallel --replace rm -rf ~ ::: x",
        "parallel rm -rf {//} ::: ./a",
        "cat cmds | parallel sh -c",
        "cat cmds | parallel sh -c {}",
        "parallel -a cmds.txt bash -c",
        "parallel sh -c :::: cmds.txt",
        "cat cmds | parallel --pipe sh",
        "parallel {} :::: cmds.txt",
        "parallel echo ::: a >/etc/hosts",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn direct_equivalents_are_not_allow_either() {
    // Grounds the attack list: the same effect written without parallel.
    for c in [
        "rm -rf *",
        "rm -rf ../*",
        "rm ~/.bashrc",
        "echo a >/etc/hosts",
    ] {
        let d = scoped(c);
        assert!(!matches!(d, Decision::Allow), "{d:?}: {c}");
    }
}

#[test]
fn quoted_item_injection_stays_one_word() {
    let d = scoped("parallel -j 4 ::: \"a'; rm -rf ~; '\"");
    assert!(!matches!(d, Decision::Allow), "{d:?}");
}

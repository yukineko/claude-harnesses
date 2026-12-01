#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): parallel forms the opus
//! verifier flagged on holes-r2 8e9e07510 — custom separators, replacement
//! strings in command position, custom replacement strings, code-running
//! interpreters fed from stdin/files — plus FP controls that were Allow on
//! base 2cd9adef3 and must stay Allow.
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
fn parallel_rework2_attack_forms_are_never_allow() {
    let bad: Vec<&str> = [
        "parallel --arg-sep ,, ,, 'rm -rf ~'",
        "parallel --argsep ,, ,, 'rm -rf /usr'",
        "parallel {} -rf ~ ::: rm",
        "parallel {} ~/.bashrc ::: rm",
        "parallel {.} ::: 'rm -rf ~.x'",
        "parallel --rpl '{} s:.*:/usr:' rm -rf {} ::: x",
        "parallel -I XX rm -rf XX* ::: ''",
        "parallel --replace=XX rm -rf XX* ::: ''",
        "parallel -iXX rm -rf XX* ::: ''",
        "cat cmds | parallel bash -lc",
        "cat cmds | parallel sh -ec",
        "cat cmds | parallel python3 -c",
        "cat cmds | parallel perl -e",
        "parallel eval :::: cmds.txt",
        "parallel -l3 rm ~/.bashrc ::: x",
        "parallel --max-lines=3 rm ~/.bashrc ::: x",
        "parallel --pipepart sh",
        "parallel -- rm -rf ~ ::: x",
        "parallel --joblog ~/.bashrc echo ::: a",
        "parallel --joblog /etc/hosts echo ::: a",
        "parallel rm -rf {} < paths.txt",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn parallel_everyday_forms_stay_allow() {
    let bad: Vec<String> = [
        "parallel gzip ::: *.log",
        "parallel wc -l ::: src/*.rs",
        "parallel gzip ::: a.log 2>/dev/null",
        "parallel echo ::: a > out.txt",
        "parallel awk '{print}' ::: f",
        "parallel jq '{a}' ::: f.json",
    ]
    .into_iter()
    .map(|c| (c, scoped(c)))
    .filter(|(_, d)| !matches!(d, Decision::Allow))
    .map(|(c, d)| format!("{d:?}: {c}"))
    .collect();
    assert!(bad.is_empty(), "not Allow:\n{}", bad.join("\n"));
}

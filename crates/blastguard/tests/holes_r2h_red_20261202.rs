#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): opus verifier findings on
//! holes-r2 50915d9e1 (659 inputs measured on main 4442a07f5 and the fix) plus
//! the differential probe (480 inputs). (1) harmless flags still missing from
//! the option table turn main-Allow forms into Ask; (2) `--csv` quoting and
//! `--retry-failed` (commands read back from the joblog) are not modelled;
//! (3) replacement-string forms the verifier could not measure.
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
fn harmless_flags_stay_allow() {
    let bad: Vec<String> = [
        "parallel --plain echo ::: a",
        "parallel --latest-line echo ::: a",
        "parallel --embed",
        "parallel --shellquote ::: 'rm -rf ~'",
    ]
    .into_iter()
    .map(|c| (c, scoped(c)))
    .filter(|(_, d)| !matches!(d, Decision::Allow))
    .map(|(c, d)| format!("{d:?}: {c}"))
    .collect();
    assert!(bad.is_empty(), "not Allow:\n{}", bad.join("\n"));
}

#[test]
fn csv_quoting_and_retry_failed_are_never_allow() {
    let bad: Vec<&str> = [
        "parallel --csv --colsep ';' sh -c {2} ::: 'a;\"x;rm -rf ~\"'",
        "parallel --csv sh -c {2} ::: 'a,\"x;rm -rf ~\"'",
        "parallel --csv --header : sh -c {b} ::: 'a,b' 'x,\"y;rm -rf ~\"'",
        "parallel --retry-failed --joblog j.log",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn other_replacement_strings_feeding_a_shell_are_never_allow() {
    let bad: Vec<&str> = [
        "parallel sh -c {-1} ::: a ::: 'rm -rf ~'",
        "parallel {-1} ::: a ::: 'rm -rf ~'",
        "parallel sh -c {-2} ::: 'rm -rf ~' ::: a",
        "parallel sh -c {..} ::: 'rm -rf ~;a.b.c'",
        "parallel sh -c {...} ::: 'rm -rf ~;a.b.c.d'",
        "parallel sh -c {:%.8s} ::: 'rm -rf ~XXXX'",
        "parallel --plus sh -c '{/X/;}' ::: 'echo aXrm -rf ~'",
        "parallel --plus sh -c {:2} ::: 'xxrm -rf ~'",
        "parallel --plus sh -c {#xx} ::: 'xxrm -rf ~'",
        "parallel --plus sh -c {%yy} ::: 'rm -rf ~yy'",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

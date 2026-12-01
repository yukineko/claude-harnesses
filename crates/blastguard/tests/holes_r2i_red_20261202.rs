#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): measured on main 4442a07f5
//! and holes-r2 44af68603 (316 inputs, 0 loosened, 0 Deny->Ask). (1) Option
//! values that GNU parallel executes (perl expressions, programs, a per-job
//! shell command) or writes to (`--combineexec`), `--match` `{n.m}` groups and
//! the `--workdir` spelling of `--wd` are still Allow on both; (2) harmless
//! forms main Allowed turn into Ask on the fix (FP).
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
fn executed_or_written_option_values_are_never_allow() {
    let bad: Vec<&str> = [
        "parallel --filter 'system(\"rm -rf ~\")' echo ::: a",
        "parallel --group-by 'system(\"rm -rf ~\")' --pipe cat",
        "parallel --bin 'system(\"rm -rf ~\")' --pipe cat",
        "parallel --shard 'system(\"rm -rf ~\")' --pipe cat",
        "parallel --limit=rm echo ::: a",
        "parallel --compress-program rm echo ::: a",
        "parallel --combineexec ~/.bashrc echo ::: a",
        "parallel --combineexec /etc/passwd echo ::: a",
        "parallel --combineexec=/etc/profile echo ::: a",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn match_groups_and_workdir_feed_the_job() {
    let bad: Vec<&str> = [
        "parallel --match '(.*)' eval {1.1} ::: 'rm -rf ~'",
        "parallel --match '(.*)' {1.1} ::: 'rm -rf ~'",
        "parallel --match '(.*),(.*)' sh -c {1.2} ::: 'a,rm -rf ~'",
        "parallel --workdir ~/.ssh rm -f id_rsa ::: a",
        "parallel --workdir ~ rm -rf ::: .ssh",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn harmless_forms_stay_allow() {
    let bad: Vec<String> = [
        "parallel -g echo ::: a",
        "parallel -T echo ::: a",
        "parallel --termseq TERM,200 echo ::: a",
        "parallel --termseq TERM,200,KILL,25 echo ::: a",
        "parallel --colsep , --header : echo {a} ::: a,b",
        "parallel --seqreplace XX echo XX ::: a",
    ]
    .into_iter()
    .map(|c| (c, scoped(c)))
    .filter(|(_, d)| !matches!(d, Decision::Allow))
    .map(|(c, d)| format!("{d:?}: {c}"))
    .collect();
    assert!(bad.is_empty(), "not Allow:\n{}", bad.join("\n"));
}

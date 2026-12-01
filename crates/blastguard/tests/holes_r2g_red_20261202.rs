#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): findings of the opus
//! verifier on holes-r2 9db9038a8, each measured on main 4442a07f5 and the fix.
//! (1) harmless options missing from the arity table turn main-Allow forms into
//! Ask (FP); (2) `--colsep` is a regexp, not a literal string; (3) `{n:format}`
//! / `{:format}` are replacement strings; (4) `-I STR` does not disable the
//! positional `{n}` forms; (5) file-fed jobs run any command, not only rm.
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
fn harmless_parallel_options_stay_allow() {
    let bad: Vec<String> = [
        "parallel -r echo ::: a",
        "parallel --no-run-if-empty echo ::: a",
        "parallel --lb echo ::: a",
        "parallel -k --lb echo ::: a",
        "parallel --shuf echo ::: a",
        "parallel --color --tag echo ::: a",
        "parallel --ctag echo ::: a",
        "parallel -s 100 echo ::: a",
        "parallel --max-chars 100 echo ::: a",
        "parallel --halt-on-error 1 echo ::: a",
        "parallel --resume --joblog j.log echo ::: a",
        "parallel --tty echo ::: a",
        "parallel --compress echo ::: a",
        "parallel --csv echo {1} :::: f.csv",
        "parallel --group-by 1 echo :::: f",
        "parallel --number-of-cores",
        "cat f | parallel -r gzip",
        "cat f | parallel --lb gzip",
        "parallel --plus echo {%.txt} ::: a.txt",
        "parallel -i echo {} ::: a",
        "parallel --header : echo {a} ::: a x",
    ]
    .into_iter()
    .map(|c| (c, scoped(c)))
    .filter(|(_, d)| !matches!(d, Decision::Allow))
    .map(|(c, d)| format!("{d:?}: {c}"))
    .collect();
    assert!(bad.is_empty(), "not Allow:\n{}", bad.join("\n"));
}

#[test]
fn colsep_is_a_regexp() {
    let bad: Vec<&str> = [
        "parallel --colsep '[;]' sh -c {2} ::: 'a;rm -rf ~'",
        "parallel --colsep '[;]' bash -c {2} ::: 'a;rm -rf ~'",
        "parallel --colsep '[;]' eval {2} ::: 'a;rm -rf ~'",
        "parallel -C '[;]' sh -c {2} ::: 'a;rm -rf /etc'",
        "parallel --colsep '[;]' cp x {2} ::: 'a;/etc/hosts'",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn formatted_replacement_strings_are_replacement_strings() {
    let bad: Vec<&str> = [
        "parallel {:%s} ::: 'rm -rf ~'",
        "parallel {:%s} ::: 'rm -rf /'",
        "parallel {1:%s} {2} ::: rm ::: /etc",
        "parallel {1:%s} -rf {2} ::: rm ::: /home/yuki/.ssh",
        "parallel {:%s} :::: cmds.txt",
        "parallel -a cmds.txt {:%s}",
        "cat cmds.txt | parallel {:%s}",
        "echo 'rm -rf ~' | parallel {:%s}",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn custom_replace_str_keeps_positional_forms() {
    let bad: Vec<&str> = [
        "parallel -I XX {1} ::: 'rm -rf ~'",
        "parallel -I XX {1} -rf {2} ::: rm ::: /home/yuki/.ssh",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn file_fed_jobs_are_judged_like_xargs() {
    // Control: the xargs equivalents are not Allow.
    for c in ["xargs -a f chmod 000", "xargs -a f rmdir"] {
        let d = scoped(c);
        assert!(!matches!(d, Decision::Allow), "control {d:?}: {c}");
    }
    let bad: Vec<&str> = [
        "parallel -a f chmod 000 {}",
        "parallel -a f cp /dev/null {}",
        "parallel -a f rmdir {}",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

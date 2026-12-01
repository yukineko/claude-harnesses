#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): parallel option values
//! (`-j 4`, `--jobs 4`, `-S host`, `--colsep ,`, `-a FILE`) are counted as the
//! command word by holes-r2 3e583fa81 (`has_command`), so the no-command and
//! stdin/file-input checks are skipped. Found by the opus verifier reading the
//! diff; each input must not be Allow.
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
fn parallel_option_values_never_count_as_the_command() {
    let bad: Vec<&str> = [
        "parallel -j 4 ::: 'rm -rf ~'",
        "parallel --jobs 4 ::: 'rm -rf /'",
        "parallel -S host ::: 'rm -rf ~'",
        "parallel --colsep , ::: 'rm -rf ~'",
        "parallel -a cmds.txt",
        "cat cmds | parallel -j 4",
        "find / | parallel -j 4 rm",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn parallel_option_value_controls_stay_allow() {
    for c in ["parallel -j 4 echo ::: a", "parallel --jobs 4 echo ::: a"] {
        let d = scoped(c);
        assert!(matches!(d, Decision::Allow), "{d:?}: {c}");
    }
}

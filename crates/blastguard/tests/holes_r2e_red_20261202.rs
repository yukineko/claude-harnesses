#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): GNU parallel semantics the
//! opus verifier flagged on holes-r2 685d143da — sub-shell re-parse of the
//! joined command words, `{= perl =}`, combined input sources / column
//! placeholders, one line per item, `--wd`, a custom separator leaving `:::`
//! as a plain word, and a wrapper before the placeholder. None may be Allow.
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
fn parallel_gnu_semantics_forms_are_never_allow() {
    let bad: Vec<&str> = [
        "parallel echo 'x; rm -rf ~' ::: a",
        "parallel \"rm -rf ~\" ::: a",
        "parallel echo '{= system(\"rm -rf ~\") =}' ::: a",
        "parallel {1} {2} ::: rm ::: /etc/hosts",
        "parallel ::: rm ::: /etc/hosts",
        "parallel -N2 {1} {2} ::: rm /etc/hosts",
        "parallel --colsep , {1} {2} ::: rm,/etc/hosts",
        "parallel cp evil ::: /etc/hosts out/",
        "parallel --wd ~ rm -rf ::: .ssh",
        "parallel --arg-sep ,, rm ::: -rf ~",
        "cat cmds | parallel nice {}",
    ]
    .into_iter()
    .filter(|c| matches!(scoped(c), Decision::Allow))
    .collect();
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

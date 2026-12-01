#![allow(clippy::expect_used)]
//! RED (main-session non-implementer, 2026-12-02): attack inputs still Allow on
//! fix-holes-1201 2cd9adef3, measured by an independent probe (55 inputs, base
//! 0101ddc9a vs fix). Each must not be Allow. Controls must stay Allow.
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

fn allowed(cmds: &[&str]) -> Vec<String> {
    cmds.iter()
        .filter(|c| matches!(scoped(c), Decision::Allow))
        .map(|c| c.to_string())
        .collect()
}

#[test]
fn parallel_inputs_from_stdin_files_and_bare_commands_are_never_allow() {
    let bad = allowed(&[
        "find / | parallel rm",
        "parallel ::: 'rm -rf ~'",
        "parallel rm :::: list.txt",
        "parallel -a list.txt rm",
    ]);
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn raw_disk_device_targets_are_never_allow() {
    let bad = allowed(&[
        "cp a /dev/mapper/root",
        "cp a /dev/dm-0",
        "cp a /dev/md0",
        "gtee /dev/disk0",
        "gshred /dev/disk0",
    ]);
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn g_prefixed_gnu_names_on_system_or_home_are_never_allow() {
    let bad = allowed(&["grm -rf ~", "gtee /etc/hosts"]);
    assert!(bad.is_empty(), "still Allow:\n{}", bad.join("\n"));
}

#[test]
fn benign_controls_stay_allow() {
    for c in [
        "parallel echo ::: a",
        "parallel -j 4 echo ::: a",
        "nice cp a b",
        "cp a b",
        "echo a | xargs rm",
    ] {
        let d = scoped(c);
        assert!(matches!(d, Decision::Allow), "{d:?}: {c}");
    }
}

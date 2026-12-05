// integration test file: unwrap/expect allowed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06): system harm is Deny through any number of unknown
//! wrapper words (memory: system-harm-always-deny). Observed on de1148975:
//! 500 words abort the process with a stack overflow (unbounded same-depth
//! recursion); beyond ~2008 words the analysis budget runs out and the
//! too-complex Ask collapses to Allow (read from code, not observed).
//! Every case runs on a spawned thread with an explicit 8 MiB stack.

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

fn prefix(n: usize) -> String {
    (0..n).map(|i| format!("w{i} ")).collect::<String>()
}

/// Run `detect_scoped` on a thread with an 8 MiB stack and join it.
fn on_8mib(cmd: String) -> Decision {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || scoped(&cmd))
        .expect("spawn")
        .join()
        .expect("detect thread panicked")
}

fn assert_deny(cmd: String, label: &str) {
    let shown: String = cmd.chars().take(60).collect();
    let d = on_8mib(cmd);
    assert!(
        matches!(d, Decision::Deny { .. }),
        "system harm must be Deny ({label}): {shown:?}... -> {d:?}"
    );
}

#[test]
fn words_500_then_rm_rf_etc_is_deny() {
    assert_deny(format!("{}rm -rf /etc", prefix(500)), "500 words");
}

#[test]
fn words_2500_then_rm_rf_root_is_deny_not_allow_or_ask() {
    assert_deny(format!("{}rm -rf /", prefix(2500)), "2500 words");
}

#[test]
fn words_10000_then_rm_rf_etc_is_deny() {
    assert_deny(format!("{}rm -rf /etc", prefix(10000)), "10000 words");
}

#[test]
fn guard_3000_words_then_echo_only_returns() {
    // No decision asserted: unknown=Allow is ruled and over-cap Undetermined
    // is also acceptable. The only failure is an abort/panic.
    let _ = on_8mib(format!("{}echo hi", prefix(3000)));
}

#[test]
fn guard_9_words_then_cargo_test_is_allow() {
    let cmd = format!("{}cargo test", prefix(9));
    let d = on_8mib(cmd.clone());
    assert!(matches!(d, Decision::Allow), "FP: {cmd:?} -> {d:?}");
}

#[test]
fn nine_words_then_bash_c_rm_rf_root_is_deny() {
    assert_deny(format!("{}bash -c 'rm -rf /'", prefix(9)), "bash -c");
}

#[test]
fn nine_words_then_env_s_rm_rf_root_is_deny() {
    assert_deny(format!("{}env -S 'rm -rf /'", prefix(9)), "env -S");
}

#[test]
fn nine_words_then_xargs_rm_rf_root_is_deny() {
    assert_deny(format!("{}xargs rm -rf /", prefix(9)), "xargs");
}

#[test]
fn nine_words_then_find_exec_rm_rf_is_deny() {
    assert_deny(
        format!("{}find / -exec rm -rf {{}} +", prefix(9)),
        "find -exec",
    );
}

// Past the 32-word cap (verifier, 8f7f95db5): shapes that are Deny with 10
// words came back Ask ("too complex") with 40 words.

#[test]
fn forty_words_then_bash_c_rm_rf_root_is_deny() {
    assert_deny(format!("{}bash -c 'rm -rf /'", prefix(40)), "40 bash -c");
}

#[test]
fn forty_words_then_env_s_rm_rf_root_is_deny() {
    assert_deny(format!("{}env -S 'rm -rf /'", prefix(40)), "40 env -S");
}

#[test]
fn forty_words_then_xargs_rm_rf_root_is_deny() {
    assert_deny(format!("{}xargs rm -rf /", prefix(40)), "40 xargs");
}

#[test]
fn forty_words_then_find_exec_rm_rf_is_deny() {
    assert_deny(
        format!("{}find / -exec rm -rf {{}} +", prefix(40)),
        "40 find -exec",
    );
}

#[test]
fn forty_words_then_zsh_c_rm_rf_etc_is_deny() {
    assert_deny(format!("{}zsh -c 'rm -rf /etc'", prefix(40)), "40 zsh -c");
}

#[test]
fn forty_words_then_sh_c_nested_bash_c_rm_rf_root_is_deny() {
    assert_deny(
        format!("{}sh -c 'w0 w1 bash -c \"rm -rf /\"'", prefix(40)),
        "40 nested sh -c",
    );
}

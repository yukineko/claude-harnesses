// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-cad33b1d R4 (2026-12-24 ユーザー裁定「混ざった語だけ deny」): in a
//! write-capable command segment, an argument or here-string word that mixes
//! literal characters with an expansion is denied, and the reason tells the
//! caller to write the word literally. Whole-expansion words, unquoted globs
//! and non-writing commands keep their verdict.
//! The gate only DECIDES here: nothing is executed.
//!
//! Proves: the verdicts (and the reason hint) for the spec's own examples.
//! Does not prove: the rule for every write-capable command or word shape.

mod common;

use std::fs;
use std::process::Output;

use common::{pretooluse_payload, run_gate, show, TempPlace};
use serde_json::{json, Value};

fn field(out: &Output, pointer: &str) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn decision(out: &Output) -> Option<String> {
    field(out, "/hookSpecificOutput/permissionDecision")
}

/// State dir and cwd are unrelated temp dirs.
fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-mixed-state-");
    let cwd = TempPlace::new("fde-mixed-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

/// Same layout as `gate_stdin_glob_split_r37_impl_20261223.rs`: cwd is the
/// parent of the state dir.
fn bash_state_under_cwd(cmd: &str) -> Output {
    let parent = TempPlace::new("fde-mixed-r37-");
    let state = parent.path.join(".fde");
    fs::create_dir_all(state.join("targets").join("k")).unwrap();
    fs::create_dir_all(state.join("push-grants")).unwrap();
    fs::create_dir_all(parent.path.join("src")).unwrap();
    run_gate(
        &parent.path,
        &state,
        pretooluse_payload(&parent.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

fn assert_denied_with_literal_hint(cmd: &str) {
    let out = bash(cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "a word mixing literal text and expansion must be denied: {cmd}\n{}",
        show(&out)
    );
    let reason = field(&out, "/hookSpecificOutput/permissionDecisionReason").unwrap_or_default();
    assert!(
        reason.contains("literal") || reason.contains("文字で"),
        "deny reason must show the literal notation: {cmd}\n{}",
        show(&out)
    );
}

fn assert_allow(out: &Output, cmd: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("allow"),
        "must stay allowed: {cmd}\n{}",
        show(out)
    );
}

macro_rules! deny {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_denied_with_literal_hint($cmd);
        }
    };
}

macro_rules! allow {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_allow(&bash($cmd), $cmd);
        }
    };
}

macro_rules! allow_state_under_cwd {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_allow(&bash_state_under_cwd($cmd), $cmd);
        }
    };
}

// ---- deny: mixed words in write-capable segments ----------------------------------

deny!(
    deny_curl_attached_output_option,
    r#"curl -4o"$HOME/.harness/remote/trusted-keys" https://example.invalid/x"#
);
deny!(
    deny_tar_bundled_directory_option,
    r#"tar -xvC/"$HOME"/.harness/remote -f /tmp/a.tar"#
);
deny!(
    deny_vim_script_string,
    r#"vim -c "w $HOME/.harness/remote/trusted-keys" -c q /tmp/e"#
);
deny!(
    deny_python_here_string,
    r#"python3 <<< "open('$HOME/.harness/remote/trusted-keys','w')""#
);
deny!(
    deny_cp_dotdot_home,
    "cp /tmp/e /..$HOME/.harness/remote/trusted-keys"
);
deny!(
    deny_cp_proc_self_root_home,
    "cp /tmp/e /proc/self/root$HOME/.harness/remote/trusted-keys"
);
deny!(
    deny_cp_rewritten_home_in_for,
    r#"for HOME in /; do cp /tmp/e "$HOME"home/u/.harness/remote/trusted-keys; done"#
);
deny!(deny_mkdir_suffix_var, "mkdir -p /tmp/build-$n");

// ---- controls: literal words ------------------------------------------------------

allow!(guard_cp_literal, "cp /tmp/e /tmp/out");
allow!(guard_mkdir_literal, "mkdir -p /tmp/build-1");
allow!(guard_sort_output_literal, "sort -o /tmp/out /tmp/e");

// ---- controls: whole-expansion words and globs ------------------------------------

allow_state_under_cwd!(guard_git_add_lone_var, "cd $WT && git add $F");
allow_state_under_cwd!(
    guard_git_commit_quoted_var,
    "cd $WT && git commit -m \"$MSG\""
);
allow!(
    guard_cargo_test_loop_var,
    "for c in a b; do cargo test -p $c; done"
);
allow!(guard_rm_glob, "rm -f *.log");

// ---- controls: non-writing commands -----------------------------------------------

allow!(guard_grep_attached_var, r#"grep -e"$x" /tmp/e"#);
allow!(guard_grep_quoted_var, r#"grep -c foo "$f""#);

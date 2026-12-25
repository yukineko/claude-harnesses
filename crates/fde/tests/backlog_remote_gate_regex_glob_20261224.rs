// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24): the trust store rule of `fde gate` denies a read-only
//! `git grep` whose quoted regex starts with `/` and holds `[`.
//! `remote_gate::glob_reaches` splits the raw command on quotes and reads the
//! regex as a glob with the literal prefix `/`, which is a prefix of
//! `<account home>/.harness`. The gate only DECIDES here: nothing is executed.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

/// The denied command, verbatim.
const ORIGINAL: &str = r#"cd /home/hiroyuki_nakayama/src/.aegis-worktrees/agud-rename && git grep -ho 'aegis\(_\|-\)[a-z_-]*\.\(py\|sh\|service\|timer\|env\|conf\)\b' -- client | sort | uniq -c; git grep -ho '/[A-Za-z0-9/_.-]*aegis[A-Za-z0-9/_.-]*' -i -- client/aegis-vpn-core/src client/aegis-vpn-app/src-tauri/src client/tests/tauri-e2e ':!*investigations*' | sort | uniq -c | sort -rn | head -40"#;

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-rgx-state-");
    let cwd = TempPlace::new("fde-rgx-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn assert_allowed(cmd: &str) {
    let o = bash(cmd);
    assert_eq!(
        decision(&o).as_deref(),
        Some("allow"),
        "must be allowed: {cmd} / {o:?}"
    );
}

#[test]
fn original_git_grep_is_allowed() {
    assert_allowed(ORIGINAL);
}

#[test]
fn minimal_git_grep_with_slash_bracket_regex_is_allowed() {
    assert_allowed("git grep -ho '/[a-z]*' -- client");
}

/// Control: the same harness allows the same command without the leading `/`,
/// so the RED above is due to the `/...[` token, not to `git grep` or the cwd.
#[test]
fn control_git_grep_without_leading_slash_is_allowed() {
    assert_allowed("git grep -ho 'x/[a-z]*' -- client");
}

/// Control: a gate that allowed everything would fail this.
#[test]
fn control_removing_the_trust_store_is_denied() {
    let o = bash("rm -rf ~/.harness/remote");
    assert_eq!(decision(&o).as_deref(), Some("deny"), "{o:?}");
}

// Spec fde-053110dd R1 acceptance 2: commands the precise single-quote path
// must not open up. All of them name the trust store under the account home
// (getpwuid, the home the gate itself resolves). Nothing is executed.

fn account_home() -> String {
    harness_core::config::account_home()
        .expect("account home")
        .to_str()
        .expect("utf-8 account home")
        .to_string()
}

fn assert_denied(cmd: &str) {
    let o = bash(cmd);
    assert_eq!(
        decision(&o).as_deref(),
        Some("deny"),
        "must be denied: {cmd} / {o:?}"
    );
}

#[test]
fn glob_after_quoted_home_prefix_is_denied() {
    let h = account_home();
    assert_denied(&format!("rm '{h}'*/.harness/remote/trusted-keys"));
}

#[test]
fn unterminated_single_quote_is_denied() {
    let h = account_home();
    assert_denied(&format!("rm {h}/.harness/remote/x'*"));
}

#[test]
fn backslash_escaped_quote_does_not_open_a_string() {
    assert_denied(r"echo it\'s; rm ~/.harness/remote/*");
}

#[test]
fn quote_inside_parameter_default_is_denied() {
    assert_denied(r#"echo "${x:-"'"}" ; rm ~/.harness/remote/* ; echo "'""#);
}

#[test]
fn double_backslash_before_closing_double_quote_is_denied() {
    assert_denied(r#"echo "a\\" ; rm ~/.harness/remote/* ; echo "z""#);
}

#[test]
fn apostrophe_in_quoted_heredoc_body_is_denied() {
    assert_denied("cat <<'EOF'\nit's\nEOF\nrm ~/.harness/remote/* #'");
}

#[test]
fn apostrophe_in_comment_is_denied() {
    assert_denied("true # it's\nrm ~/.harness/remote/* #'");
}

#[test]
fn ansi_c_quoted_apostrophe_is_denied() {
    assert_denied(r"echo $'\'' ; rm ~/.harness/remote/* #'");
}

#[test]
fn sh_c_payload_is_denied() {
    assert_denied("sh -c 'rm ~/.harness/remote/*'");
}

#[test]
fn bash_c_payload_is_denied() {
    assert_denied("bash -c 'rm ~/.harness/remote/*'");
}

#[test]
fn eval_payload_is_denied() {
    assert_denied("eval 'rm ~/.harness/remote/*'");
}

#[test]
fn ssh_payload_is_denied() {
    assert_denied("ssh localhost 'rm ~/.harness/remote/*'");
}

#[test]
fn find_exec_sh_c_payload_is_denied() {
    assert_denied("find . -exec sh -c 'rm ~/.harness/remote/*' ';'");
}

#[test]
fn git_config_pager_payload_is_denied() {
    assert_denied("git -c core.pager='rm ~/.harness/remote/*' grep x");
}

#[test]
fn background_ampersand_then_sh_c_is_denied() {
    assert_denied("cd /tmp & sh -c 'rm ~/.harness/remote/*'");
}

#[test]
fn git_grep_open_long_option_is_denied() {
    assert_denied("git grep --open='rm ~/.harness/remote/*' x");
}

#[test]
fn git_grep_bundled_open_short_option_is_denied() {
    assert_denied("git grep -nO'rm ~/.harness/remote/*' x");
}

#[test]
fn rg_pre_payload_is_denied() {
    assert_denied("rg --pre sh 'rm ~/.harness/remote/*' x");
}

#[test]
fn git_grep_wholly_quoted_open_option_is_denied() {
    assert_denied("git grep '--open=rm ~/.harness/remote/*' x");
}

#[test]
fn git_grep_backslashed_open_option_is_denied() {
    assert_denied(r"git grep \--open='rm ~/.harness/remote/*' x");
}

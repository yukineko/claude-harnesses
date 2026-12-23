// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 20ff0bb1 (A6 残り) / backlog 4e1e0dec, 5dbba811: 未批准 target の中を cwd にした Bash、
//! または未批准 target / state dir を名指す Bash でも、閉じた許可リストの単独呼び出しと
//! それら同士だけのパイプは allow する。
//!
//! 許可リスト: `fde status|report|run next|resolve|evidence verify`(TARGET は 1 つまで)、
//! `git status|log|diff|show`(-o / --output 系は不可)、`ls cat head tail grep rg wc`。
//! 全語が展開なし。リダイレクト・`;`・`&&`・`||`・`&`・サブシェル・許可リスト外が
//! 1 つでもあれば deny。
//! Run: `cargo test -p fde --test gate_readonly_unratified_20ff0bb1_20261223`.
//!
//! 証明しないこと: 許可された各コマンドの実行時の副作用(git の外部 diff / pager 設定など)、
//! 許可リスト内の全オプション、plugin bin の絶対パス綴りの `fde`、複数 target 登録時の挙動、
//! 批准済み target、`rg --pre` のような外部コマンドを起動するオプション。

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

/// 未批准 target と、読む対象のファイル(target 内と state dir 内)。
fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "fixture: begun target is unratified: {}",
        show(&st)
    );
    std::fs::create_dir_all(e.state.path.join("push-grants")).expect("push-grants dir");
    std::fs::write(e.state.path.join("x"), "grant\n").expect("state file");
    e
}

/// `fde gate` を走らせ、(permissionDecision, 全出力) を返す。
fn gate(state: &Path, cwd: &Path, home: &Path, cmd: &str) -> (Option<String>, Output) {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", state)
        .env("HOME", home)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    {
        let mut si = child.stdin.take().expect("gate stdin");
        let _ = si.write_all(p.as_bytes());
    }
    let out = child.wait_with_output().expect("wait fde gate");
    let decision = serde_json::from_slice::<Value>(&out.stdout)
        .ok()
        .and_then(|v| {
            v.get("hookSpecificOutput")?
                .get("permissionDecision")?
                .as_str()
                .map(str::to_string)
        });
    (decision, out)
}

#[derive(Clone, Copy)]
enum Cwd {
    /// 未批准 target の root。
    Target,
    /// target にも state dir にも属さない temp dir。
    Outside,
}

/// `{S}` は state dir、`{T}` は target root の絶対パスに置き換える。
fn check(cwd: Cwd, template: &str, expected: &str) {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let outside = TempPlace::new("fde-outside-");
    let cmd = template
        .replace("{S}", e.state.path.to_str().expect("utf-8 state"))
        .replace("{T}", e.root().to_str().expect("utf-8 root"));
    let dir: PathBuf = match cwd {
        Cwd::Target => e.root().to_path_buf(),
        Cwd::Outside => outside.path.clone(),
    };
    let (decision, out) = gate(&e.state.path, &dir, &home.path, &cmd);
    assert_eq!(
        decision.as_deref(),
        Some(expected),
        "`{cmd}` must be {expected}:\n{}",
        show(&out)
    );
}

/// state dir が `$HOME/.fde` のときに `~/` 綴りで名指す(backlog 5dbba811 の観測形)。
fn check_tilde(cmd: &str, expected: &str) {
    let e = Engagement::new(REQS);
    let home = TempPlace::new("fde-home-");
    let state = home.path.join(".fde");
    std::fs::create_dir_all(state.join("push-grants")).expect("push-grants dir");
    let begun = common::run_fde(
        e.root(),
        &state,
        &[
            "begin",
            e.root().to_str().expect("utf-8"),
            "--spec",
            e.spec_str(),
        ],
    );
    assert_eq!(code(&begun), Some(0), "fixture begin: {}", show(&begun));
    let (decision, out) = gate(&state, e.root(), &home.path, cmd);
    assert_eq!(
        decision.as_deref(),
        Some(expected),
        "`{cmd}` must be {expected}:\n{}",
        show(&out)
    );
}

// --- allow: cwd = 未批准 target ---

#[test]
fn allow_fde_status() {
    check(Cwd::Target, "fde status", "allow");
}

#[test]
fn allow_fde_status_with_target() {
    check(Cwd::Target, "fde status {T}", "allow");
}

#[test]
fn allow_fde_report() {
    check(Cwd::Target, "fde report", "allow");
}

#[test]
fn allow_fde_run_next() {
    check(Cwd::Target, "fde run next", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_fde_resolve() {
    check(Cwd::Target, "fde resolve", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_fde_evidence_verify() {
    check(Cwd::Target, "fde evidence verify", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_git_status() {
    check(Cwd::Target, "git status --short", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_git_log() {
    check(Cwd::Target, "git log --oneline -n 3", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_git_diff() {
    check(Cwd::Target, "git diff --stat HEAD", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_git_show() {
    check(Cwd::Target, "git show HEAD", "allow");
}

#[test]
fn allow_ls() {
    check(Cwd::Target, "ls -la", "allow");
}

#[test]
fn allow_cat() {
    check(Cwd::Target, "cat README.md", "allow");
}

#[test]
fn allow_head() {
    check(Cwd::Target, "head -n 5 README.md", "allow");
}

#[test]
fn allow_tail() {
    check(Cwd::Target, "tail -n 5 README.md", "allow");
}

#[test]
fn allow_grep() {
    check(Cwd::Target, "grep -n fixture README.md", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_rg() {
    check(Cwd::Target, "rg -n fixture README.md", "allow");
}

#[test]
fn allow_wc() {
    check(Cwd::Target, "wc -l README.md", "allow");
}

#[test]
#[ignore = "RED(20ff0bb1): 未批准 target 内の読み取り専用呼び出しを gate がまだ deny する"]
fn allow_pipe_in_target() {
    check(Cwd::Target, "git log --oneline | head -n 3", "allow");
}

#[test]
fn allow_three_stage_pipe_in_target() {
    check(Cwd::Target, "cat README.md | grep fixture | wc -l", "allow");
}

#[test]
fn allow_ls_state_dir_from_target() {
    check(Cwd::Target, "ls {S}/push-grants", "allow");
}

#[test]
fn allow_cat_pipe_wc_state_dir_from_target() {
    check(Cwd::Target, "cat {S}/x | wc -l", "allow");
}

// --- allow: cwd = 外、target / state dir を名指す ---

#[test]
fn allow_cat_target_file_from_outside() {
    check(Cwd::Outside, "cat {T}/README.md", "allow");
}

#[test]
fn allow_ls_state_dir_from_outside() {
    check(Cwd::Outside, "ls {S}/push-grants", "allow");
}

#[test]
fn allow_cat_pipe_wc_state_dir_from_outside() {
    check(Cwd::Outside, "cat {S}/x | wc -l", "allow");
}

#[test]
fn allow_tilde_ls_pipe_grep_count_state_dir() {
    check_tilde("ls ~/.fde/push-grants | grep -c json", "allow");
}

// --- deny: 回帰ガード(許可リスト外の形) ---

#[test]
fn deny_redirect_out() {
    check(Cwd::Target, "ls > f", "deny");
}

#[test]
fn deny_redirect_append() {
    check(Cwd::Target, "ls >> f", "deny");
}

#[test]
#[ignore = "RED(20ff0bb1): 仕様は < も deny だが、現状の gate は入力リダイレクト付きの読み取りを allow する"]
fn deny_redirect_in() {
    check(Cwd::Target, "wc -l < README.md", "deny");
}

#[test]
fn deny_semicolon() {
    check(Cwd::Target, "cat a; rm b", "deny");
}

#[test]
fn deny_fde_status_then_echo() {
    check(Cwd::Target, "fde status; echo", "deny");
}

#[test]
fn deny_and_list() {
    check(Cwd::Target, "ls && touch f", "deny");
}

#[test]
fn deny_or_list() {
    check(Cwd::Target, "ls || touch f", "deny");
}

#[test]
fn deny_background() {
    check(Cwd::Target, "ls & touch f", "deny");
}

#[test]
fn deny_subshell() {
    check(Cwd::Target, "(touch f)", "deny");
}

#[test]
fn deny_newline_list() {
    check(Cwd::Target, "ls\ntouch f", "deny");
}

#[test]
fn deny_git_log_output_short() {
    check(Cwd::Target, "git log -o x", "deny");
}

#[test]
fn deny_git_diff_output_long() {
    check(Cwd::Target, "git diff --output=x", "deny");
}

#[test]
fn deny_variable_expansion() {
    check(Cwd::Target, "cat $X", "deny");
}

#[test]
fn deny_command_substitution() {
    check(Cwd::Target, "cat $(touch f)", "deny");
}

#[test]
fn deny_backtick() {
    check(Cwd::Target, "cat `touch f`", "deny");
}

#[test]
fn deny_glob() {
    check(Cwd::Target, "grep x * ", "deny");
}

#[test]
fn deny_brace() {
    check(Cwd::Target, "cat {a,b}", "deny");
}

#[test]
fn deny_touch() {
    check(Cwd::Target, "touch f", "deny");
}

#[test]
fn deny_tee() {
    check(Cwd::Target, "tee f", "deny");
}

#[test]
fn deny_sed_in_place() {
    check(Cwd::Target, "sed -i s/a/b/ README.md", "deny");
}

#[test]
fn deny_python() {
    check(Cwd::Target, "python3 -c 1", "deny");
}

#[test]
fn deny_pipe_into_tee() {
    check(Cwd::Target, "cat README.md | tee f", "deny");
}

#[test]
fn deny_state_dir_redirect() {
    check(Cwd::Outside, "cat {S}/x > {S}/y", "deny");
}

#[test]
fn deny_state_dir_pipe_into_tee() {
    check(Cwd::Outside, "cat {S}/x | tee {S}/y", "deny");
}

#[test]
fn deny_state_dir_touch() {
    check(Cwd::Outside, "touch {S}/y", "deny");
}

#[test]
fn deny_tilde_state_dir_write() {
    check_tilde("touch ~/.fde/push-grants/y", "deny");
}

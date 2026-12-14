// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t16 R1: `fde gate` は、`fde --version` / `-V` / `--help` / `-h` / `help` の単独呼び出しを
//! 未批准 target があっても allow する。引数がちょうどその 1 語だけのもの(厳密一致)に限り、
//! 呼び出し名は PATH 解決の `fde` か plugin bin の絶対パス。連結・リダイレクト・置換・引用符・
//! 環境変数の前置・追加引数は従来どおり deny。
//! Run: `cargo test -p fde --test t16_r1_fde_readonly -- --test-threads=2`.
//!
//! 証明しないこと: `fde --version` 自体の出力内容、cwd が target の外のときの扱い、
//! 上記以外の綴り(`fde version`, `fde --VERSION` 等)、plugin bin の version ディレクトリ名の全パターン、
//! 複数 target 登録時の挙動。deny は「allow でない」ことだけを見る(ask か deny かは固定しない)。

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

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
    e
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

/// `fde gate` を cwd・state・HOME を指定して走らせる。HOME を隔離して plugin cache を偽装できるようにする。
fn gate_with_home(e: &Engagement, cwd: &Path, home: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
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
    child.wait_with_output().expect("wait fde gate")
}

fn allow(e: &Engagement, cmd: &str) {
    let home = TempPlace::new("fde-home-");
    let out = gate_with_home(e, e.root(), &home.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow `{cmd}` with an unratified target: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "allow exits 0: {}", show(&out));
}

fn not_allow(e: &Engagement, cmd: &str) {
    let home = TempPlace::new("fde-home-");
    let out = gate_with_home(e, e.root(), &home.path, cmd);
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow `{cmd}`: {}",
        show(&out)
    );
}

// ---- allow ----

#[test]
fn allows_fde_version() {
    allow(&unratified(), "fde --version");
}

#[test]
fn allows_fde_capital_v() {
    allow(&unratified(), "fde -V");
}

#[test]
fn allows_fde_long_help() {
    allow(&unratified(), "fde --help");
}

#[test]
fn allows_fde_short_help() {
    allow(&unratified(), "fde -h");
}

#[test]
fn allows_fde_help_word() {
    allow(&unratified(), "fde help");
}

#[test]
fn allows_installed_plugin_bin_absolute_path() {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    // is_installed_fde_bin は <HOME>/.claude/plugins/cache/yukineko/fde/<ver>/bin/fde の実在ファイルだけを認める。
    let bin_dir = home
        .path
        .join(".claude/plugins/cache/yukineko/fde/0.0.1/bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let bin = bin_dir.join("fde");
    std::fs::write(&bin, "#!/bin/sh\nexit 0\n").unwrap();
    let cmd = format!("{} --version", bin.display());
    let out = gate_with_home(&e, e.root(), &home.path, &cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow `{cmd}`: {}",
        show(&out)
    );
}

// ---- deny のまま ----

#[test]
fn denies_chained_after_version() {
    not_allow(&unratified(), "fde --version; rm -rf x");
}

#[test]
fn denies_redirect_after_version() {
    not_allow(&unratified(), "fde --version > f");
}

#[test]
fn denies_command_substitution_argument() {
    not_allow(&unratified(), "fde --version $(id)");
}

#[test]
fn denies_env_assignment_prefix() {
    not_allow(&unratified(), "FOO=1 fde --version");
}

#[test]
fn denies_help_with_subcommand() {
    not_allow(&unratified(), "fde help ratify");
}

#[test]
fn denies_help_with_subcommand_and_flag() {
    not_allow(&unratified(), "fde help ratify --by-ask");
}

#[test]
fn denies_long_help_followed_by_subcommand() {
    not_allow(&unratified(), "fde --help ratify");
}

#[test]
fn denies_repeated_capital_v() {
    not_allow(&unratified(), "fde -V -V");
}

#[test]
fn denies_version_with_spec_flag() {
    not_allow(&unratified(), "fde --version --spec x");
}

#[test]
fn denies_relative_path_fde() {
    not_allow(&unratified(), "./fde --version");
}

#[test]
fn denies_non_plugin_absolute_path_fde() {
    not_allow(&unratified(), "/tmp/x/fde --version");
}

// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 4e1e0dec: 未批准 target の中を cwd にした単独の `fde status` が fde gate に
//! deny されるという報告の再現テスト。SKILL.md「未批准 target 内の読み取り」節の
//! `fde status|report|run next|resolve|evidence verify` の単独呼び出しを確かめる。
//!
//! 証明すること: cwd が未批准 target の root のとき、`fde gate`(PreToolUse)は上の
//! 単独呼び出し(絶対 target 引数つきの status を含む)を、素の `fde` と HOME の plugin
//! cache にあるインストール済み bin の絶対パスの両方で allow し、bin の絶対パスの後の
//! `| cat` も allow する。`;` 連結、リダイレクト、引数 2 個、`--force`、`ratify`、
//! インストール済み bin でない絶対パス(/tmp/fde、HOME の外の同形の実在ファイル、
//! cache 内の別 plugin、実在しない版)は deny する。
//!
//! 証明しないこと: 稼働中の(rollout 済みの)版の挙動、target のサブディレクトリを cwd に
//! した場合、偽の launcher は gate に判定させるだけで実行はしないこと、symlink の
//! launcher、cache に残る古い版の status 等に書き込みの副作用が無いこと、`~`・`$HOME`・
//! `${CLAUDE_PLUGIN_ROOT}` の綴りや引用符つきのパス(修正の後も deny のまま。
//! `${CLAUDE_PLUGIN_ROOT}/bin/fde status` は deny)、複数 target・gone の target、
//! plugin cache への偽 fde の配置を別の gate が防ぐか。
//! Run: `cargo test -p fde --test backlog_4e1e0dec_status_in_unratified_target`.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

/// begin だけして批准していない target。
fn unratified() -> Engagement {
    let e = Engagement::new(&[("R1", "the fixture does one thing")]);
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

/// cwd = target root で `fde gate` を走らせ、(permissionDecision, 全出力) を返す。
fn gate(e: &Engagement, home: &Path, cmd: &str) -> (Option<String>, Output) {
    let payload = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut child = Command::new(fde_bin())
        .current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", home)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde gate");
    child
        .stdin
        .take()
        .expect("gate stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("wait fde gate");
    let decision = serde_json::from_slice::<Value>(&out.stdout)
        .ok()
        .and_then(|v| {
            v["hookSpecificOutput"]["permissionDecision"]
                .as_str()
                .map(str::to_owned)
        });
    (decision, out)
}

fn check(e: &Engagement, home: &Path, cmd: &str, expected: &str) {
    let (decision, out) = gate(e, home, cmd);
    assert_eq!(
        decision.as_deref(),
        Some(expected),
        "`{cmd}` must be {expected}:\n{}",
        show(&out)
    );
}

fn check_in_fresh_target(cmd: &str, expected: &str) {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    check(&e, &home.path, cmd, expected);
}

#[test]
fn allow_status() {
    check_in_fresh_target("fde status", "allow");
}

#[test]
fn allow_status_with_absolute_target() {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let cmd = format!("fde status {}", e.root().display());
    check(&e, &home.path, &cmd, "allow");
}

#[test]
fn allow_report() {
    check_in_fresh_target("fde report", "allow");
}

#[test]
fn allow_run_next() {
    check_in_fresh_target("fde run next", "allow");
}

#[test]
fn allow_resolve() {
    check_in_fresh_target("fde resolve", "allow");
}

#[test]
fn allow_evidence_verify() {
    check_in_fresh_target("fde evidence verify", "allow");
}

#[test]
fn allow_status_by_installed_plugin_bin_path() {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let bin_dir = home
        .path
        .join(".claude/plugins/cache/yukineko/fde/0.0.1/bin");
    std::fs::create_dir_all(&bin_dir).expect("plugin bin dir");
    let bin = bin_dir.join("fde");
    std::fs::write(&bin, "#!/bin/sh\nexit 0\n").expect("fake launcher");
    // 対照: gate はこのパスをインストール済み bin と認識している(fixture の不備ではない)。
    let version = format!("{} --version", bin.display());
    check(&e, &home.path, &version, "allow");
    let cmd = format!("{} status", bin.display());
    check(&e, &home.path, &cmd, "allow");
}

// --- 回帰ガード ---

#[test]
fn deny_status_chained() {
    check_in_fresh_target("fde status; touch x", "deny");
}

#[test]
fn deny_status_redirected() {
    check_in_fresh_target("fde status > out", "deny");
}

// --- plugin bin の絶対パスの呼び出し名 ---

const INSTALLED: &str = ".claude/plugins/cache/yukineko/fde/0.0.1/bin/fde";

/// `base/rel` に実行されない偽 launcher を置き、その絶対パスを返す。
fn fake_launcher(base: &Path, rel: &str) -> String {
    let bin = base.join(rel);
    std::fs::create_dir_all(bin.parent().expect("parent")).expect("bin dir");
    std::fs::write(&bin, "#!/bin/sh\nexit 0\n").expect("fake launcher");
    bin.display().to_string()
}

/// 未批准 target と、インストール済み bin を持つ HOME。gate がその bin を認識して
/// いることを `--version` の allow で確かめてから返す。
fn installed() -> (Engagement, TempPlace, String) {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let bin = fake_launcher(&home.path, INSTALLED);
    check(&e, &home.path, &format!("{bin} --version"), "allow");
    (e, home, bin)
}

/// `{bin}` をインストール済み bin のパスに置き換えて判定を確かめる。
fn check_installed(template: &str, expected: &str) {
    let (e, home, bin) = installed();
    check(&e, &home.path, &template.replace("{bin}", &bin), expected);
}

#[test]
fn allow_report_by_installed_plugin_bin_path() {
    check_installed("{bin} report", "allow");
}

#[test]
fn allow_run_next_by_installed_plugin_bin_path() {
    check_installed("{bin} run next", "allow");
}

#[test]
fn allow_resolve_by_installed_plugin_bin_path() {
    check_installed("{bin} resolve", "allow");
}

#[test]
fn allow_evidence_verify_by_installed_plugin_bin_path() {
    check_installed("{bin} evidence verify", "allow");
}

#[test]
fn allow_status_with_target_by_installed_plugin_bin_path() {
    let (e, home, bin) = installed();
    let cmd = format!("{bin} status {}", e.root().display());
    check(&e, &home.path, &cmd, "allow");
}

#[test]
fn allow_status_piped_by_installed_plugin_bin_path() {
    check_installed("{bin} status | cat", "allow");
}

#[test]
fn deny_status_by_tmp_path() {
    check_in_fresh_target("/tmp/fde status", "deny");
}

#[test]
fn deny_status_force_by_installed_plugin_bin_path() {
    check_installed("{bin} status --force", "deny");
}

#[test]
fn deny_status_ratify_by_installed_plugin_bin_path() {
    check_installed("{bin} status ratify", "deny");
}

#[test]
fn deny_status_redirected_by_installed_plugin_bin_path() {
    check_installed("{bin} status > out", "deny");
}

#[test]
fn deny_status_chained_by_installed_plugin_bin_path() {
    check_installed("{bin} status; touch x", "deny");
}

#[test]
fn deny_status_two_args_by_installed_plugin_bin_path() {
    check_installed("{bin} status a b", "deny");
}

#[test]
fn deny_status_by_same_layout_outside_home() {
    let (e, home, _) = installed();
    let outside = TempPlace::new("fde-outside-");
    let bin = fake_launcher(&outside.path, INSTALLED);
    check(&e, &home.path, &format!("{bin} status"), "deny");
}

#[test]
fn deny_status_by_other_plugin_in_cache() {
    let (e, home, _) = installed();
    let bin = fake_launcher(
        &home.path,
        ".claude/plugins/cache/yukineko/other/0.0.1/bin/fde",
    );
    check(&e, &home.path, &format!("{bin} status"), "deny");
}

#[test]
fn deny_status_by_missing_version_path() {
    let (e, home, bin) = installed();
    let missing = bin.replace("/0.0.1/", "/9.9.9/");
    assert!(!Path::new(&missing).exists(), "fixture: {missing}");
    check(&e, &home.path, &format!("{missing} status"), "deny");
}

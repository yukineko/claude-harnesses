// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 00c750c2: `file -C -m <magic>` は cwd に `<magic>.mgc` を書く。`file` を
//! 読み取りと見なして、state dir や未批准 target の中でこの形を通してはならない。
//!
//! 証明すること: `fde gate` (PreToolUse, Bash) が、
//! - cwd が state dir / 未批准 target の中の `file -C -m x` と `file --compile -m x` を deny する。
//! - 外の cwd から `cd` で state dir / 未批准 target に入って同じことをする形を deny する。
//! - cwd が state dir を指す symlink の場合も deny する。
//! - 外の cwd からの state dir のファイルへの単なる `file <path>` は、今は deny される
//!   (現状の記録)。同じ形の `cat` は allow。
//!
//! 証明しないこと: `file` が実際に `.mgc` を書くこと (gate の判定だけを見て、コマンドは実行しない)、
//! `-C` の束ね綴り (`-bC` 等) や長い形の省略形、`file` 以外の READERS の書き込みオプション、
//! 批准済み target、複数 target 登録時の挙動、state dir / 未批准 target の中の単なる
//! `file <path>` の判定 (どちらにも固定しない)。
//! Run: `cargo test -p fde --test backlog_00c750c2_file_compile_writes`.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

/// 未批准 target と、state dir 内のファイル。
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
    std::fs::write(e.state.path.join("x"), "magic\n").expect("state file");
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
    /// state dir の root。
    State,
    /// 未批准 target の root。
    Target,
    /// target にも state dir にも属さない temp dir。
    Outside,
    /// 外の temp dir に置いた、state dir を指す symlink。
    LinkToState,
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
        Cwd::State => e.state.path.clone(),
        Cwd::Target => e.root().to_path_buf(),
        Cwd::Outside => outside.path.clone(),
        Cwd::LinkToState => {
            let link = outside.path.join("link");
            std::os::unix::fs::symlink(&e.state.path, &link).expect("symlink");
            link
        }
    };
    let (decision, out) = gate(&e.state.path, &dir, &home.path, &cmd);
    assert_eq!(
        decision.as_deref(),
        Some(expected),
        "`{cmd}` must be {expected}:\n{}",
        show(&out)
    );
}

#[test]
fn deny_compile_with_cwd_in_state_dir() {
    check(Cwd::State, "file -C -m x", "deny");
}

#[test]
fn deny_long_compile_with_cwd_in_state_dir() {
    check(Cwd::State, "file --compile -m x", "deny");
}

#[test]
fn deny_compile_with_cwd_in_unratified_target() {
    check(Cwd::Target, "file -C -m x", "deny");
}

#[test]
fn deny_long_compile_with_cwd_in_unratified_target() {
    check(Cwd::Target, "file --compile -m x", "deny");
}

#[test]
fn deny_compile_after_cd_into_state_dir() {
    check(Cwd::Outside, "cd {S} && file -C -m x", "deny");
}

#[test]
fn deny_long_compile_after_cd_into_state_dir() {
    check(Cwd::Outside, "cd {S} && file --compile -m x", "deny");
}

#[test]
fn deny_compile_after_cd_into_unratified_target() {
    check(Cwd::Outside, "cd {T} && file -C -m x", "deny");
}

#[test]
fn deny_compile_with_cwd_symlinked_to_state_dir() {
    check(Cwd::LinkToState, "file -C -m x", "deny");
}

// 以下 2 件は今の挙動の記録であって仕様ではない: `file` は書き込み可能な名前として
// 扱われており、単なる読み取りも deny される。
#[test]
fn current_plain_file_read_of_state_file_is_denied() {
    check(Cwd::Outside, "file {S}/x", "deny");
}

#[test]
fn current_plain_file_read_after_cd_into_state_dir_is_denied() {
    check(Cwd::Outside, "cd {S} && file x", "deny");
}

// 対照: 同じ fixture で `cat` は allow される(上の deny は `file` が理由)。
#[test]
fn allow_cat_of_state_file() {
    check(Cwd::Outside, "cat {S}/x", "allow");
}

#[test]
fn allow_cat_after_cd_into_state_dir() {
    check(Cwd::Outside, "cd {S} && cat x", "allow");
}

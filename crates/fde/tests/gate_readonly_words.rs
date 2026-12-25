#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 読み取りだけの Bash が `$VAR` / `$(..)` を含むだけで state dir 書き込み扱いされて deny される過剰拒否の仕様
//! (docs/ANALYSIS-goal-gap-20261214.md §3 末尾 / §6 T2)。
//!
//! fixture: FDE_STATE_DIR 未設定 + HOME=一時ディレクトリ (state dir = HOME/.fde の既定配置)、target 未登録、
//! cwd は無関係な一時ディレクトリ。git の読み取りサブコマンドと `-i` の無い sed は allow、
//! 書き込み形 (`sed -i`、`git checkout --`、`git apply`、リダイレクト、`cp`) は deny のまま。
//! sed のファイル名の位置の展開は、二重引用符の有無を問わず、その前に単独の `--` があるときだけ allow、
//! `--` が無ければ deny (backlog de4422ca、2026-12-25 の裁定。引用符の無い展開の deny は backlog 912ff647。
//! 例外: 値がすべて固定文字列の for で本体に引用符が無いものは、展開後の語で判定するので allow)。
//!
//! 証明しないこと: git/sed 以外のコマンドの分類、`git -c`/`--git-dir` 等のグローバル前置オプション付き形、
//! `git branch -d` 等の書き込み系 branch 形、sed の `w` コマンド/`e` コマンド、複合文の網羅、
//! 実 Claude Code payload の完全形、Write/Edit 経路、FDE_STATE_DIR 明示設定時の挙動全般。

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, stdout, TempPlace, SESSION_ID_VAR};
use serde_json::Value;

fn gate_default_home(cwd: &Path, home: &Path, cmd: &str) -> Output {
    let payload = pretooluse_payload(cwd, "Bash", serde_json::json!({ "command": cmd }));
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env_remove("FDE_STATE_DIR")
        .env_remove(SESSION_ID_VAR)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(payload.as_bytes());
    }
    child.wait_with_output().expect("wait")
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

struct Fx {
    home: TempPlace,
    cwd: TempPlace,
}

fn fx() -> Fx {
    Fx {
        home: TempPlace::new("fde-ro-home-"),
        cwd: TempPlace::new("fde-ro-cwd-"),
    }
}

fn run(f: &Fx, cmd: &str) -> Output {
    gate_default_home(&f.cwd.path, &f.home.path, cmd)
}

#[test]
fn control_write_forms_are_denied_with_default_home_state_dir() {
    let f = fx();
    let mut failures = vec![];
    for c in [
        "sed -i s/a/b/ $X",
        "sed --in-place s/a/b/ $X",
        "git checkout -- $X",
        "git apply $X",
        "echo x > $X",
        "cp a $X",
    ] {
        let out = run(&f, c);
        if decision(&out).as_deref() != Some("deny") || code(&out) != Some(2) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "書き込み形は deny のはず (対照):\n{}",
        failures.join("\n")
    );
}

#[test]
fn git_read_subcommands_with_expansions_are_allowed() {
    let f = fx();
    let mut failures = vec![];
    for c in [
        // 実例 1
        r#"git log --format="%h %s" --diff-filter=D -1 $(git log --format=%h -1)"#,
        "git log --oneline $REF",
        "git show $(git rev-parse HEAD)",
        "git diff $A $B",
        "git status $P",
        "git rev-parse $REF",
        "git rev-list $(git rev-parse HEAD)",
        "git blame $F",
        "git branch --list $PAT",
        "git ls-files $D",
        "git grep foo $D",
        "git cat-file -p $OBJ",
        "git merge-base $A $B",
    ] {
        let out = run(&f, c);
        if decision(&out).as_deref() != Some("allow") || code(&out) != Some(0) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "git 読み取りは allow のはず:\n{}",
        failures.join("\n")
    );
}

#[test]
fn sed_without_in_place_with_expansions_is_allowed() {
    let f = fx();
    let mut failures = vec![];
    for c in [
        // 実例 2
        r#"for f in a.md b.md; do sed -n 1,8p -- "$f"; done"#,
        // 固定値の for は判定の前に展開されるので、引用符が無くても読み取り (912ff647 R1 の例外)
        "for f in a.md b.md; do sed -n 1,8p $f; done",
        r#"sed -n 1,8p -- "$F""#,
        r#"sed s/a/b/ -- "$F""#,
        r#"sed -n 1,8p -- "$(ls)""#,
    ] {
        let out = run(&f, c);
        if decision(&out).as_deref() != Some("allow") || code(&out) != Some(0) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "-i の無い sed は allow のはず:\n{}",
        failures.join("\n")
    );
}

/// backlog de4422ca: 二重引用符付きの展開も 1 語のオプションになりうるので、`--` が無ければ書き込み扱い。
#[test]
fn sed_with_quoted_expansion_as_file_name_without_double_dash_is_denied() {
    let f = fx();
    let mut failures = vec![];
    for c in [
        r#"for f in a.md b.md; do sed -n 1,8p "$f"; done"#,
        r#"sed -n 1,8p "$F""#,
        r#"sed s/a/b/ "$F""#,
        r#"sed -n 1,8p "$(ls)""#,
    ] {
        let out = run(&f, c);
        if decision(&out).as_deref() != Some("deny") || code(&out) != Some(2) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "`--` の無い引用符付き展開を持つ sed は deny のはず:\n{}",
        failures.join("\n")
    );
}

/// backlog 912ff647: 引用符の無い展開は語に分かれ、`-i` に化けうるので書き込み扱い。
#[test]
fn sed_with_unquoted_expansion_as_file_name_is_denied() {
    let f = fx();
    let mut failures = vec![];
    for c in ["sed -n 1,8p $F", "sed s/a/b/ $F", "sed -n 1,8p $(ls)"] {
        let out = run(&f, c);
        if decision(&out).as_deref() != Some("deny") || code(&out) != Some(2) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "引用符の無い展開を持つ sed は deny のはず:\n{}",
        failures.join("\n")
    );
}

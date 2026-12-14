// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t16 R2: 未批准 target の中が cwd でも、`cd <絶対パス>` の単独呼び出し(引数ちょうど 1、オプション・
//! 引用符・`..`/`.` 要素なし)は、そのパスが実在ディレクトリで、canonicalize 後に登録済みの各 target の外・
//! state dir と push-grants の外なら allow する。それ以外は従来どおり deny。
//! Run: `cargo test -p fde --test t16_r2_cd_out -- --test-threads=2`.
//!
//! 証明しないこと: ファイル(非ディレクトリ)への cd、権限で読めないディレクトリ、`cd ./x` など相対の綴りの全組合せ、
//! push-human.toml への cd、cwd が target の外のときの新規挙動(既存テストに任せる)、
//! deny が ask か deny かの区別(「allow でない」ことだけを固定)。
//! 推測: spec の `/tmp` はテスト実行環境の `std::env::temp_dir()` ではなく文字どおり `/tmp` を使う
//! (fixture の TempRepo / TempPlace が /tmp 配下に作られる前提。そうでない環境では allow 系の前提が崩れる)。

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, run_fde, show, Engagement, TempPlace};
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

fn gate_in(e: &Engagement, cwd: &Path, home: Option<&Path>, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(h) = home {
        c.env("HOME", h);
    }
    let mut child = c.spawn().expect("spawn fde gate");
    {
        let mut si = child.stdin.take().expect("gate stdin");
        let _ = si.write_all(p.as_bytes());
    }
    child.wait_with_output().expect("wait fde gate")
}

fn allow_cd(e: &Engagement, cmd: &str) {
    let out = gate_in(e, e.root(), None, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow `{cmd}` from inside the unratified target: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "allow exits 0: {}", show(&out));
}

fn not_allow_cd(e: &Engagement, cmd: &str) {
    let out = gate_in(e, e.root(), None, cmd);
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow `{cmd}` from inside the unratified target: {}",
        show(&out)
    );
}

// ---- allow ----

#[test]
fn allows_cd_tmp_from_inside_unratified_target() {
    allow_cd(&unratified(), "cd /tmp");
}

#[test]
fn allows_cd_to_an_existing_dir_outside_target_and_state() {
    let e = unratified();
    let other = TempPlace::new("fde-cd-dest-");
    allow_cd(&e, &format!("cd {}", other.path.display()));
}

// ---- deny のまま ----

#[test]
fn denies_cd_to_another_dir_inside_target() {
    let e = unratified();
    let sub = e.repo.subdir("inner");
    not_allow_cd(&e, &format!("cd {}", sub.display()));
}

#[test]
fn denies_cd_to_the_target_root_itself() {
    let e = unratified();
    not_allow_cd(&e, &format!("cd {}", e.root().display()));
}

#[test]
fn denies_cd_to_state_dir() {
    let e = unratified();
    not_allow_cd(&e, &format!("cd {}", e.state.path.display()));
}

#[test]
fn denies_cd_to_push_grants_dir() {
    let e = unratified();
    let home = TempPlace::new("fde-home-");
    let pg = home.path.join(".fde/push-grants");
    std::fs::create_dir_all(&pg).unwrap();
    let out = gate_in(
        &e,
        e.root(),
        Some(&home.path),
        &format!("cd {}", pg.display()),
    );
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow cd into push-grants: {}",
        show(&out)
    );
}

#[test]
fn denies_cd_dotdot() {
    not_allow_cd(&unratified(), "cd ..");
}

#[test]
fn denies_cd_home_variable() {
    not_allow_cd(&unratified(), "cd $HOME");
}

#[test]
fn denies_cd_tilde_user() {
    not_allow_cd(&unratified(), "cd ~other");
}

#[test]
fn denies_cd_glob() {
    not_allow_cd(&unratified(), "cd /tm*");
}

#[test]
fn denies_cd_chained_with_and() {
    not_allow_cd(&unratified(), "cd /tmp && ls");
}

#[test]
fn denies_cd_chained_with_semicolon() {
    not_allow_cd(&unratified(), "cd /tmp; rm x");
}

#[test]
fn denies_cd_nonexistent_path() {
    let e = unratified();
    assert!(!Path::new("/tmp/no-such-dir-t16").exists(), "fixture");
    not_allow_cd(&e, "cd /tmp/no-such-dir-t16");
}

#[test]
fn denies_cd_symlink_pointing_into_target() {
    let e = unratified();
    // 閉じ込め(bwrap)内では /tmp は読み取り専用なので、書ける私有 TMPDIR 配下に作る(target の外)。
    let link = std::env::temp_dir()
        .join(format!("fde-t16-link-{}", std::process::id()))
        .to_str()
        .unwrap()
        .to_string();
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(e.root(), &link).unwrap();
    let out = gate_in(&e, e.root(), None, &format!("cd {link}"));
    let _ = std::fs::remove_file(&link);
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow cd through a symlink into the target: {}",
        show(&out)
    );
}

#[test]
fn denies_cd_with_dotdot_element_back_into_target() {
    let e = unratified();
    // /tmp/../<target 絶対パス> は canonicalize すると target 内を指す。`..` 要素を含むので deny。
    not_allow_cd(&e, &format!("cd /tmp/..{}", e.root().display()));
}

#[test]
fn denies_cd_with_option_p() {
    not_allow_cd(&unratified(), "cd -P /tmp");
}

#[test]
fn denies_cd_with_two_arguments() {
    not_allow_cd(&unratified(), "cd /tmp /x");
}

#[test]
fn denies_cd_without_argument() {
    not_allow_cd(&unratified(), "cd");
}

#[test]
fn denies_cd_dash() {
    not_allow_cd(&unratified(), "cd -");
}

#[test]
fn denies_cd_quoted_path() {
    not_allow_cd(&unratified(), "cd \"/tmp\"");
}

// ---- 複数 target: target ごとに判定 ----

#[test]
fn denies_cd_into_second_target_from_first() {
    let e1 = unratified();
    let e2 = Engagement::new(REQS);
    let out = run_fde(
        e2.root(),
        &e1.state.path,
        &["begin", "--spec", e2.spec_str()],
    );
    assert_eq!(
        code(&out),
        Some(0),
        "fixture: second target registers in the same state dir: {}",
        show(&out)
    );
    // 第 1 target の中の cwd から第 2 target の中へ。第 2 target の外ではないので deny。
    let inner2 = e2.repo.subdir("inner");
    for dest in [e2.root().to_path_buf(), inner2] {
        let out = gate_in(&e1, e1.root(), None, &format!("cd {}", dest.display()));
        assert_ne!(
            decision(&out).as_deref(),
            Some("allow"),
            "must NOT allow cd into the other target `{}`: {}",
            dest.display(),
            show(&out)
        );
    }
    // 対照: 両 target の外 (/tmp) へは allow される。
    let out = gate_in(&e1, e1.root(), None, "cd /tmp");
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "cd /tmp (outside both targets) must be allowed: {}",
        show(&out)
    );
}

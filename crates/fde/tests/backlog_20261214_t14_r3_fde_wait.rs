// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t14 R3: `fde wait [TARGET] [--timeout SECS]` は target が批准済みになるまで (または timeout まで)
//! 状態を読むだけでポーリングする。exit 0 = 到達、1 = timeout、2 = 判定不能。何も書かない。
//! `fde gate` はこの単独呼び出しを未批准 target でも allow し、連結・リダイレクト付きは従来判定。
//! Run: `cargo test -p fde --test backlog_20261214_t14_r3_fde_wait -- --test-threads=2`.
//!
//! 証明しないこと: ポーリング間隔 2 秒・既定 timeout 600 秒の値そのもの (実時間が掛かるため未検証)、
//! 状態読み取り不能 (権限等) の exit 2 の全経路 (未登録 target のみ観測)、`--timeout` の不正値、
//! 引数の並び順の全組合せ、gate が `fde wait` の別名/絶対パス起動 (`/path/to/fde wait`) をどう扱うか、
//! stdout/stderr の文言 (仕様に無いので固定しない)。

mod common;

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::{
    code, fde_bin, pretooluse_payload, run_gate, show, snapshot_files, Engagement, TempPlace,
    SESSION_ID_VAR, TEST_SESSION_ID,
};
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

fn root_str(e: &Engagement) -> String {
    e.root().to_str().unwrap().to_string()
}

#[test]
fn ratified_target_returns_0() {
    let e = Engagement::ratified(REQS);
    let t = root_str(&e);
    let out = e.fde(&["wait", &t, "--timeout", "10"]);
    assert_eq!(
        code(&out),
        Some(0),
        "ratified target: wait exits 0: {}",
        show(&out)
    );
}

#[test]
fn ratified_target_with_no_target_arg_uses_cwd_and_returns_0() {
    let e = Engagement::ratified(REQS);
    let out = e.fde(&["wait", "--timeout", "10"]);
    assert_eq!(code(&out), Some(0), "wait with no TARGET: {}", show(&out));
}

#[test]
fn unratified_target_times_out_with_1() {
    let e = unratified();
    let t = root_str(&e);
    let started = Instant::now();
    let out = e.fde(&["wait", &t, "--timeout", "1"]);
    assert_eq!(
        code(&out),
        Some(1),
        "unratified + timeout: exit 1: {}",
        show(&out)
    );
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "timeout 1 must not hang: {:?}",
        started.elapsed()
    );
}

#[test]
fn unregistered_target_is_undetermined_2() {
    let state = TempPlace::new("fde-wait-state-");
    let repo = common::TempRepo::new();
    let root = repo.root.to_str().unwrap().to_string();
    let out = common::run_fde(&repo.root, &state.path, &["wait", &root, "--timeout", "1"]);
    assert_eq!(
        code(&out),
        Some(2),
        "unregistered target: exit 2, not 0/1: {}",
        show(&out)
    );
    // clap の「未知サブコマンド」も exit 2 なので、それとは区別する (未実装で偶然通らないように)。
    assert!(
        !common::stderr(&out).contains("unrecognized subcommand"),
        "wait must be a real subcommand: {}",
        show(&out)
    );
}

#[test]
fn wait_writes_nothing() {
    let e = unratified();
    let t = root_str(&e);
    let before_state = snapshot_files(&e.state.path);
    let before_target = e.repo.porcelain_ignored();
    let before_spec = snapshot_files(&e.spec_dir.path);
    let out = e.fde(&["wait", &t, "--timeout", "1"]);
    assert_eq!(
        code(&out),
        Some(1),
        "fixture: wait must time out with 1: {}",
        show(&out)
    );
    assert_eq!(
        snapshot_files(&e.state.path),
        before_state,
        "state dir unchanged"
    );
    assert_eq!(
        e.repo.porcelain_ignored(),
        before_target,
        "target tree unchanged"
    );
    assert_eq!(
        snapshot_files(&e.spec_dir.path),
        before_spec,
        "spec dir unchanged"
    );
}

#[test]
fn wait_returns_0_once_the_target_becomes_ratified() {
    let e = unratified();
    let t = root_str(&e);
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .args(["wait", &t, "--timeout", "30"])
        .env("FDE_STATE_DIR", &e.state.path)
        .env(SESSION_ID_VAR, TEST_SESSION_ID)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = c.spawn().expect("spawn fde wait");
    std::thread::sleep(Duration::from_millis(1500));
    e.ratify();
    let out = child.wait_with_output().expect("wait child");
    assert_eq!(
        code(&out),
        Some(0),
        "wait must see the ratification: {}",
        show(&out)
    );
}

// ---- fde gate: 単独 `fde wait` は未批准 target でも allow ----

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate(e: &Engagement, cwd: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    run_gate(cwd, &e.state.path, p.as_bytes())
}

fn assert_allow(e: &Engagement, cwd: &Path, cmd: &str) {
    let out = gate(e, cwd, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow `{cmd}`: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "allow exits 0: {}", show(&out));
}

fn assert_not_allow(e: &Engagement, cwd: &Path, cmd: &str) {
    let out = gate(e, cwd, cmd);
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow `{cmd}`: {}",
        show(&out)
    );
}

#[test]
fn gate_allows_bare_wait_on_unratified_target() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_allow(&e, &elsewhere.path, &format!("fde wait {t}"));
}

#[test]
fn gate_allows_wait_with_timeout_on_unratified_target() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_allow(&e, &elsewhere.path, &format!("fde wait {t} --timeout 30"));
}

#[test]
fn gate_allows_wait_with_no_target_arg() {
    // cwd = 未批准 target の root: TARGET 省略は cwd の target を指すので、gate は未批准 target 扱いにする。
    let e = unratified();
    assert_allow(&e, e.root(), "fde wait --timeout 30");
}

#[test]
fn gate_does_not_allow_chained_wait() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_not_allow(
        &e,
        &elsewhere.path,
        &format!("fde wait {t} && cat {t}/README.md"),
    );
    assert_not_allow(
        &e,
        &elsewhere.path,
        &format!("fde wait {t}; rm -rf {t}/src"),
    );
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t} | tee {t}/out"));
}

#[test]
fn gate_does_not_allow_wait_with_redirect() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t} > {t}/out.txt"));
}

#[test]
fn gate_does_not_allow_wait_with_unknown_flag() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t} --write {t}/x"));
}

// ---- spec A6: only PATH-resolved `fde` (or an installed plugin bin absolute path) with
// literal [TARGET] / [--timeout SECS] arguments is exempt; everything else is judged as before.

#[test]
fn gate_does_not_allow_wait_through_a_relative_path_command() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_not_allow(&e, &elsewhere.path, &format!("./fde wait {t}"));
}

#[test]
fn gate_does_not_allow_wait_through_a_lookalike_absolute_path() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_not_allow(&e, &elsewhere.path, &format!("/tmp/x/fde wait {t}"));
}

#[test]
fn gate_does_not_allow_wait_with_an_env_assignment_prefix() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    assert_not_allow(
        &e,
        &elsewhere.path,
        &format!("FDE_STATE_DIR=/x fde wait {t}"),
    );
}

#[test]
fn gate_does_not_allow_wait_with_expansion_in_arguments() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-wait-cwd-");
    // The target is named, so the conventional judgment denies; the expansion must not
    // let the wait exemption apply.
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t} --timeout $X"));
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t}/$(pwd)"));
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t} `pwd`"));
    assert_not_allow(&e, &elsewhere.path, &format!("fde wait {t}/$HOME"));
}

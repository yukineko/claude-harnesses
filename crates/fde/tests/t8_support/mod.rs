// Integration-test support: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t8 の R1/R2 テストが共有する fixture。`fde run stall` を CLI として黒箱で叩く。
//!
//! 独立したテスト作成者が書いた（CLAUDE.md §2(a)）。実装者はテストを通すために編集しない。
//!
//! fixture の形式（src/ を読んで合わせた。実装を変えるときはここも同時に直す）:
//! - state dir は `FDE_STATE_DIR`、対象は `<state>/targets/<key>/`（key は `fde resolve` の出力）。
//! - `registration.json` の `registered_at`（unix 秒）を直接書き換えて登録時刻を作る。
//! - `evidence.json`（schema 4）の各 record の `recorded_at`（unix 秒）を直接書き換える。
//!   `imported_from` は `{os, hostname, fde_version, ratified_head, sha256}`（deny_unknown_fields）。
//! - 連続失敗は実物の `fde run classify` を同じ失敗出力で繰り返して作る
//!   （`classify-streak.json` = `{epoch, req, class, pattern_id, exit_code, count}`、
//!   shrink は 3 回目）。epoch 不一致は epoch 文字列だけを書き換えて作る。
//! - idle 上限は `<state>/targets/<key>/target.toml` の `[stall] idle_secs`。
//! - 時刻は feature `test-clock` + 環境変数 `FDE_TEST_NOW`（unix 秒）。それを使わない
//!   idle テストは「実時刻 - 十分大きい／小さい差」で書き、境界を突かない。
//!
//! 書き込みはすべて `$TMPDIR`（`tempfile` の既定）配下。

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{json, Value};

use crate::common::{
    code, fde_bin, parse_resolved, show, stderr, stdout, Engagement, SESSION_ID_VAR,
    TEST_SESSION_ID,
};

pub const DEFAULT_LIMIT: u64 = 3600;

pub fn real_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

pub fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

pub fn read_json(p: &PathBuf) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

pub fn write_json(p: &PathBuf, v: &Value) {
    fs::write(p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
}

/// 未批准の登録済み target（begin だけ）。
pub fn registered(reqs: &[(&str, &str)]) -> Engagement {
    let e = Engagement::new(reqs);
    e.begin();
    e
}

/// 批准済み target。
pub fn ratified(reqs: &[(&str, &str)]) -> Engagement {
    Engagement::ratified(reqs)
}

fn flag_cmd(e: &Engagement, req: &str) -> (PathBuf, String) {
    let flag = e.spec_dir.path.join(format!("flag-{req}"));
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    (flag, cmd)
}

/// 実物の RED を 1 件記録する（フラグ無し = 失敗）。
pub fn red(e: &Engagement, req: &str) {
    let (_flag, cmd) = flag_cmd(e, req);
    let out = e.fde(&["evidence", "red", "--req", req, "--cmd", &cmd]);
    assert_eq!(code(&out), Some(0), "fixture RED {req}: {}", show(&out));
}

/// 実物の GREEN を 1 件記録する（RED が先にあること）。
pub fn green(e: &Engagement, req: &str) {
    let (flag, cmd) = flag_cmd(e, req);
    fs::write(&flag, "").unwrap();
    let out = e.fde(&["evidence", "green", "--req", req, "--cmd", &cmd]);
    assert_eq!(code(&out), Some(0), "fixture GREEN {req}: {}", show(&out));
}

/// 実物の PASS を 1 件記録する。
pub fn pass(e: &Engagement, req: &str) {
    let out = e.fde(&["evidence", "pass", "--req", req, "--cmd", "true"]);
    assert_eq!(code(&out), Some(0), "fixture PASS {req}: {}", show(&out));
}

/// 登録時刻を書き換える。
pub fn set_registered_at(e: &Engagement, at: u64) {
    let p = target_dir(e).join("registration.json");
    let mut v = read_json(&p);
    v["registered_at"] = json!(at);
    write_json(&p, &v);
}

/// 登録時刻に任意の JSON 値を書く（読めない値の fixture）。
pub fn set_registered_at_raw(e: &Engagement, raw: Value) {
    let p = target_dir(e).join("registration.json");
    let mut v = read_json(&p);
    v["registered_at"] = raw;
    write_json(&p, &v);
}

pub fn remove_registered_at(e: &Engagement) {
    let p = target_dir(e).join("registration.json");
    let mut v = read_json(&p);
    v.as_object_mut().unwrap().remove("registered_at");
    write_json(&p, &v);
}

/// 台帳の全 record を `f(index, record)` で書き換える。
pub fn edit_records(e: &Engagement, f: impl Fn(usize, &mut Value)) {
    let p = target_dir(e).join("evidence.json");
    let mut v = read_json(&p);
    for (i, r) in v["records"].as_array_mut().unwrap().iter_mut().enumerate() {
        f(i, r);
    }
    write_json(&p, &v);
}

/// 全 record の `recorded_at` を `at` にする。
pub fn set_all_recorded_at(e: &Engagement, at: u64) {
    edit_records(e, |_, r| r["recorded_at"] = json!(at));
}

pub fn imported_from() -> Value {
    json!({
        "os": "macos",
        "hostname": "mac-a",
        "fde_version": "0.0.0-test",
        "ratified_head": "0".repeat(40),
        "sha256": "0".repeat(64),
    })
}

pub fn write_target_toml(e: &Engagement, text: &str) {
    fs::write(target_dir(e).join("target.toml"), text).unwrap();
}

/// `fde run stall` を target root から叩く。`now` があれば `FDE_TEST_NOW` を付ける。
pub fn stall_with(e: &Engagement, now: Option<u64>) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .args(["run", "stall"])
        .env("FDE_STATE_DIR", &e.state.path)
        .env(SESSION_ID_VAR, TEST_SESSION_ID)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("FDE_TEST_NOW");
    if let Some(n) = now {
        c.env("FDE_TEST_NOW", n.to_string());
    }
    c.output().expect("spawn fde")
}

pub fn stall(e: &Engagement) -> Output {
    stall_with(e, None)
}

/// exit `want` を確かめ、stdout の JSON を返す。
pub fn json_exit(out: &Output, want: i32, what: &str) -> Value {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    serde_json::from_str(stdout(out).trim()).unwrap_or_else(|err| {
        panic!(
            "{what}: stdout must be one JSON object ({err}): {}",
            show(out)
        )
    })
}

/// 停滞なし: exit 0、`stalled: false`、reasons が空。
pub fn assert_not_stalled(out: &Output, what: &str) -> Value {
    let v = json_exit(out, 0, what);
    assert_eq!(v["stalled"], json!(false), "{what}: {v}");
    assert_eq!(
        v["reasons"].as_array().map(Vec::len),
        Some(0),
        "{what}: reasons must be an empty array: {v}"
    );
    v
}

/// 停滞あり: exit 1、`stalled: true`。reasons を返す。
pub fn assert_stalled(out: &Output, what: &str) -> Vec<Value> {
    let v = json_exit(out, 1, what);
    assert_eq!(v["stalled"], json!(true), "{what}: {v}");
    let r = v["reasons"]
        .as_array()
        .unwrap_or_else(|| panic!("{what}: reasons: {v}"));
    assert!(!r.is_empty(), "{what}: stalled needs a reason: {v}");
    r.clone()
}

pub fn reason_of<'a>(reasons: &'a [Value], kind: &str) -> Option<&'a Value> {
    reasons.iter().find(|r| r["kind"] == json!(kind))
}

/// 判定不能: exit 2。「未知のサブコマンドで clap が exit 2」を判定不能と読み違えないよう、
/// stderr が説明を持ち、clap の usage エラーでないことも要求する。
pub fn assert_undetermined(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: {}", show(out));
    let err = stderr(out);
    assert!(
        !err.trim().is_empty(),
        "{what}: stderr must say why: {}",
        show(out)
    );
    assert!(
        !err.contains("unrecognized subcommand") && !err.contains("Usage:"),
        "{what}: this is a clap usage error, not an undetermined stall: {}",
        show(out)
    );
    assert!(
        !stdout(out).contains("\"stalled\": false") && !stdout(out).contains("\"stalled\":false"),
        "{what}: undetermined must never read as not stalled: {}",
        show(out)
    );
}

// ---- 連続失敗（実物の classify） ----

pub fn streak_path(e: &Engagement) -> PathBuf {
    target_dir(e).join("classify-streak.json")
}

/// 実物の `fde run classify` を `times` 回、同じ impl 失敗出力で叩く。失敗出力は実物の
/// `fde evidence green` の失敗（RED 記録のあと同じ失敗 CMD の GREEN）から取る。
pub fn classify_fail(e: &Engagement, req: &str, times: usize) {
    let cmd = "echo 'assertion failed: left == right'; echo 'detail on stderr' >&2; exit 1";
    let out = e.fde(&["evidence", "red", "--req", req, "--cmd", cmd]);
    assert_eq!(code(&out), Some(0), "fixture RED: {}", show(&out));
    let out = e.fde(&["evidence", "green", "--req", req, "--cmd", cmd]);
    assert_eq!(code(&out), Some(1), "fixture failing GREEN: {}", show(&out));
    let f = e.spec_dir.path.join("fail-output.txt");
    fs::write(&f, format!("{}{}", stdout(&out), stderr(&out))).unwrap();
    for i in 0..times {
        let out = e.fde(&[
            "run",
            "classify",
            "--req",
            req,
            "--exit-code",
            "1",
            "--output-file",
            f.to_str().unwrap(),
        ]);
        assert_eq!(code(&out), Some(0), "fixture classify #{i}: {}", show(&out));
    }
    let v = read_json(&streak_path(e));
    assert_eq!(v["count"], json!(times), "fixture streak: {v}");
    assert_eq!(v["req"], json!(req), "fixture streak: {v}");
    assert_ne!(
        v["class"],
        json!("undetermined"),
        "fixture streak must be a shrinkable class: {v}"
    );
}

/// 完了済み target（全要件 RED→GREEN）。`fde report` は呼ばない（呼ぶと review entry が出うる）。
pub fn complete(e: &Engagement, reqs: &[&str]) {
    for r in reqs {
        red(e, r);
        green(e, r);
    }
    let out = e.fde(&["evidence", "verify"]);
    assert_eq!(
        code(&out),
        Some(0),
        "fixture must be complete: {}",
        show(&out)
    );
}

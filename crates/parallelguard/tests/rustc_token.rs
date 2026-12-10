//! pg-load RED: cargo の `build.rustc-wrapper` 用トークン機構（ユーザー裁定 2026-12-10）。
//!
//! 性質で固定する（閾値の具体値は発明しない）:
//! - `token_limit` は常に >= 1、測れなければ 1、コア・メモリが増えても減らない
//! - 上限超過は deny ではなく **待機**し、解放後に進む
//! - トークン機構が壊れたら（ロックファイル作成不能）**同時 1 本**に縮退
//! - wrapper は子の終了コードをそのまま返す
//!
//! バイナリ側 I/F: `parallelguard rustc-wrapper <rustc> <args...>`（cargo は
//! `wrapper rustc args...` で呼ぶ）。環境変数 `PARALLELGUARD_RUSTC_TOKEN_DIR`（ロックの置き場）と
//! `PARALLELGUARD_RUSTC_TOKENS`（N の明示上書き。テスト用）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::rustc_token::{run_wrapper, token_limit, TokenPool};
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// このファイルのテストを直列化する。flock の fd は fork〜exec の間だけ子に引き継がれるため、
/// 同一プロセス内で別スレッドのテストが子を spawn すると、drop したトークンの解放が一瞬遅れる
/// （実測 2026-12-10: 並列 5/30 失敗・直列 0/30）。本番の rustc-wrapper は単一スレッドなので
/// この競合は起きない。assert は変更していない（スケジューリングだけを固定する）。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const GIB: u64 = 1024 * 1024;

#[test]
fn token_limit_is_at_least_one_and_unmeasured_is_one() {
    let _serial = serial();
    for cores in [None, Some(1), Some(12), Some(128)] {
        for mem in [None, Some(0), Some(GIB), Some(64 * GIB)] {
            assert!(token_limit(cores, mem) >= 1, "{cores:?} {mem:?}");
        }
    }
    assert!(
        token_limit(Some(16), Some(32 * GIB)) > 1,
        "対照: 潤沢なら 1 超"
    );
    assert_eq!(token_limit(None, Some(32 * GIB)), 1);
    assert_eq!(token_limit(Some(16), None), 1);
    assert_eq!(token_limit(None, None), 1);
}

#[test]
fn token_limit_is_monotonic_in_cores_and_memory() {
    let _serial = serial();
    let mut prev = 0;
    for cores in [1, 2, 4, 8, 16, 64] {
        let l = token_limit(Some(cores), Some(64 * GIB));
        assert!(l >= prev, "cores {cores}");
        prev = l;
    }
    let mut prev = 0;
    for mem in [0, GIB / 2, GIB, 4 * GIB, 16 * GIB, 64 * GIB] {
        let l = token_limit(Some(16), Some(mem));
        assert!(l >= prev, "mem {mem}");
        prev = l;
    }
    assert!(token_limit(Some(16), Some(64 * GIB)) > token_limit(Some(1), Some(0)));
}

#[test]
fn pool_has_requested_limit_and_zero_is_clamped_to_one() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let p = TokenPool::open(d.path(), 3);
    assert_eq!(p.effective_limit(), 3);
    assert!(!p.is_degraded());
    let p0 = TokenPool::open(d.path(), 0);
    assert_eq!(p0.effective_limit(), 1);
}

#[test]
fn try_acquire_stops_at_limit_and_drop_releases() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let p = TokenPool::open(d.path(), 2);
    let a = p.try_acquire().expect("1 個目");
    let b = p.try_acquire().expect("2 個目");
    assert!(p.try_acquire().is_none(), "3 個目は空きが無い");
    drop(a);
    let c = p.try_acquire();
    assert!(c.is_some(), "解放後は取れる");
    drop((b, c));
}

#[test]
fn exceeding_the_limit_waits_instead_of_denying() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().to_path_buf();
    let p = TokenPool::open(&dir, 1);
    let held = p.acquire();
    let (tx, rx) = mpsc::channel();
    let t = std::thread::spawn(move || {
        let p2 = TokenPool::open(&dir, 1);
        let _t = p2.acquire(); // 待つ
        tx.send(()).unwrap();
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(400)).is_err(),
        "保持中は進めない"
    );
    drop(held);
    assert!(
        rx.recv_timeout(Duration::from_secs(10)).is_ok(),
        "解放後に進む（deny ではなく待機）"
    );
    t.join().unwrap();
}

#[test]
fn broken_token_dir_degrades_to_one_at_a_time() {
    let _serial = serial();
    // 対照: 健全なら縮退しない
    let ok = tempfile::tempdir().unwrap();
    assert!(!TokenPool::open(ok.path(), 4).is_degraded());

    let d = tempfile::tempdir().unwrap();
    let blocker = d.path().join("blocker");
    std::fs::write(&blocker, b"x").unwrap();
    let p = TokenPool::open(&blocker.join("tokens"), 4);
    assert!(p.is_degraded());
    assert_eq!(p.effective_limit(), 1);
    let first = p.try_acquire();
    assert!(first.is_some(), "縮退しても 1 本は走れる（deny しない）");
    assert!(p.try_acquire().is_none(), "同時 1 本");
    drop(first);
}

#[test]
fn run_wrapper_passes_through_exit_code() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let p = TokenPool::open(d.path(), 2);
    let argv =
        |code: &str| -> Vec<OsString> { ["sh", "-c", code].iter().map(OsString::from).collect() };
    assert_eq!(run_wrapper(&p, &argv("exit 0")), 0);
    assert_eq!(run_wrapper(&p, &argv("exit 7")), 7);
    // 起動できない子は 0 にならない
    let missing = vec![OsString::from("/no/such/rustc")];
    assert_ne!(run_wrapper(&p, &missing), 0);
    // 実行後にトークンが残っていない
    let a = p.try_acquire();
    let b = p.try_acquire();
    assert!(
        a.is_some() && b.is_some(),
        "wrapper 終了後にトークンが返っている"
    );
}

fn wrapper(dir: &Path, tokens: &str, script: &str) -> std::process::Child {
    Command::new(BIN)
        .args(["rustc-wrapper", "sh", "-c", script])
        .env("PARALLELGUARD_RUSTC_TOKEN_DIR", dir)
        .env("PARALLELGUARD_RUSTC_TOKENS", tokens)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

#[test]
fn binary_subcommand_returns_child_exit_code() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    for code in [0, 3, 101] {
        let mut c = wrapper(d.path(), "2", &format!("exit {code}"));
        assert_eq!(c.wait().unwrap().code(), Some(code));
    }
}

#[test]
fn binary_subcommand_serializes_when_limit_is_one() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("log");
    let tok = d.path().join("tok");
    let script = format!("echo s >> {l}; sleep 0.4; echo e >> {l}", l = log.display());
    let kids: Vec<_> = (0..3).map(|_| wrapper(&tok, "1", &script)).collect();
    for mut k in kids {
        assert_eq!(
            k.wait().unwrap().code(),
            Some(0),
            "待機であって deny ではない"
        );
    }
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        lines,
        ["s", "e", "s", "e", "s", "e"],
        "重なって走っていない"
    );
}

#[test]
fn binary_subcommand_with_broken_token_dir_still_runs_and_passes_exit_code() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let blocker = d.path().join("blocker");
    std::fs::write(&blocker, b"x").unwrap();
    let mut c = wrapper(&blocker.join("tok"), "4", "exit 5");
    assert_eq!(c.wait().unwrap().code(), Some(5));
}

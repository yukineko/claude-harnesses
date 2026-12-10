//! pg-procscan RED: トークン機構（flock / abstract socket）が使えないとき、`Held::Unenforced`
//! （上限なしで rustc を走らせる fail-open）ではなく、/proc を走査して他の
//! `parallelguard rustc-wrapper` がいなくなるまで待つ（＝同時 1 本に縮退）。
//! ユーザー裁定 2026-12-10「こわれてたときはprocessをさがして」。
//!
//! 提案 API（このファイルが固定する。実装側はこの名前・型に合わせる）:
//! - `rustc_token::other_wrappers_running(proc_root: &Path, self_pid: u32) -> Determination<bool>`
//!   `<proc_root>/<数字の pid>/cmdline`（NUL 区切り argv）を走査する。次を満たす pid が
//!   `self_pid` 以外に 1 つでもあれば `Known(true)`:
//!   argv[0] の basename が `parallelguard` かつ argv[1..] に `rustc-wrapper` を含む。
//!   無ければ `Known(false)`。root が読めない・cmdline が読めない pid があり、かつ wrapper を
//!   確認できなかったときは `Undetermined`（判定不能は制限側。呼び出し側は「他がいる」と扱う）。
//!   数字でないエントリ（`self`, `cpuinfo` 等）は無視する。
//! - `TokenPool::open_procscan_only(proc_root: &Path) -> TokenPool`
//!   flock スロットも abstract socket も使えない状態（abstract_name None・slots 空に相当）を
//!   表す pool。`is_degraded() == true` / `effective_limit() == 1`。`try_acquire` は
//!   `other_wrappers_running(proc_root, 現在 pid)` が `Known(false)` のときだけ `Some`、
//!   `Known(true)` / `Undetermined` では `None`（`Held::Unenforced` は返さない）。
//! - バイナリ: 環境変数 `PARALLELGUARD_RUSTC_TOKEN_MODE=procscan` で flock/socket を使わず
//!   procscan のみのプールを強制する（テスト用注入）。走査 root は既存の
//!   `PARALLELGUARD_PROC_ROOT`。
//!
//! 待ちの上限は実装に委ねる。上限到達時は「エラー終了」か「待ち続ける」のどちらでもよいが、
//! 他 wrapper がいる（または判定不能の）間に子を起動してはならない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::rustc_token::{other_wrappers_running, TokenPool};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// プロセス生成を伴うテストを直列化する（tests/rustc_token.rs と同じ理由）。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
/// 実在しえない大きい pid（fake /proc 内でだけ使う）。
const OTHER_PID: u32 = 4_000_001;
const SELF_PID: u32 = 4_000_002;

/// `<root>/<pid>/cmdline` を NUL 区切りで書く。
fn put_proc(root: &Path, pid: u32, argv: &[&str]) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    let mut bytes = Vec::new();
    for a in argv {
        bytes.extend_from_slice(a.as_bytes());
        bytes.push(0);
    }
    std::fs::write(d.join("cmdline"), bytes).unwrap();
}

fn put_other_wrapper(root: &Path, pid: u32) {
    put_proc(
        root,
        pid,
        &[
            "/usr/bin/parallelguard",
            "rustc-wrapper",
            "rustc",
            "--crate-name",
            "x",
        ],
    );
}

// ---- lib: 走査関数 -------------------------------------------------------

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn scan_sees_other_wrapper_as_running() {
    let d = tempfile::tempdir().unwrap();
    put_other_wrapper(d.path(), OTHER_PID);
    put_proc(
        d.path(),
        SELF_PID,
        &["parallelguard", "rustc-wrapper", "rustc"],
    );
    assert_eq!(
        other_wrappers_running(d.path(), SELF_PID),
        Determination::known(true)
    );
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn scan_ignores_only_self() {
    let d = tempfile::tempdir().unwrap();
    put_proc(
        d.path(),
        SELF_PID,
        &["parallelguard", "rustc-wrapper", "rustc"],
    );
    assert_eq!(
        other_wrappers_running(d.path(), SELF_PID),
        Determination::known(false),
        "自分の pid だけなら他はいない"
    );
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn scan_ignores_unrelated_processes() {
    let d = tempfile::tempdir().unwrap();
    put_proc(d.path(), 11, &["/bin/bash", "-c", "echo rustc-wrapper"]); // argv[0] が違う
    put_proc(d.path(), 12, &["/usr/bin/parallelguard", "gate"]); // rustc-wrapper ではない
    put_proc(d.path(), 13, &["/usr/bin/rustc", "--version"]);
    put_proc(
        d.path(),
        14,
        &["/usr/bin/other-parallelguard", "rustc-wrapper"],
    ); // 名前が違う
    std::fs::write(d.path().join("cpuinfo"), b"x").unwrap(); // 数字でないファイル
    std::fs::create_dir_all(d.path().join("self")).unwrap(); // 数字でないディレクトリ
    std::fs::create_dir_all(d.path().join("99")).unwrap();
    std::fs::write(d.path().join("99").join("cmdline"), b"").unwrap(); // カーネルスレッド相当（空）
    assert_eq!(
        other_wrappers_running(d.path(), SELF_PID),
        Determination::known(false)
    );
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn scan_unreadable_cmdline_is_undetermined_not_clean() {
    let d = tempfile::tempdir().unwrap();
    put_proc(d.path(), 11, &["/bin/sh"]);
    // cmdline が読めない pid（ディレクトリだけ。読み取り失敗を再現）
    std::fs::create_dir_all(d.path().join("12")).unwrap();
    let r = other_wrappers_running(d.path(), SELF_PID);
    assert!(
        matches!(r, Determination::Undetermined(_)),
        "読めない pid があり wrapper を確認できないなら判定不能（Known(false) は fail-open）: {r:?}"
    );
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn scan_missing_root_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let r = other_wrappers_running(&d.path().join("no-such-proc"), SELF_PID);
    assert!(
        matches!(r, Determination::Undetermined(_)),
        "root が無い＝走査できない＝判定不能: {r:?}"
    );
}

// ---- lib: Unenforced を返さない degraded プール ---------------------------

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn procscan_pool_is_degraded_and_waits_while_other_wrapper_runs() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    put_other_wrapper(d.path(), OTHER_PID);
    let p = TokenPool::open_procscan_only(d.path());
    assert!(p.is_degraded());
    assert_eq!(p.effective_limit(), 1);
    assert!(
        p.try_acquire().is_none(),
        "他 wrapper がいる間は取れない（Held::Unenforced なら Some になってしまう）"
    );
    std::fs::remove_dir_all(d.path().join(OTHER_PID.to_string())).unwrap();
    assert!(p.try_acquire().is_some(), "いなくなったら取れる");
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn procscan_pool_does_not_run_when_proc_is_unscannable() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let p = TokenPool::open_procscan_only(&d.path().join("no-such-proc"));
    assert!(
        p.try_acquire().is_none(),
        "走査できない＝他が走っているとみなして待つ（判定不能は制限側）"
    );
    let d2 = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d2.path().join("12")).unwrap(); // cmdline 読めない pid
    let p2 = TokenPool::open_procscan_only(d2.path());
    assert!(p2.try_acquire().is_none(), "cmdline 不可も同じく待つ");
}

// ---- バイナリ: parallelguard rustc-wrapper ---------------------------------

/// token 機構を使えない設定（procscan 強制）で `parallelguard rustc-wrapper sh -c <script>` を起動。
fn procscan_wrapper(proc_root: &Path, script: &str) -> Child {
    Command::new(BIN)
        .args(["rustc-wrapper", "sh", "-c", script])
        .env("PARALLELGUARD_RUSTC_TOKEN_MODE", "procscan")
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_RUSTC_TOKENS", "4")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn kill(mut c: Child) {
    let _ = c.kill();
    let _ = c.wait();
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn binary_does_not_start_child_while_other_wrapper_runs_then_starts_after() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    put_other_wrapper(&proc_root, OTHER_PID);
    let marker = d.path().join("ran");
    let mut c = procscan_wrapper(
        &proc_root,
        &format!("echo ran > {}; exit 5", marker.display()),
    );

    std::thread::sleep(Duration::from_millis(800));
    let early = (marker.exists(), c.try_wait().unwrap());
    if early.0 || early.1.is_some() {
        kill(c);
        panic!("他 wrapper がいる間に子を起動した/終了した（Unenforced 相当の fail-open）: marker={} status={:?}", early.0, early.1);
    }

    std::fs::remove_dir_all(proc_root.join(OTHER_PID.to_string())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(s) = c.try_wait().unwrap() {
            break s;
        }
        if Instant::now() > deadline {
            kill(c);
            panic!("他がいなくなっても 10 秒以内に進まない");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(5), "子の終了コードをそのまま返す");
    assert!(marker.exists(), "いなくなったら子を起動する");
}

#[test]
#[ignore = "RED(pg-procscan): 実装待ち"]
fn binary_does_not_run_when_proc_root_is_unscannable() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let marker = d.path().join("ran");
    let c = procscan_wrapper(
        &d.path().join("no-such-proc"),
        &format!("echo ran > {}", marker.display()),
    );
    std::thread::sleep(Duration::from_millis(800));
    let ran = marker.exists();
    kill(c);
    assert!(
        !ran,
        "/proc を走査できないときは判定不能＝制限側。上限なしで走ってはならない（待つかエラー終了は可）"
    );
}

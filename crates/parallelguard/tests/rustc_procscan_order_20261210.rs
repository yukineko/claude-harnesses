//! pg-procscan 順序・timeout の独立テスト（実装者とは別に書いた）。
//! ユーザー裁定 2026-12-10「timeout をいれることと相互待ち問題は解決して」。
//!
//! 固定する仕様:
//! - 自分より古い wrapper が 1 本でもいれば待つ。古さは `/proc/<pid>/stat` の starttime
//!   （field 22。最後の ')' 以降で split）、同値は pid の小さい方が古い。
//! - 他の stat が読めない・解析できない → その wrapper は古い。自分の stat が読めない → 自分が最新。
//! - procscan の待ちは既定 600 秒、`PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS` で上書き。正の整数でなければ既定。
//!   上限到達で rustc を起動せず exit 124、stderr に「秒待っても先行 wrapper が終わらない」。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::rustc_token::{other_wrappers_running, procscan_timeout_from};
use std::io::Write;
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
const OLD_PID: u32 = 4_000_001;
const NEW_PID: u32 = 4_000_002;

fn put_cmdline(root: &Path, pid: u32) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    let mut bytes = Vec::new();
    for a in ["/usr/bin/parallelguard", "rustc-wrapper", "rustc"] {
        bytes.extend_from_slice(a.as_bytes());
        bytes.push(0);
    }
    std::fs::write(d.join("cmdline"), bytes).unwrap();
}

/// field 22 = `start` の stat 文字列（comm は `comm`）。
fn stat_line(pid: u32, comm: &str, start: u64) -> String {
    format!(
        "{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"
    )
}

fn put_stat_raw(root: &Path, pid: u32, content: &str) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("stat"), content).unwrap();
}

fn put_wrapper(root: &Path, pid: u32, start: u64) {
    put_cmdline(root, pid);
    put_stat_raw(root, pid, &stat_line(pid, "parallelguard", start));
}

/// 自分自身のエントリ（実 /proc では必ず cmdline も stat もある。cmdline は wrapper 形で自分は除外される）。
fn put_self(root: &Path, pid: u32, start: u64) {
    put_cmdline(root, pid);
    put_stat_raw(root, pid, &stat_line(pid, "me", start));
}

fn remove_proc(root: &Path, pid: u32) {
    std::fs::remove_dir_all(root.join(pid.to_string())).unwrap();
}

// ---------- 1. 順序 ----------

#[test]
fn older_wrapper_exists_is_known_true() {
    let d = tempfile::tempdir().unwrap();
    put_wrapper(d.path(), OLD_PID, 100);
    put_self(d.path(), NEW_PID, 200);
    assert_eq!(
        other_wrappers_running(d.path(), NEW_PID),
        Determination::known(true)
    );
}

#[test]
fn only_newer_wrapper_is_known_false() {
    let d = tempfile::tempdir().unwrap();
    put_wrapper(d.path(), NEW_PID, 200);
    put_self(d.path(), OLD_PID, 100);
    assert_eq!(
        other_wrappers_running(d.path(), OLD_PID),
        Determination::known(false)
    );
}

#[test]
fn equal_starttime_smaller_pid_is_older_from_both_views() {
    let d = tempfile::tempdir().unwrap();
    put_wrapper(d.path(), OLD_PID, 500);
    put_wrapper(d.path(), NEW_PID, 500);
    // 小さい pid が古い: 大きい pid の視点では待つ、小さい pid の視点では待たない。
    assert_eq!(
        other_wrappers_running(d.path(), NEW_PID),
        Determination::known(true),
        "同値なら pid が小さい OLD_PID が古い。NEW_PID は待つ"
    );
    assert_eq!(
        other_wrappers_running(d.path(), OLD_PID),
        Determination::known(false),
        "同値なら pid が小さい OLD_PID は誰も待たない"
    );
}

// ---------- 2. 相互待ちが起きない ----------

#[test]
fn no_mutual_wait_in_same_fake_proc() {
    let d = tempfile::tempdir().unwrap();
    put_wrapper(d.path(), OLD_PID, 100); // A（古い）
    put_wrapper(d.path(), NEW_PID, 200); // B（新しい）
    assert_eq!(
        other_wrappers_running(d.path(), OLD_PID),
        Determination::known(false),
        "A は誰も待たない（待つと A↔B の相互待ち）"
    );
    assert_eq!(
        other_wrappers_running(d.path(), NEW_PID),
        Determination::known(true),
        "B は A を待つ"
    );
}

/// sh を stdin で止めた状態で起動し（exec で pid が保たれる）、pid を知った後に fake /proc へ
/// 自分用エントリを書いてから解放する。
fn spawn_gated(
    proc_root: &Path,
    script: &str,
    extra_env: &[(&str, &str)],
    stderr: Stdio,
) -> (Child, std::process::ChildStdin) {
    let launcher = format!(
        "read x; exec '{BIN}' rustc-wrapper sh -c '{}'",
        script.replace('\'', "'\\''")
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &launcher])
        .env("PARALLELGUARD_RUSTC_TOKEN_MODE", "procscan")
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_RUSTC_TOKENS", "4")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(stderr);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut c = cmd.spawn().unwrap();
    let stdin = c.stdin.take().unwrap();
    (c, stdin)
}

fn release(mut stdin: std::process::ChildStdin) {
    stdin.write_all(b"go\n").unwrap();
    stdin.flush().unwrap();
}

fn wait_for(path: &Path, what: &str, limit: Duration) {
    let t = Instant::now();
    while !path.exists() {
        assert!(t.elapsed() < limit, "{what} が {limit:?} 以内に起きない");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn binary_older_runs_first_then_newer_after_older_exits() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    std::fs::create_dir_all(&proc_root).unwrap();
    let log = d.path().join("order.log");
    let a_start = d.path().join("a-started");
    let a_script = format!(
        "echo A-start >> {log}; touch {a}; sleep 1; echo A-end >> {log}",
        log = log.display(),
        a = a_start.display()
    );
    let b_script = format!("echo B-start >> {}", log.display());

    let (mut a, a_in) = spawn_gated(&proc_root, &a_script, &[], Stdio::null());
    let (mut b, b_in) = spawn_gated(&proc_root, &b_script, &[], Stdio::null());
    // fake /proc に両者を登録（A = 古い、B = 新しい）。self pid = 子 pid（exec で保持）。
    put_wrapper(&proc_root, a.id(), 100);
    put_wrapper(&proc_root, b.id(), 200);
    release(b_in);
    // B を先に解放しても、A が終わるまで B は子を起動しない。
    std::thread::sleep(Duration::from_millis(600));
    assert!(
        !log.exists(),
        "A 解放前に B が起動した（古い A を待たない）: {:?}",
        std::fs::read_to_string(&log)
    );
    release(a_in);
    wait_for(&a_start, "A の子の起動", Duration::from_secs(10));
    // A 実行中（sleep 1）、B は待ち続ける。
    std::thread::sleep(Duration::from_millis(400));
    let mid = std::fs::read_to_string(&log).unwrap();
    assert_eq!(mid, "A-start\n", "A 実行中に B が起動した: {mid:?}");
    let a_status = a.wait().unwrap();
    assert!(a_status.success());
    // A は終了したが fake /proc にはまだ A のエントリがある（＝先行が生きている扱い）ので B はまだ待つ。
    std::thread::sleep(Duration::from_millis(600));
    let after_a = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        after_a, "A-start\nA-end\n",
        "先行エントリが残る間は B は起動しない: {after_a:?}"
    );
    remove_proc(&proc_root, a.id());
    let bs = b.wait().unwrap();
    assert!(bs.success());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "A-start\nA-end\nB-start\n",
        "A が先、A 終了後に B"
    );
}

// ---------- 3. stat の解析 ----------

#[test]
fn stat_comm_with_space_and_paren_parses_starttime() {
    let d = tempfile::tempdir().unwrap();
    // 他 wrapper の comm が `a b) c`（空白と ')' を含む）。starttime=900 を正しく取れれば
    // 自分(start=100)より新しい → 待たない。誤って comm 内の ')' で割ると別の値/None になり「古い」扱いで待つ。
    put_cmdline(d.path(), NEW_PID);
    put_stat_raw(d.path(), NEW_PID, &stat_line(NEW_PID, "a b) c", 900));
    put_self(d.path(), OLD_PID, 100);
    assert_eq!(
        other_wrappers_running(d.path(), OLD_PID),
        Determination::known(false),
        "comm に ')' を含んでも starttime=900 を取れる"
    );
    // 自分側の comm が特殊でも同様。
    let d2 = tempfile::tempdir().unwrap();
    put_wrapper(d2.path(), OLD_PID, 100);
    put_cmdline(d2.path(), NEW_PID);
    put_stat_raw(d2.path(), NEW_PID, &stat_line(NEW_PID, "x) y (z", 900));
    assert_eq!(
        other_wrappers_running(d2.path(), NEW_PID),
        Determination::known(true)
    );
    assert_eq!(
        other_wrappers_running(d2.path(), OLD_PID),
        Determination::known(false)
    );
}

#[test]
fn stat_literal_example_from_spec_is_handled() {
    // 仕様の例 `1 (a b) c) S ...`: 最後の ')' の後が field 3 から始まる。
    let d = tempfile::tempdir().unwrap();
    put_cmdline(d.path(), NEW_PID);
    put_stat_raw(
        d.path(),
        NEW_PID,
        "4000002 (a b) c) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 900 0 0\n",
    );
    put_self(d.path(), OLD_PID, 100);
    assert_eq!(
        other_wrappers_running(d.path(), OLD_PID),
        Determination::known(false)
    );
}

#[test]
fn unparsable_other_stat_is_treated_as_older() {
    for (name, content) in [
        (
            "too few fields",
            "4000002 (x) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1\n",
        ),
        (
            "non numeric starttime",
            "4000002 (x) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 abc 0 0\n",
        ),
        ("empty", ""),
        ("no paren", "garbage without paren\n"),
    ] {
        let d = tempfile::tempdir().unwrap();
        put_cmdline(d.path(), NEW_PID);
        put_stat_raw(d.path(), NEW_PID, content);
        // 自分は start=1（極端に古い）でも、解析不能な他 wrapper は「古い」とみなして待つ。
        put_self(d.path(), OLD_PID, 1);
        assert_eq!(
            other_wrappers_running(d.path(), OLD_PID),
            Determination::known(true),
            "{name}: 解析不能は古い扱い（制限側）"
        );
    }
}

#[test]
fn missing_other_stat_is_treated_as_older() {
    let d = tempfile::tempdir().unwrap();
    put_cmdline(d.path(), NEW_PID); // stat なし
    put_self(d.path(), OLD_PID, 1);
    assert_eq!(
        other_wrappers_running(d.path(), OLD_PID),
        Determination::known(true)
    );
}

// ---------- 4. 自分の stat が無い ----------

#[test]
fn missing_self_stat_waits_while_any_other_wrapper_exists() {
    let d = tempfile::tempdir().unwrap();
    // 他 wrapper は極端に新しい（start=u64 大）でも、自分の stat が無ければ自分が最新扱いで待つ。
    put_wrapper(d.path(), OLD_PID, 9_000_000_000);
    assert_eq!(
        other_wrappers_running(d.path(), NEW_PID),
        Determination::known(true)
    );
    // 自分の stat が解析不能でも同じ。
    put_cmdline(d.path(), NEW_PID);
    put_stat_raw(d.path(), NEW_PID, "garbage\n");
    assert_eq!(
        other_wrappers_running(d.path(), NEW_PID),
        Determination::known(true)
    );
}

#[test]
fn missing_self_stat_with_no_other_wrapper_is_known_false() {
    let d = tempfile::tempdir().unwrap();
    let init = d.path().join("1");
    std::fs::create_dir_all(&init).unwrap();
    std::fs::write(init.join("cmdline"), b"/sbin/init\0").unwrap();
    put_cmdline(d.path(), NEW_PID); // 自分だけ（stat なし）
    assert_eq!(
        other_wrappers_running(d.path(), NEW_PID),
        Determination::known(false)
    );
}

// ---------- 5. timeout ----------

fn marker_script(marker: &Path) -> String {
    format!("echo ran > {}", marker.display())
}

#[test]
fn binary_times_out_with_124_and_does_not_start_child() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    put_wrapper(&proc_root, OLD_PID, 1); // 先行 wrapper が居続ける
    let marker = d.path().join("ran");
    let out = Command::new(BIN)
        .args(["rustc-wrapper", "sh", "-c", &marker_script(&marker)])
        .env("PARALLELGUARD_RUSTC_TOKEN_MODE", "procscan")
        .env("PARALLELGUARD_PROC_ROOT", &proc_root)
        .env("PARALLELGUARD_RUSTC_TOKENS", "4")
        .env("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(124), "stderr: {err}");
    assert!(
        err.contains("秒待っても先行 wrapper が終わらない"),
        "stderr: {err}"
    );
    assert!(!marker.exists(), "timeout 時に子を起動してはならない");
}

#[test]
fn binary_times_out_with_124_when_proc_root_missing_and_reports_undetermined() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let marker = d.path().join("ran");
    let out = Command::new(BIN)
        .args(["rustc-wrapper", "sh", "-c", &marker_script(&marker)])
        .env("PARALLELGUARD_RUSTC_TOKEN_MODE", "procscan")
        .env("PARALLELGUARD_PROC_ROOT", d.path().join("no-such-proc"))
        .env("PARALLELGUARD_RUSTC_TOKENS", "4")
        .env("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(124), "stderr: {err}");
    assert!(
        err.contains("秒待っても先行 wrapper が終わらない"),
        "stderr: {err}"
    );
    assert!(
        err.contains("判定不能"),
        "判定不能の理由が出る: stderr: {err}"
    );
    assert!(!marker.exists(), "判定不能のまま子を起動してはならない");
}

// ---------- 6. procscan_timeout_from ----------

#[test]
fn procscan_timeout_from_defaults_and_overrides() {
    let default = Duration::from_secs(600);
    for v in [None, Some("0"), Some("-1"), Some("abc"), Some("")] {
        assert_eq!(procscan_timeout_from(v), default, "{v:?} は既定 600 秒");
    }
    assert_eq!(procscan_timeout_from(Some("5")), Duration::from_secs(5));
    assert_eq!(procscan_timeout_from(Some(" 5 ")), Duration::from_secs(5));
}

// ---------- 7. timeout 前に先行が消えれば子が走る ----------

#[test]
fn binary_runs_child_and_propagates_exit_code_when_predecessor_vanishes_before_timeout() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    put_wrapper(&proc_root, OLD_PID, 1);
    let marker = d.path().join("ran");
    let script = format!("echo ran > {}; exit 5", marker.display());
    let (mut c, go) = spawn_gated(
        &proc_root,
        &script,
        &[("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "30")],
        Stdio::null(),
    );
    release(go);
    std::thread::sleep(Duration::from_millis(700));
    assert!(!marker.exists(), "先行が居る間は起動しない");
    remove_proc(&proc_root, OLD_PID);
    let t = Instant::now();
    let status = loop {
        if let Some(s) = c.try_wait().unwrap() {
            break s;
        }
        if t.elapsed() > Duration::from_secs(10) {
            let _ = c.kill();
            let _ = c.wait();
            panic!("先行が消えても 10 秒以内に進まない");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(5), "子の終了コードをそのまま返す");
    assert!(marker.exists());
}

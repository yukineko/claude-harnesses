//! pg-rustcscan: rustc トークン機構を「lock ファイルなし・/proc 走査が本体」へ再設計する RED テスト
//! （独立テスト作成者が書いた。実装者の自己検証ではない）。
//! ユーザー裁定 2026-12-10「lockはあくまで起動中で、あとはprocessをみればいいはず」
//! 「lockファイルが残りすぎる」「不正終了とかが止まっていて残る」。
//!
//! 固定する仕様:
//! - flock の `slot-N.lock` も abstract socket も使わない。生きている `parallelguard rustc-wrapper`
//!   （自分を含む）を古い順（starttime、同値は pid の小さい方が古い）に並べ、上位 N 本に自分がいれば走る。
//! - 他 wrapper の stat が読めない → その wrapper は自分より古い。自分の stat が読めない → 自分が最新。
//!   root が読めない／wrapper か判定できない pid がある → 判定不能（`Undetermined`）として待つ。
//! - `PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS`（既定 600 秒）は全ての待ちに適用。到達したら rustc を
//!   起動せず exit 124。
//! - 終了した（SIGKILL 含む）プロセスは /proc から消えるので数から外れる。
//!
//! 提案 API: `parallelguard::rustc_token::may_run(proc_root, self_pid, limit) -> Determination<bool>`
//! （現在は署名だけのスタブで常に `Undetermined`）。
//! バイナリは `PARALLELGUARD_PROC_ROOT` を **`PARALLELGUARD_RUSTC_TOKEN_MODE` 無しでも** 尊重する前提
//! （fake /proc でテストするため）。`TOKEN_MODE=procscan` は N=1 の縮退として残すかは実装に任せる。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::rustc_token::{may_run, other_wrappers_running};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// プロセス生成を伴うテストを直列化する。
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");

// ---------- fake /proc ----------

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

fn stat_line(pid: u32, start: u64) -> String {
    format!(
        "{pid} (parallelguard) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"
    )
}

/// wrapper 1 本（cmdline と stat が揃っている）。
fn put_wrapper(root: &Path, pid: u32, start: u64) {
    put_cmdline(root, pid);
    std::fs::write(
        root.join(pid.to_string()).join("stat"),
        stat_line(pid, start),
    )
    .unwrap();
}

/// wrapper だが stat が読めない（stat がディレクトリ＝read 失敗）。
fn put_wrapper_unreadable_stat(root: &Path, pid: u32) {
    put_cmdline(root, pid);
    std::fs::create_dir_all(root.join(pid.to_string()).join("stat")).unwrap();
}

/// wrapper だが stat が解析できない。
fn put_wrapper_garbage_stat(root: &Path, pid: u32) {
    put_cmdline(root, pid);
    std::fs::write(root.join(pid.to_string()).join("stat"), "garbage").unwrap();
}

fn remove_proc(root: &Path, pid: u32) {
    std::fs::remove_dir_all(root.join(pid.to_string())).unwrap();
}

fn fake_proc() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("proc");
    std::fs::create_dir_all(&p).unwrap();
    (d, p)
}

fn run3(root: &Path, a: u32, b: u32, c: u32, limit: u32) -> [Determination<bool>; 3] {
    [
        may_run(root, a, limit),
        may_run(root, b, limit),
        may_run(root, c, limit),
    ]
}

// ---------- lib: 順位 ----------

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_n2_second_oldest_runs_third_waits() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper(&root, 20, 200);
    put_wrapper(&root, 30, 300);
    let r = run3(&root, 10, 20, 30, 2);
    assert_eq!(r[0], Determination::known(true), "最古は走れる: {r:?}");
    assert_eq!(
        r[1],
        Determination::known(true),
        "2 番目は N=2 で走れる: {r:?}"
    );
    assert_eq!(
        r[2],
        Determination::known(false),
        "3 番目は N=2 で待つ: {r:?}"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_order_is_by_starttime_not_pid() {
    let (_d, root) = fake_proc();
    // pid の大小と starttime の大小が逆。
    put_wrapper(&root, 10, 300);
    put_wrapper(&root, 20, 200);
    put_wrapper(&root, 30, 100);
    let r = run3(&root, 30, 20, 10, 2);
    assert_eq!(
        r[0],
        Determination::known(true),
        "starttime 最古(pid30): {r:?}"
    );
    assert_eq!(
        r[1],
        Determination::known(true),
        "starttime 2 番目(pid20): {r:?}"
    );
    assert_eq!(
        r[2],
        Determination::known(false),
        "starttime 最新(pid10): {r:?}"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_equal_starttime_smaller_pid_is_older() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 500);
    put_wrapper(&root, 20, 500);
    put_wrapper(&root, 30, 500);
    let r = run3(&root, 10, 20, 30, 2);
    assert_eq!(r[0], Determination::known(true), "{r:?}");
    assert_eq!(r[1], Determination::known(true), "{r:?}");
    assert_eq!(
        r[2],
        Determination::known(false),
        "同値は pid 最大が最新: {r:?}"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_n1_matches_existing_procscan_order() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper(&root, 20, 200);
    put_wrapper(&root, 30, 300);
    for pid in [10_u32, 20, 30] {
        let old = other_wrappers_running(&root, pid);
        let new = may_run(&root, pid, 1);
        let expect = match old {
            Determination::Known(b) => Determination::known(!b),
            Determination::Undetermined(_) => panic!("既存は Known のはず: {old:?}"),
        };
        assert_eq!(
            new, expect,
            "N=1 は既存 other_wrappers_running と同じ順序 (pid {pid})"
        );
    }
    assert_eq!(may_run(&root, 10, 1), Determination::known(true));
    assert_eq!(may_run(&root, 20, 1), Determination::known(false));
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_self_is_counted_alone_runs_at_n1_and_n2() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    assert_eq!(
        may_run(&root, 10, 1),
        Determination::known(true),
        "自分だけ・N=1"
    );
    assert_eq!(
        may_run(&root, 10, 2),
        Determination::known(true),
        "自分だけ・N=2"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_self_counted_n_boundary() {
    // 自分を含めて数える: wrapper 2 本・N=1 なら新しい方は待ち、N=2 なら両方走る（off-by-one 検出）。
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper(&root, 20, 200);
    assert_eq!(may_run(&root, 10, 1), Determination::known(true));
    assert_eq!(may_run(&root, 20, 1), Determination::known(false));
    assert_eq!(may_run(&root, 20, 2), Determination::known(true));
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_non_wrapper_processes_are_not_counted() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper(&root, 20, 200);
    // wrapper でない pid（古くても数えない）と空 cmdline（カーネルスレッド相当）。
    let d = root.join("5");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("cmdline"), b"/bin/sh\0-c\0true\0").unwrap();
    std::fs::write(d.join("stat"), stat_line(5, 1)).unwrap();
    let k = root.join("6");
    std::fs::create_dir_all(&k).unwrap();
    std::fs::write(k.join("cmdline"), b"").unwrap();
    assert_eq!(may_run(&root, 20, 2), Determination::known(true));
    assert_eq!(may_run(&root, 20, 1), Determination::known(false));
}

// ---------- lib: 判定不能 ----------

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_other_unreadable_stat_is_treated_older() {
    // 読める 2 本 + stat 不明の他 1 本 + 自分(新しい)。N=2: 不明な他は「古い」ので自分は 3 番目以降。
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper_unreadable_stat(&root, 20);
    put_wrapper(&root, 30, 300);
    assert_eq!(
        may_run(&root, 30, 2),
        Determination::known(false),
        "stat 不明の他 wrapper は古い扱い → 自分は 3 番目"
    );
    assert_eq!(
        may_run(&root, 30, 3),
        Determination::known(true),
        "N=3 なら走れる（不明な他が自分を押し下げるだけ）"
    );
    // 比較対照: 解析不能 stat でも同様。
    let (_d2, root2) = fake_proc();
    put_wrapper(&root2, 10, 100);
    put_wrapper_garbage_stat(&root2, 20);
    put_wrapper(&root2, 30, 300);
    assert_eq!(may_run(&root2, 30, 2), Determination::known(false));
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_other_unreadable_stat_would_have_ranked_us_higher_if_readable() {
    // 上の対照: 同じ構成で他の stat が読めて「新しい」なら、自分は 2 番目で走れる。
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper(&root, 20, 900);
    put_wrapper(&root, 30, 300);
    assert_eq!(may_run(&root, 30, 2), Determination::known(true));
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_self_unreadable_stat_is_treated_newest() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100);
    put_wrapper(&root, 20, 200);
    put_wrapper_unreadable_stat(&root, 99); // 自分（cmdline はあるが stat が読めない）
    assert_eq!(
        may_run(&root, 99, 2),
        Determination::known(false),
        "自分の stat 不明 → 最新扱い → 3 番目"
    );
    assert_eq!(
        may_run(&root, 99, 3),
        Determination::known(true),
        "N=3 なら最新でも走れる"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_missing_root_is_undetermined() {
    // 対照: 正常な root では Known になる（常に Undetermined を返す実装を通さない）。
    let (_g, ok) = fake_proc();
    put_wrapper(&ok, 10, 100);
    assert_eq!(may_run(&ok, 10, 2), Determination::known(true));
    let d = tempfile::tempdir().unwrap();
    let r = may_run(&d.path().join("no-such-proc"), 10, 2);
    assert!(
        matches!(r, Determination::Undetermined(_)),
        "root が読めない＝判定不能（Known(true) は fail-open）: {r:?}"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn lib_unreadable_cmdline_pid_is_undetermined_even_when_we_look_first() {
    let (_d, root) = fake_proc();
    put_wrapper(&root, 10, 100); // 自分は最古
                                 // 対照: 読めない pid が無ければ Known(true)（常に Undetermined を返す実装を通さない）。
    assert_eq!(may_run(&root, 10, 2), Determination::known(true));
    std::fs::create_dir_all(root.join("12")).unwrap(); // cmdline が読めない（wrapper か判定できない）pid
    let r = may_run(&root, 10, 2);
    assert!(
        matches!(r, Determination::Undetermined(_)),
        "wrapper か判定できない pid がある → 判定不能（Known(true) は fail-open）: {r:?}"
    );
}

// ---------- バイナリ ----------

/// wrapper を stdin で止めた状態で起動（sh が exec するので self pid = 子 pid が保たれる）。
/// `extra_env` を足して `rustc-wrapper sh -c <script>` を走らせる。
fn spawn_gated(
    proc_root: Option<&Path>,
    tokens: &str,
    script: &str,
    extra_env: &[(&str, &str)],
    token_dir: &Path,
) -> (Child, std::process::ChildStdin) {
    let launcher = format!(
        "read x; exec '{BIN}' rustc-wrapper sh -c '{}'",
        script.replace('\'', "'\\''")
    );
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &launcher])
        .env_remove("PARALLELGUARD_RUSTC_TOKEN_MODE")
        .env("PARALLELGUARD_RUSTC_TOKENS", tokens)
        .env("PARALLELGUARD_RUSTC_TOKEN_DIR", token_dir)
        .env("PARALLELGUARD_STATE_DIR", token_dir.join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(r) = proc_root {
        cmd.env("PARALLELGUARD_PROC_ROOT", r);
    } else {
        cmd.env_remove("PARALLELGUARD_PROC_ROOT");
    }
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

fn reap(mut c: Child) {
    let _ = c.kill();
    let _ = c.wait();
}

fn wait_exit(c: &mut Child, limit: Duration) -> std::process::ExitStatus {
    let t = Instant::now();
    loop {
        if let Some(s) = c.try_wait().unwrap() {
            return s;
        }
        if t.elapsed() > limit {
            let _ = c.kill();
            let _ = c.wait();
            panic!("{limit:?} 以内に終了しない");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 子のスクリプト: 開始を印し、`hold` ファイルが現れるまで居座る。
fn hold_script(started: &Path, hold: &Path) -> String {
    format!(
        "touch {s}; while [ ! -e {h} ]; do sleep 0.05; done",
        s = started.display(),
        h = hold.display()
    )
}

/// 実行後にトークン置き場・state に lock 系ファイルが 1 つも無い。
fn assert_no_lock_files(dir: &Path) {
    fn walk(p: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    let bad: Vec<_> = files
        .iter()
        .filter(|f| {
            let n = f.file_name().unwrap().to_string_lossy();
            n.starts_with("slot-") || n.ends_with(".lock")
        })
        .collect();
    assert!(
        bad.is_empty(),
        "lock ファイルが作られている（procscan が本体のはず）: {bad:?}"
    );
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn binary_n2_two_oldest_run_third_waits_until_one_exits_and_no_lock_files() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    std::fs::create_dir_all(&proc_root).unwrap();
    let tok = d.path().join("tokens");
    let (a_s, b_s, c_s) = (
        d.path().join("a-s"),
        d.path().join("b-s"),
        d.path().join("c-s"),
    );
    let (a_h, b_h, c_h) = (
        d.path().join("a-h"),
        d.path().join("b-h"),
        d.path().join("c-h"),
    );
    let env: [(&str, &str); 1] = [("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "60")];
    let (mut a, a_in) = spawn_gated(Some(&proc_root), "2", &hold_script(&a_s, &a_h), &env, &tok);
    let (mut b, b_in) = spawn_gated(Some(&proc_root), "2", &hold_script(&b_s, &b_h), &env, &tok);
    let (mut c, c_in) = spawn_gated(Some(&proc_root), "2", &hold_script(&c_s, &c_h), &env, &tok);
    put_wrapper(&proc_root, a.id(), 100);
    put_wrapper(&proc_root, b.id(), 200);
    put_wrapper(&proc_root, c.id(), 300);
    release(c_in); // 新しい C を先に解放しても、古い 2 本が居る間は走らない
    release(a_in);
    release(b_in);
    wait_for(&a_s, "A の起動", Duration::from_secs(10));
    wait_for(&b_s, "B の起動", Duration::from_secs(10));
    std::thread::sleep(Duration::from_millis(800));
    assert!(!c_s.exists(), "N=2 で 3 番目の C が起動した");
    // 実行中に lock ファイルが無いこと（置き場も state も）。
    assert_no_lock_files(d.path());
    // A が終わる（/proc から消える）と C が走る。
    std::fs::write(&a_h, b"").unwrap();
    assert_eq!(wait_exit(&mut a, Duration::from_secs(10)).code(), Some(0));
    remove_proc(&proc_root, a.id());
    wait_for(&c_s, "A 終了後の C の起動", Duration::from_secs(10));
    std::fs::write(&b_h, b"").unwrap();
    std::fs::write(&c_h, b"").unwrap();
    assert_eq!(wait_exit(&mut b, Duration::from_secs(10)).code(), Some(0));
    assert_eq!(wait_exit(&mut c, Duration::from_secs(10)).code(), Some(0));
    assert_no_lock_files(d.path());
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn binary_leaves_no_lock_file_even_for_a_single_run() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    std::fs::create_dir_all(&proc_root).unwrap();
    let tok = d.path().join("tokens");
    let (mut a, a_in) = spawn_gated(Some(&proc_root), "2", "exit 3", &[], &tok);
    put_wrapper(&proc_root, a.id(), 100);
    release(a_in);
    assert_eq!(wait_exit(&mut a, Duration::from_secs(10)).code(), Some(3));
    assert_no_lock_files(d.path());
    assert_no_lock_files(&tok);
}

/// SIGKILL で不正終了させた先行 wrapper は **実 /proc** から消える。待っていた wrapper が走り出す。
/// 実 /proc を走査するので、並行して別の `parallelguard rustc-wrapper` が居ると順位が狂いうる
/// （その場合は RED/GREEN が揺れる。他の build を止めて実行すること）。
#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn binary_sigkill_of_older_wrapper_releases_waiting_one_on_real_proc() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let tok = d.path().join("tokens");
    let (a_s, b_s) = (d.path().join("a-s"), d.path().join("b-s"));
    let a_h = d.path().join("a-h");
    let env: [(&str, &str); 1] = [("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "60")];
    let (mut a, a_in) = spawn_gated(None, "1", &hold_script(&a_s, &a_h), &env, &tok);
    release(a_in);
    wait_for(&a_s, "A の起動", Duration::from_secs(10));
    std::thread::sleep(Duration::from_millis(300)); // starttime(1/100s) を確実に離す
    let (mut b, b_in) = spawn_gated(None, "1", &format!("touch {}", b_s.display()), &env, &tok);
    release(b_in);
    std::thread::sleep(Duration::from_millis(1000));
    assert!(!b_s.exists(), "N=1 で先行 A が生きている間に B が起動した");
    // A の wrapper を SIGKILL（正常終了処理は走らない）。
    a.kill().unwrap();
    let _ = a.wait();
    wait_for(&b_s, "A の SIGKILL 後の B の起動", Duration::from_secs(10));
    assert_eq!(wait_exit(&mut b, Duration::from_secs(10)).code(), Some(0));
    assert_no_lock_files(d.path());
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn binary_timeout_exits_124_without_starting_child_and_no_lock_files() {
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let proc_root = d.path().join("proc");
    std::fs::create_dir_all(&proc_root).unwrap();
    let tok = d.path().join("tokens");
    let ran = d.path().join("ran");
    // 先行 2 本が居座る N=2 で、3 本目が timeout 1 秒。
    put_wrapper(&proc_root, 4_000_001, 100);
    put_wrapper(&proc_root, 4_000_002, 200);
    let env: [(&str, &str); 1] = [("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "1")];
    let (mut c, c_in) = spawn_gated(
        Some(&proc_root),
        "2",
        &format!("touch {}", ran.display()),
        &env,
        &tok,
    );
    put_wrapper(&proc_root, c.id(), 300);
    release(c_in);
    let t = Instant::now();
    let st = wait_exit(&mut c, Duration::from_secs(15));
    assert_eq!(st.code(), Some(124), "timeout は exit 124");
    assert!(
        t.elapsed() >= Duration::from_millis(900),
        "1 秒待たずに諦めた"
    );
    assert!(!ran.exists(), "timeout したのに rustc を起動した");
    assert_no_lock_files(d.path());
}

#[test]
#[ignore = "RED(pg-rustcscan): 実装待ち"]
fn binary_timeout_applies_when_proc_is_unscannable_in_default_mode() {
    // N=2 の既定モード（TOKEN_MODE 無し）でも、/proc が走査できない待ちに timeout が掛かる。
    let _serial = serial();
    let d = tempfile::tempdir().unwrap();
    let tok = d.path().join("tokens");
    let ran = d.path().join("ran");
    let env: [(&str, &str); 1] = [("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "1")];
    let missing = d.path().join("no-such-proc");
    let (mut c, c_in) = spawn_gated(
        Some(&missing),
        "2",
        &format!("touch {}", ran.display()),
        &env,
        &tok,
    );
    release(c_in);
    let st = wait_exit(&mut c, Duration::from_secs(15));
    assert_eq!(st.code(), Some(124), "判定不能の待ちにも timeout");
    assert!(!ran.exists(), "判定不能なのに rustc を起動した");
    reap(c);
}

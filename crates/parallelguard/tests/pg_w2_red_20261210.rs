//! pg-w2: rustc を build 用 cgroup scope に入れ、cargo に登録する RED テスト
//! （独立テスト作成者が書いた。実装者の自己検証ではない）。2026-12-10 ユーザー裁定に基づく。
//!
//! 固定する仕様（提案する env / サブコマンド）:
//! - `parallelguard rustc-wrapper <rustc> <args...>` は順番が来たら
//!   `systemd-run --user --scope --quiet --slice=parallelguard-build.slice -p MemoryHigh=<bytes> -- <rustc> <args...>`
//!   で起動する。`<bytes>` = `cgroup::memory_high_bytes(MemTotal)`、MemTotal は
//!   `$PARALLELGUARD_PROC_ROOT/meminfo`（既定 /proc/meminfo）から読む。終了コードは透過。
//! - `PARALLELGUARD_SYSTEMD_RUN` = systemd-run 実体のパス。`off` なら scope を使わず直接起動。
//! - systemd-run が見つからない・起動できない（exec 失敗）ときは、制限なし並列にせず
//!   limit=1 の縮退で scope なしに走らせ、stderr に「systemd-run」と「縮退」を含む理由を出す。
//!   （「scope を作れなかった」失敗と「rustc 自身の失敗」の区別方法は実装に委ねる。ここでは
//!   exec 失敗＝ENOENT/EACCES のみ固定する。）
//! - SessionStart の `boundary` は shim を書き直す。置き場所は `$PARALLELGUARD_SHIM_DIR/rustc-wrapper`
//!   （既定 `$HOME/.parallelguard/bin`）。中身は `exec '<CLAUDE_PLUGIN_ROOT>/bin/parallelguard'
//!   rustc-wrapper "$@"` の sh、mode 755、tmp→rename。書込失敗でも exit 0、events に記録。
//! - `parallelguard cargo-setup` は `$CARGO_HOME/config.toml`（既定 ~/.cargo）の `[build]
//!   rustc-wrapper` に shim の絶対パスを書く。他内容は保持。別 wrapper・壊れた TOML は非0で不変。冪等。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const IGNORE: &str = "RED(pg-w2): 実装待ち";

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 失敗時も子を必ず kill する。
struct Guard(Option<Child>);
impl Guard {
    fn child(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

// ---------- fake /proc ----------

const MEM_TOTAL_KIB: u64 = 16_000_000;

fn fake_proc(d: &Path) -> PathBuf {
    let p = d.join("proc");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(
        p.join("meminfo"),
        format!("MemTotal:       {MEM_TOTAL_KIB} kB\nMemFree:         1000000 kB\nMemAvailable:    8000000 kB\n"),
    )
    .unwrap();
    p
}

fn put_wrapper(root: &Path, pid: u32, start: u64) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    let mut bytes = Vec::new();
    for a in ["/usr/bin/parallelguard", "rustc-wrapper", "rustc"] {
        bytes.extend_from_slice(a.as_bytes());
        bytes.push(0);
    }
    std::fs::write(d.join("cmdline"), bytes).unwrap();
    std::fs::write(
        d.join("stat"),
        format!("{pid} (parallelguard) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"),
    )
    .unwrap();
}

// ---------- fake systemd-run ----------

/// argv を 1 行 1 引数で `$PG_TEST_REC` に記録し、`--` の後ろを exec する偽 systemd-run。
fn fake_systemd_run(dir: &Path) -> PathBuf {
    let p = dir.join("fake-systemd-run");
    std::fs::write(
        p.clone(),
        "#!/bin/sh\n: > \"$PG_TEST_REC\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"$PG_TEST_REC\"; done\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// `read x; exec <exec_cmd>`: wrapper を stdin で止めて起動する（exec なので pid = c.id()）。
fn spawn_gated(
    exec_cmd: &str,
    proc_root: &Path,
    extra_env: &[(&str, &str)],
) -> (Guard, std::process::ChildStdin) {
    let mut cmd = Command::new("sh");
    cmd.args(["-c", &format!("read x; exec {exec_cmd}")])
        .env_remove("PARALLELGUARD_RUSTC_TOKEN_MODE")
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_RUSTC_TOKENS", "4")
        .env(
            "PARALLELGUARD_RUSTC_TOKEN_DIR",
            proc_root.parent().unwrap().join("tokens"),
        )
        .env(
            "PARALLELGUARD_STATE_DIR",
            proc_root.parent().unwrap().join("state"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut c = cmd.spawn().unwrap();
    let stdin = c.stdin.take().unwrap();
    (Guard(Some(c)), stdin)
}

fn release(mut stdin: std::process::ChildStdin) {
    stdin.write_all(b"go\n").unwrap();
    stdin.flush().unwrap();
}

fn wait_exit(g: &mut Guard, limit: Duration) -> std::process::ExitStatus {
    let t = Instant::now();
    loop {
        if let Some(s) = g.child().try_wait().unwrap() {
            return s;
        }
        assert!(t.elapsed() < limit, "{limit:?} 以内に終了しない");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn stderr_of(g: &mut Guard) -> String {
    use std::io::Read;
    let mut s = String::new();
    if let Some(mut e) = g.child().stderr.take() {
        let _ = e.read_to_string(&mut s);
    }
    s
}

fn lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

// ---------- scope の引数 ----------

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn scope_argv_has_user_scope_slice_memoryhigh_and_passes_rustc_args_and_exit_code() {
    let _s = serial();
    let _ = IGNORE;
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sd = fake_systemd_run(d.path());
    let rec = d.path().join("rec");
    let (mut g, stdin) = spawn_gated(
        &format!("'{BIN}' rustc-wrapper sh -c 'exit 5'"),
        &root,
        &[
            ("PARALLELGUARD_SYSTEMD_RUN", sd.to_str().unwrap()),
            ("PG_TEST_REC", rec.to_str().unwrap()),
        ],
    );
    put_wrapper(&root, g.child().id(), 100);
    release(stdin);
    let st = wait_exit(&mut g, Duration::from_secs(15));
    assert_eq!(st.code(), Some(5), "子の終了コードが透過する");
    assert!(
        rec.exists(),
        "偽 systemd-run が呼ばれていない（scope を使っていない）"
    );
    let argv = lines(&rec);
    for want in ["--user", "--scope", "--slice=parallelguard-build.slice"] {
        assert!(argv.iter().any(|a| a == want), "{want} が無い: {argv:?}");
    }
    let high = MEM_TOTAL_KIB * 1024 * 3 / 4;
    let want_p = format!("MemoryHigh={high}");
    let i = argv.iter().position(|a| a == "-p").expect("-p が無い");
    assert_eq!(argv.get(i + 1), Some(&want_p), "-p の値: {argv:?}");
    let dd = argv.iter().position(|a| a == "--").expect("-- が無い");
    assert!(i < dd, "-p は -- より前: {argv:?}");
    assert_eq!(
        &argv[dd + 1..],
        ["sh", "-c", "exit 5"],
        "-- の後ろは rustc と引数そのまま: {argv:?}"
    );
}

// ---------- off ----------

#[test]
#[ignore = "RED(pg-w2): 実装待ち（現状でも通る回帰ガード。off を理由に縮退や拒否をしないことを固定）"]
fn systemd_run_off_runs_directly_without_scope_and_without_degrading() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sd = fake_systemd_run(d.path());
    let rec = d.path().join("rec");
    let ran = d.path().join("ran");
    // 古い wrapper が 1 本いても、limit=4 なら即走れる（off は縮退ではない）。
    put_wrapper(&root, 4_000_001, 1);
    let (mut g, stdin) = spawn_gated(
        &format!(
            "'{BIN}' rustc-wrapper sh -c 'touch {}; exit 3'",
            ran.display()
        ),
        &root,
        &[
            ("PARALLELGUARD_SYSTEMD_RUN", "off"),
            ("PG_TEST_REC", rec.to_str().unwrap()),
            // off でも PATH 上の systemd-run を使ってはならない
            (
                "PATH",
                &format!("{}:{}", d.path().display(), std::env::var("PATH").unwrap()),
            ),
        ],
    );
    std::fs::rename(&sd, d.path().join("systemd-run")).unwrap();
    put_wrapper(&root, g.child().id(), 999_999);
    release(stdin);
    let st = wait_exit(&mut g, Duration::from_secs(15));
    assert_eq!(st.code(), Some(3));
    assert!(ran.exists(), "rustc が走っていない");
    assert!(!rec.exists(), "off なのに systemd-run を使った");
    let err = stderr_of(&mut g);
    assert!(!err.contains("縮退"), "off は縮退ではない: {err}");
}

// ---------- 縮退 ----------

fn degrade_case(sysrun: &str, remove_old: bool) {
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let ran = d.path().join("ran");
    // 古い wrapper が 1 本。limit=4 のままなら即走れるが、縮退 limit=1 なら待つ。
    put_wrapper(&root, 4_000_001, 1);
    let (mut g, stdin) = spawn_gated(
        &format!(
            "'{BIN}' rustc-wrapper sh -c 'touch {}; exit 7'",
            ran.display()
        ),
        &root,
        &[("PARALLELGUARD_SYSTEMD_RUN", sysrun)],
    );
    put_wrapper(&root, g.child().id(), 999_999);
    release(stdin);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        g.child().try_wait().unwrap().is_none(),
        "縮退(limit=1)なのに先行 wrapper を待たず終了した"
    );
    assert!(
        !ran.exists(),
        "縮退(limit=1)なのに先行 wrapper がいる間に rustc を起動した"
    );
    if remove_old {
        std::fs::remove_dir_all(root.join("4000001")).unwrap();
    }
    let st = wait_exit(&mut g, Duration::from_secs(20));
    assert_eq!(
        st.code(),
        Some(7),
        "先行が消えたら scope なしで走り、終了コード透過"
    );
    assert!(ran.exists());
    let err = stderr_of(&mut g);
    assert!(
        err.contains("systemd-run") && err.contains("縮退"),
        "縮退理由（systemd-run と 縮退 を含む 1 行）が stderr に無い: {err:?}"
    );
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn missing_systemd_run_degrades_to_limit_1_and_waits_for_older_wrapper() {
    let _s = serial();
    degrade_case("/nonexistent/systemd-run", true);
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn non_executable_systemd_run_degrades_to_limit_1() {
    let _s = serial();
    // 実在するが実行できない（exec が EACCES）。
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("not-exec");
    std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    degrade_case(p.to_str().unwrap(), true);
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn missing_systemd_run_with_no_other_wrapper_runs_immediately_and_reports_reason() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let ran = d.path().join("ran");
    let (mut g, stdin) = spawn_gated(
        &format!(
            "'{BIN}' rustc-wrapper sh -c 'touch {}; exit 9'",
            ran.display()
        ),
        &root,
        &[("PARALLELGUARD_SYSTEMD_RUN", "/nonexistent/systemd-run")],
    );
    put_wrapper(&root, g.child().id(), 100);
    release(stdin);
    let st = wait_exit(&mut g, Duration::from_secs(15));
    assert_eq!(
        st.code(),
        Some(9),
        "scope 失敗で rustc の終了コードを潰さない"
    );
    assert!(ran.exists());
    let err = stderr_of(&mut g);
    assert!(
        err.contains("systemd-run") && err.contains("縮退"),
        "縮退理由が無い: {err:?}"
    );
}

// ---------- shim ----------

struct Env {
    _d: tempfile::TempDir,
    state: PathBuf,
    shim_dir: PathBuf,
}
fn env() -> Env {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    let shim_dir = d.path().join("shimbin");
    Env {
        _d: d,
        state,
        shim_dir,
    }
}

fn boundary(e: &Env, event: &str, plugin_root: &Path) -> std::process::Output {
    let mut c = Command::new(BIN)
        .arg("boundary")
        .env("PARALLELGUARD_STATE_DIR", &e.state)
        .env("PARALLELGUARD_SHIM_DIR", &e.shim_dir)
        .env("CLAUDE_PLUGIN_ROOT", plugin_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let payload = format!(
        r#"{{"hook_event_name":"{event}","session_id":"s1","transcript_path":"/nonexistent/s1.jsonl"}}"#
    );
    c.stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    c.wait_with_output().unwrap()
}

fn shim_path(e: &Env) -> PathBuf {
    e.shim_dir.join("rustc-wrapper")
}

fn plugin_root(base: &Path, name: &str) -> PathBuf {
    let r = base.join(name);
    std::fs::create_dir_all(r.join("bin")).unwrap();
    let l = r.join("bin/parallelguard");
    std::fs::write(&l, format!("#!/bin/sh\nexec '{BIN}' \"$@\"\n")).unwrap();
    std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o755)).unwrap();
    r
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn session_start_writes_executable_shim_that_execs_launcher() {
    let _s = serial();
    let e = env();
    let pr = plugin_root(e._d.path(), "plug1");
    let out = boundary(&e, "SessionStart", &pr);
    assert_eq!(out.status.code(), Some(0));
    let shim = shim_path(&e);
    assert!(shim.exists(), "shim が生成されていない: {shim:?}");
    let mode = std::fs::metadata(&shim).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o755, "shim の mode");
    let body = std::fs::read_to_string(&shim).unwrap();
    let want = format!(
        "exec '{}/bin/parallelguard' rustc-wrapper \"$@\"",
        pr.display()
    );
    assert!(body.starts_with("#!/bin/sh"), "sh スクリプト: {body}");
    assert!(
        body.contains(&want),
        "launcher の絶対パスを exec する行が無い: {body}"
    );
    let names: Vec<_> = std::fs::read_dir(&e.shim_dir)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["rustc-wrapper"],
        "tmp ファイルが残っていない（rename 済み）"
    );
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn shim_runs_as_rustc_wrapper_and_passes_exit_code() {
    let _s = serial();
    let e = env();
    let pr = plugin_root(e._d.path(), "plug1");
    assert_eq!(boundary(&e, "SessionStart", &pr).status.code(), Some(0));
    let root = fake_proc(e._d.path());
    let (mut g, stdin) = spawn_gated(
        &format!("'{}' sh -c 'exit 5'", shim_path(&e).display()),
        &root,
        &[("PARALLELGUARD_SYSTEMD_RUN", "off")],
    );
    put_wrapper(&root, g.child().id(), 100);
    release(stdin);
    let st = wait_exit(&mut g, Duration::from_secs(15));
    assert_eq!(
        st.code(),
        Some(5),
        "shim 経由でも rustc の終了コードが透過する"
    );
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn second_session_start_with_new_launcher_path_rewrites_shim() {
    let _s = serial();
    let e = env();
    let p1 = plugin_root(e._d.path(), "plug-v1");
    let p2 = plugin_root(e._d.path(), "plug-v2");
    assert_eq!(boundary(&e, "SessionStart", &p1).status.code(), Some(0));
    assert!(std::fs::read_to_string(shim_path(&e))
        .unwrap()
        .contains("plug-v1"));
    assert_eq!(boundary(&e, "SessionStart", &p2).status.code(), Some(0));
    let body = std::fs::read_to_string(shim_path(&e)).unwrap();
    assert!(
        body.contains("plug-v2") && !body.contains("plug-v1"),
        "shim が更新されていない: {body}"
    );
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち（現状でも通る回帰ガード。SessionStart 以外では書かない）"]
fn non_session_start_events_do_not_write_shim() {
    let _s = serial();
    let e = env();
    let pr = plugin_root(e._d.path(), "plug1");
    for ev in ["UserPromptSubmit", "Stop"] {
        assert_eq!(boundary(&e, ev, &pr).status.code(), Some(0));
        assert!(!shim_path(&e).exists(), "{ev} で shim を書いた");
    }
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn shim_write_failure_does_not_block_session_start_but_is_logged() {
    let _s = serial();
    let e = env();
    let pr = plugin_root(e._d.path(), "plug1");
    // shim_dir の親を通常ファイルにして mkdir/rename を確実に失敗させる。
    let blocker = e._d.path().join("blocker");
    std::fs::write(&blocker, "x").unwrap();
    let bad = Env {
        _d: tempfile::tempdir().unwrap(),
        state: e.state.clone(),
        shim_dir: blocker.join("bin"),
    };
    let out = boundary(&bad, "SessionStart", &pr);
    assert_eq!(out.status.code(), Some(0), "観測 hook なのでブロックしない");
    let log = std::fs::read_to_string(e.state.join("events.jsonl")).unwrap_or_default();
    assert!(
        log.contains("shim"),
        "events に shim 書込失敗が記録されていない: {log:?}"
    );
}

// ---------- cargo-setup ----------

fn cargo_setup(e: &Env, cargo_home: &Path) -> std::process::Output {
    Command::new(BIN)
        .arg("cargo-setup")
        .env("CARGO_HOME", cargo_home)
        .env("PARALLELGUARD_SHIM_DIR", &e.shim_dir)
        .env("PARALLELGUARD_STATE_DIR", &e.state)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn setup_env() -> (Env, PathBuf, PathBuf, String) {
    let e = env();
    std::fs::create_dir_all(&e.shim_dir).unwrap();
    // 実装が shim の存在を要求しても本テストが誤って落ちないよう、置いておく。
    std::fs::write(shim_path(&e), "#!/bin/sh\n").unwrap();
    let ch = e._d.path().join("cargohome");
    std::fs::create_dir_all(&ch).unwrap();
    let cfg = ch.join("config.toml");
    let line = format!("rustc-wrapper = \"{}\"", shim_path(&e).display());
    (e, ch, cfg, line)
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn cargo_setup_creates_missing_config() {
    let _s = serial();
    let (e, ch, cfg, line) = setup_env();
    let out = cargo_setup(&e, &ch);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let t = std::fs::read_to_string(&cfg).unwrap();
    assert!(t.contains("[build]") && t.contains(&line), "{t}");
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn cargo_setup_preserves_other_content() {
    let _s = serial();
    let (e, ch, cfg, line) = setup_env();
    std::fs::write(
        &cfg,
        "[net]\nretry = 5\n\n[build]\njobs = 3\n\n[alias]\nb = \"build\"\n",
    )
    .unwrap();
    let out = cargo_setup(&e, &ch);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let t = std::fs::read_to_string(&cfg).unwrap();
    for keep in ["[net]", "retry = 5", "jobs = 3", "[alias]", "b = \"build\""] {
        assert!(t.contains(keep), "{keep} が失われた: {t}");
    }
    assert!(t.contains(&line), "{t}");
    assert_eq!(t.matches("[build]").count(), 1, "[build] が重複: {t}");
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn cargo_setup_is_idempotent() {
    let _s = serial();
    let (e, ch, cfg, line) = setup_env();
    assert_eq!(cargo_setup(&e, &ch).status.code(), Some(0));
    let first = std::fs::read(&cfg).unwrap();
    assert!(
        String::from_utf8_lossy(&first).contains(&line),
        "1 回目で書かれていない"
    );
    let out = cargo_setup(&e, &ch);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        std::fs::read(&cfg).unwrap(),
        first,
        "2 回目でファイルが変わった"
    );
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn cargo_setup_refuses_foreign_rustc_wrapper() {
    let _s = serial();
    let (e, ch, cfg, _line) = setup_env();
    let orig = "[build]\nrustc-wrapper = \"sccache\"\njobs = 2\n";
    std::fs::write(&cfg, orig).unwrap();
    let out = cargo_setup(&e, &ch);
    assert_ne!(out.status.code(), Some(0), "別 wrapper があるのに成功した");
    assert!(
        out.status.code().is_some(),
        "シグナル死ではなく非 0 で終了する"
    );
    assert_eq!(
        std::fs::read_to_string(&cfg).unwrap(),
        orig,
        "ファイルが変わった"
    );
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        msg.contains("sccache"),
        "理由（既存 wrapper 名）が出ていない: {msg:?}"
    );
}

#[test]
#[ignore = "RED(pg-w2): 実装待ち"]
fn cargo_setup_refuses_broken_toml() {
    let _s = serial();
    let (e, ch, cfg, _line) = setup_env();
    let orig = "[build\nrustc-wrapper = = \n";
    std::fs::write(&cfg, orig).unwrap();
    let out = cargo_setup(&e, &ch);
    assert_ne!(out.status.code(), Some(0), "壊れた TOML なのに成功した");
    assert!(out.status.code().is_some());
    assert_eq!(
        std::fs::read_to_string(&cfg).unwrap(),
        orig,
        "ファイルが変わった"
    );
    // 未実装サブコマンドの usage 非0 と区別するため、理由が出ていること。
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        msg.contains("config.toml") || msg.contains("TOML") || msg.contains("toml"),
        "理由が出ていない: {msg:?}"
    );
}

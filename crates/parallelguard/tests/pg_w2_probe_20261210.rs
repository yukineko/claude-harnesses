//! pg-w2 追加テスト: systemd-run probe とそのキャッシュ・縮退、shim のクォート、cargo-setup の拒否。
//! （実装者とは別の独立テスト作成者が書いた。2026-12-10）
//!
//! 固定する仕様:
//! - rustc 起動前に `<systemd-run> --user --scope --quiet -- true` で probe する。成功は state dir に
//!   `ok <epoch秒> <systemd-run パス>` で 60 秒（パスごと）キャッシュ。期限切れ・壊れ・未来時刻・別パスは
//!   probe し直す。probe 失敗（非0 / ENOENT / EACCES）は縮退（limit=1・scope なし・stderr に
//!   「systemd-run」「縮退」）で、失敗はキャッシュしない。probe 成功後の本起動の非0 は rustc の終了コード
//!   としてそのまま返し、縮退しない。
//! - `PARALLELGUARD_SYSTEMD_RUN=off` は probe もキャッシュもしない。
//! - MemTotal が無い・0・解析不能は縮退。meminfo ファイル自体が無いときだけ実機 /proc/meminfo を使う。
//! - shim: `'` を含む CLAUDE_PLUGIN_ROOT でも正しい launcher を exec。相対・空・未設定は書かず
//!   events に「shim」を記録。
//! - cargo-setup: `[build]` が非テーブル / `rustc-wrapper` が非文字列は拒否。dotted key も同判定。
//!   CARGO_HOME も HOME も無ければ非0。コメント・書式を保持。書込失敗で tmp を残さない。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const MEM_TOTAL_KIB: u64 = 16_000_000;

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

// ---------- fake /proc, fake systemd-run ----------

fn fake_proc_with(d: &Path, meminfo: Option<&str>) -> PathBuf {
    let p = d.join("proc");
    std::fs::create_dir_all(&p).unwrap();
    if let Some(m) = meminfo {
        std::fs::write(p.join("meminfo"), m).unwrap();
    }
    p
}

fn fake_proc(d: &Path) -> PathBuf {
    fake_proc_with(
        d,
        Some(&format!(
            "MemTotal:       {MEM_TOTAL_KIB} kB\nMemFree:         1000000 kB\nMemAvailable:    8000000 kB\n"
        )),
    )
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

/// 呼ばれるたびに argv を 1 行で `$PG_TEST_REC` へ追記する偽 systemd-run。
/// `$PG_TEST_PROBE_FAIL=1` のとき probe（`-- true`）だけ終了コード 1 で失敗する。
/// それ以外は `--` の後ろを exec する。
fn fake_systemd_run(dir: &Path) -> PathBuf {
    let p = dir.join("fake-systemd-run");
    std::fs::write(
        &p,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$PG_TEST_REC\"\n\
         case \"$*\" in\n*'-- true') [ \"$PG_TEST_PROBE_FAIL\" = 1 ] && { echo probe-fail >&2; exit 1; };; esac\n\
         while [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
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

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

struct Run {
    code: Option<i32>,
    stderr: String,
}

/// rustc の代わりに `sh -c <script>` を wrapper 経由で 1 回走らせる。state dir は `d/state` 固定
/// （複数回呼べば同じキャッシュを共有する）。終わったら fake /proc の自 pid を消す。
fn run_wrapper(d: &Path, root: &Path, sr: &str, script: &str, extra: &[(&str, &str)]) -> Run {
    use std::io::Read;
    let mut cmd = Command::new("sh");
    cmd.args([
        "-c",
        &format!("read x; exec '{BIN}' rustc-wrapper sh -c '{script}'"),
    ])
    .env_remove("PARALLELGUARD_RUSTC_TOKEN_MODE")
    .env("PARALLELGUARD_PROC_ROOT", root)
    .env("PARALLELGUARD_RUSTC_TOKENS", "4")
    .env("PARALLELGUARD_RUSTC_TOKEN_DIR", d.join("tokens"))
    .env("PARALLELGUARD_STATE_DIR", d.join("state"))
    .env("PARALLELGUARD_SYSTEMD_RUN", sr)
    .env("PG_TEST_REC", d.join("rec"))
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let mut c = cmd.spawn().unwrap();
    let stdin = c.stdin.take().unwrap();
    let mut g = Guard(Some(c));
    let pid = g.child().id();
    put_wrapper(root, pid, 100);
    release(stdin);
    let st = wait_exit(&mut g, Duration::from_secs(30));
    let mut stderr = String::new();
    if let Some(mut e) = g.child().stderr.take() {
        let _ = e.read_to_string(&mut stderr);
    }
    let _ = std::fs::remove_dir_all(root.join(pid.to_string()));
    Run {
        code: st.code(),
        stderr,
    }
}

fn recorded(d: &Path) -> Vec<String> {
    std::fs::read_to_string(d.join("rec"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}
fn probes(d: &Path) -> usize {
    recorded(d)
        .iter()
        .filter(|l| l.ends_with("-- true"))
        .count()
}
fn launches(d: &Path) -> usize {
    recorded(d)
        .iter()
        .filter(|l| !l.ends_with("-- true"))
        .count()
}
fn cache_path(d: &Path) -> PathBuf {
    d.join("state").join("systemd-run-probe")
}
/// The bus environment every cache test pins explicitly (the wrapper would otherwise
/// inherit the test process's own, making the expected cache key host-dependent).
const BUS_ENV: [(&str, &str); 2] = [
    ("XDG_RUNTIME_DIR", "/run/user/4242"),
    ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/4242/bus"),
];
/// The cache key the wrapper computes for `sr` under [`BUS_ENV`]:
/// `<systemd-run path>\t<XDG_RUNTIME_DIR>\t<DBUS_SESSION_BUS_ADDRESS>`.
fn bus_key(sr: &str) -> String {
    format!("{sr}\t{}\t{}", BUS_ENV[0].1, BUS_ENV[1].1)
}
fn write_cache(d: &Path, content: &str) {
    std::fs::create_dir_all(d.join("state")).unwrap();
    std::fs::write(cache_path(d), content).unwrap();
}
fn line_count(p: &Path) -> usize {
    std::fs::read_to_string(p).map_or(0, |s| s.lines().count())
}

fn assert_degraded(r: &Run) {
    assert!(
        r.stderr.contains("systemd-run") && r.stderr.contains("縮退"),
        "縮退理由（systemd-run/縮退）が stderr に無い: {:?}",
        r.stderr
    );
}

// ---------- probe とキャッシュ ----------

#[test]
fn probe_success_is_cached_and_second_run_does_not_probe() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = fake_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    let a = run_wrapper(d.path(), &root, sr, "exit 0", &BUS_ENV);
    assert_eq!(a.code, Some(0), "{:?}", a.stderr);
    assert_eq!(probes(d.path()), 1, "初回は probe する");
    let c = std::fs::read_to_string(cache_path(d.path())).expect("probe 成功がキャッシュされない");
    assert!(
        c.starts_with("ok ") && c.contains(sr) && c.trim_end().ends_with(&bus_key(sr)),
        "キャッシュ形式が想定外: {c:?}"
    );
    // この環境（WSL2）の壁時計は数秒単位で前後にステップする（測定: 60 秒で最大 5.9 秒のずれ・
    // 後退 2 回）。後退すると「at <= now」が崩れて正当に再 probe されるので、書かれた形式は上で
    // 確認したうえで、時刻だけを 20 秒前に置き直してからステップ耐性のある状態で 2 回目を走らせる。
    write_cache(d.path(), &format!("ok {} {}\n", now() - 20, bus_key(sr)));
    let b = run_wrapper(d.path(), &root, sr, "exit 0", &BUS_ENV);
    assert_eq!(b.code, Some(0), "{:?}", b.stderr);
    assert_eq!(probes(d.path()), 1, "60 秒以内の 2 回目は probe しない");
    assert_eq!(launches(d.path()), 2, "どちらも scope で本起動する");
    assert!(!a.stderr.contains("縮退") && !b.stderr.contains("縮退"));
}

#[test]
fn fresh_prewritten_cache_skips_probe() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = fake_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    write_cache(d.path(), &format!("ok {} {}\n", now() - 20, bus_key(sr)));
    let r = run_wrapper(d.path(), &root, sr, "exit 0", &BUS_ENV);
    assert_eq!(r.code, Some(0), "{:?}", r.stderr);
    assert_eq!(probes(d.path()), 0, "新しいキャッシュがあるのに probe した");
    assert_eq!(launches(d.path()), 1, "scope で本起動していない");
}

fn reprobe_case(content: impl Fn(&str) -> String) {
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = fake_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    let key = bus_key(sr);
    write_cache(d.path(), &content(&key));
    let before = now();
    let r = run_wrapper(d.path(), &root, sr, "exit 0", &BUS_ENV);
    assert_eq!(r.code, Some(0), "{:?}", r.stderr);
    assert_eq!(probes(d.path()), 1, "無効なキャッシュなのに probe しない");
    assert_eq!(launches(d.path()), 1);
    let c = std::fs::read_to_string(cache_path(d.path())).unwrap();
    let mut it = c.trim_end().splitn(3, ' ');
    assert_eq!(it.next(), Some("ok"), "{c:?}");
    let at: u64 = it.next().unwrap().parse().unwrap();
    let after = now();
    // 壁時計のステップ（上記）を許容して前後 10 秒。
    assert!(
        at + 10 >= before && at <= after + 10,
        "キャッシュが再 probe 時刻で書き直されていない: {c:?} before={before} after={after}"
    );
    assert_eq!(it.next(), Some(key.as_str()));
}

#[test]
fn expired_cache_reprobes() {
    let _s = serial();
    reprobe_case(|key| format!("ok {} {key}\n", now() - 120));
}

#[test]
fn far_expired_cache_reprobes() {
    let _s = serial();
    reprobe_case(|key| format!("ok 1000 {key}\n"));
}

#[test]
fn corrupt_cache_reprobes() {
    let _s = serial();
    reprobe_case(|_| "garbage\n".to_owned());
}

#[test]
fn cache_with_non_numeric_time_reprobes() {
    let _s = serial();
    reprobe_case(|key| format!("ok yesterday {key}\n"));
}

#[test]
fn future_cache_reprobes() {
    let _s = serial();
    reprobe_case(|key| format!("ok {} {key}\n", now() + 3600));
}

#[test]
fn cache_for_other_systemd_run_path_reprobes() {
    let _s = serial();
    reprobe_case(|_| format!("ok {} /some/other/systemd-run\n", now() - 20));
}

#[test]
fn probe_nonzero_degrades_and_is_not_cached() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = fake_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    let marker = d.path().join("ran");
    let script = format!("echo x >> {}; exit 9", marker.display());
    let env = [("PG_TEST_PROBE_FAIL", "1")];
    let a = run_wrapper(d.path(), &root, sr, &script, &env);
    assert_eq!(a.code, Some(9), "縮退でも rustc の終了コードは透過");
    assert_degraded(&a);
    assert_eq!(line_count(&marker), 1, "縮退時は scope なしで直接 1 回起動");
    assert_eq!(
        launches(d.path()),
        0,
        "probe 失敗後に scope 本起動してはならない"
    );
    assert!(
        !cache_path(d.path()).exists(),
        "probe の失敗がキャッシュされた: {:?}",
        std::fs::read_to_string(cache_path(d.path()))
    );
    let b = run_wrapper(d.path(), &root, sr, &script, &env);
    assert_eq!(b.code, Some(9));
    assert_degraded(&b);
    assert_eq!(probes(d.path()), 2, "失敗はキャッシュされず毎回 probe する");
}

#[test]
fn probe_failure_then_recovery_uses_scope_again() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = fake_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    let a = run_wrapper(
        d.path(),
        &root,
        sr,
        "exit 0",
        &[("PG_TEST_PROBE_FAIL", "1")],
    );
    assert_degraded(&a);
    let b = run_wrapper(d.path(), &root, sr, "exit 0", &[]);
    assert_eq!(b.code, Some(0), "{:?}", b.stderr);
    assert!(
        !b.stderr.contains("縮退"),
        "回復後も縮退している: {:?}",
        b.stderr
    );
    assert_eq!(launches(d.path()), 1, "回復後は scope で起動する");
}

#[test]
fn probe_enoent_degrades_and_is_not_cached() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let r = run_wrapper(d.path(), &root, "/nonexistent/systemd-run", "exit 4", &[]);
    assert_eq!(r.code, Some(4));
    assert_degraded(&r);
    assert!(!cache_path(d.path()).exists(), "ENOENT がキャッシュされた");
}

#[test]
fn probe_eacces_degrades_and_is_not_cached() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let p = d.path().join("not-exec");
    std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    let r = run_wrapper(d.path(), &root, p.to_str().unwrap(), "exit 4", &[]);
    assert_eq!(r.code, Some(4));
    assert_degraded(&r);
    assert!(!cache_path(d.path()).exists(), "EACCES がキャッシュされた");
}

#[test]
fn main_launch_nonzero_after_good_probe_is_rustc_exit_code_not_degrade() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = fake_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    let marker = d.path().join("ran");
    let script = format!("echo x >> {}; exit 7", marker.display());
    let r = run_wrapper(d.path(), &root, sr, &script, &[]);
    assert_eq!(r.code, Some(7), "rustc の終了コードをそのまま返す");
    assert!(
        !r.stderr.contains("縮退"),
        "rustc の失敗を縮退扱いした: {:?}",
        r.stderr
    );
    assert_eq!(line_count(&marker), 1, "rustc を再実行してはならない");
    assert_eq!(launches(d.path()), 1);
    // probe は成功しているのでキャッシュは有効のまま。
    assert!(cache_path(d.path()).exists());
}

#[test]
fn systemd_run_off_neither_probes_nor_caches() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let _ = fake_systemd_run(d.path());
    let r = run_wrapper(d.path(), &root, "off", "exit 3", &[]);
    assert_eq!(r.code, Some(3));
    assert!(!r.stderr.contains("縮退"), "{:?}", r.stderr);
    assert!(
        recorded(d.path()).is_empty(),
        "off なのに systemd-run を呼んだ"
    );
    assert!(
        !cache_path(d.path()).exists(),
        "off なのにキャッシュを書いた"
    );
}

// ---------- meminfo ----------

fn meminfo_case(meminfo: &str) {
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc_with(d.path(), Some(meminfo));
    let sr = fake_systemd_run(d.path());
    let r = run_wrapper(d.path(), &root, sr.to_str().unwrap(), "exit 6", &[]);
    assert_eq!(r.code, Some(6), "縮退でも rustc の終了コードは透過");
    assert_degraded(&r);
    assert_eq!(
        launches(d.path()),
        0,
        "MemoryHigh を決められないのに scope 起動した"
    );
}

#[test]
fn meminfo_without_memtotal_degrades() {
    let _s = serial();
    meminfo_case("MemFree: 1000 kB\nMemAvailable: 8000 kB\n");
}

#[test]
fn meminfo_with_zero_memtotal_degrades() {
    let _s = serial();
    meminfo_case("MemTotal: 0 kB\nMemFree: 1000 kB\n");
}

#[test]
fn meminfo_with_unparseable_memtotal_degrades() {
    let _s = serial();
    meminfo_case("MemTotal: abc kB\nMemFree: 1000 kB\n");
}

#[test]
fn empty_meminfo_degrades() {
    let _s = serial();
    meminfo_case("");
}

#[test]
fn missing_meminfo_file_falls_back_to_real_proc_meminfo() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc_with(d.path(), None);
    let sr = fake_systemd_run(d.path());
    let r = run_wrapper(d.path(), &root, sr.to_str().unwrap(), "exit 0", &[]);
    assert_eq!(r.code, Some(0), "{:?}", r.stderr);
    assert!(!r.stderr.contains("縮退"), "{:?}", r.stderr);
    assert_eq!(launches(d.path()), 1, "実機 meminfo で scope 起動するはず");
}

// ---------- shim ----------

struct Env {
    d: tempfile::TempDir,
    state: PathBuf,
    shim_dir: PathBuf,
}
fn env() -> Env {
    let d = tempfile::tempdir().unwrap();
    let state = d.path().join("state");
    let shim_dir = d.path().join("shimbin");
    Env { d, state, shim_dir }
}

fn boundary_with(e: &Env, plugin_root: Option<&str>) -> std::process::Output {
    let mut cmd = Command::new(BIN);
    cmd.arg("boundary")
        .env("PARALLELGUARD_STATE_DIR", &e.state)
        .env("PARALLELGUARD_SHIM_DIR", &e.shim_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match plugin_root {
        Some(r) => cmd.env("CLAUDE_PLUGIN_ROOT", r),
        None => cmd.env_remove("CLAUDE_PLUGIN_ROOT"),
    };
    let mut c = cmd.spawn().unwrap();
    let payload = r#"{"hook_event_name":"SessionStart","session_id":"s1","transcript_path":"/nonexistent/s1.jsonl"}"#;
    c.stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    c.wait_with_output().unwrap()
}

/// native バイナリ（`bin/parallelguard-<os>-<arch>`）の代役が、自分の argv[0] basename と引数を
/// `marker` に書くだけの plugin root を作る（shim は sh でなく native への symlink: pg-shimfix）。
fn marker_plugin_root(base: &Path, name: &str, marker: &Path) -> PathBuf {
    let r = base.join(name);
    std::fs::create_dir_all(r.join("bin")).unwrap();
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    };
    let l = r.join(format!("bin/parallelguard-linux-{arch}"));
    std::fs::write(
        &l,
        format!(
            "#!/bin/bash\nprintf '%s\\n' \"${{0##*/}}\" \"$@\" > '{}'\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o755)).unwrap();
    r
}

fn shim_quote_case(dirname: &str) {
    let e = env();
    let marker = e.d.path().join("marker");
    let pr = marker_plugin_root(e.d.path(), dirname, &marker);
    let out = boundary_with(&e, pr.to_str());
    assert_eq!(out.status.code(), Some(0));
    let shim = e.shim_dir.join("rustc-wrapper");
    assert!(shim.exists(), "shim が書かれていない（{dirname:?}）");
    let target = std::fs::read_link(&shim).unwrap();
    assert_eq!(
        target.parent().unwrap(),
        pr.join("bin"),
        "symlink 先が plugin_root/bin でない（{dirname:?}）"
    );
    assert!(
        target
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("parallelguard-linux-"),
        "symlink 先が native バイナリでない（{dirname:?}）: {target:?}"
    );
    let st = Command::new(&shim)
        .args(["x", "y"])
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(
        st.status.code(),
        Some(0),
        "shim が壊れている（{dirname:?}）: {}",
        String::from_utf8_lossy(&st.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap_or_default(),
        "rustc-wrapper\nx\ny\n",
        "symlink 経由で native が起動されていない（{dirname:?}）"
    );
    assert!(
        !e.d.path().join("pwned").exists(),
        "パスがシェルに解釈された（{dirname:?}）"
    );
}

#[test]
fn shim_execs_launcher_when_plugin_root_contains_single_quote() {
    let _s = serial();
    shim_quote_case("it's");
}

#[test]
fn shim_execs_launcher_when_plugin_root_has_many_quotes() {
    let _s = serial();
    shim_quote_case("a'b''c'");
}

#[test]
fn shim_execs_launcher_when_plugin_root_has_shell_metachars() {
    let _s = serial();
    shim_quote_case("sp ace$HOME`touch pwned`\"q\";x");
}

fn shim_refused_case(root: Option<&str>) {
    let e = env();
    let out = boundary_with(&e, root);
    assert_eq!(out.status.code(), Some(0), "観測 hook なのでブロックしない");
    assert!(
        !e.shim_dir.join("rustc-wrapper").exists(),
        "不正な CLAUDE_PLUGIN_ROOT（{root:?}）で shim を書いた"
    );
    let log = std::fs::read_to_string(e.state.join("events.jsonl")).unwrap_or_default();
    assert!(
        log.contains("shim"),
        "events に shim の失敗が記録されていない（{root:?}）: {log:?}"
    );
}

#[test]
fn shim_not_written_for_relative_plugin_root() {
    let _s = serial();
    shim_refused_case(Some("relative/plugin"));
}

#[test]
fn shim_not_written_for_empty_plugin_root() {
    let _s = serial();
    shim_refused_case(Some(""));
}

#[test]
fn shim_not_written_for_unset_plugin_root() {
    let _s = serial();
    shim_refused_case(None);
}

#[test]
fn shim_rename_failure_leaves_no_tmp() {
    let _s = serial();
    let e = env();
    let marker = e.d.path().join("marker");
    let pr = marker_plugin_root(e.d.path(), "plug", &marker);
    // 行き先を空でないディレクトリにして rename を確実に失敗させる（tmp は書き終わった後）。
    let target = e.shim_dir.join("rustc-wrapper");
    std::fs::create_dir_all(target.join("occupied")).unwrap();
    let out = boundary_with(&e, pr.to_str());
    assert_eq!(out.status.code(), Some(0));
    let left: Vec<String> = std::fs::read_dir(&e.shim_dir)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "rustc-wrapper")
        .collect();
    assert!(left.is_empty(), "tmp が残った: {left:?}");
    let log = std::fs::read_to_string(e.state.join("events.jsonl")).unwrap_or_default();
    assert!(log.contains("shim"), "失敗が events に無い: {log:?}");
}

// ---------- cargo-setup ----------

fn setup_run(e: &Env, ch: Option<&Path>, home: Option<&Path>) -> std::process::Output {
    let mut cmd = Command::new(BIN);
    cmd.arg("cargo-setup")
        .env("PARALLELGUARD_SHIM_DIR", &e.shim_dir)
        .env("PARALLELGUARD_STATE_DIR", &e.state)
        .stdin(Stdio::null());
    match ch {
        Some(c) => cmd.env("CARGO_HOME", c),
        None => cmd.env_remove("CARGO_HOME"),
    };
    match home {
        Some(h) => cmd.env("HOME", h),
        None => cmd.env_remove("HOME"),
    };
    cmd.output().unwrap()
}

fn msg(o: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn shim_abs(e: &Env) -> String {
    e.shim_dir.join("rustc-wrapper").display().to_string()
}

/// `orig` を config.toml に置いて cargo-setup を走らせ、拒否（非0・ファイル不変・理由あり）を検証する。
fn refuse_case(orig: &str) {
    let e = env();
    let ch = e.d.path().join("ch");
    std::fs::create_dir_all(&ch).unwrap();
    let cfg = ch.join("config.toml");
    std::fs::write(&cfg, orig).unwrap();
    let out = setup_run(&e, Some(&ch), None);
    assert!(
        matches!(out.status.code(), Some(c) if c != 0),
        "拒否すべきなのに終了コード {:?}: {orig:?}",
        out.status.code()
    );
    assert_eq!(
        std::fs::read_to_string(&cfg).unwrap(),
        orig,
        "ファイルが変わった"
    );
    assert!(
        msg(&out).contains("rustc-wrapper") || msg(&out).contains("build"),
        "理由が出ていない: {:?}",
        msg(&out)
    );
}

#[test]
fn cargo_setup_refuses_build_that_is_a_string() {
    let _s = serial();
    refuse_case("build = \"oops\"\n");
}

#[test]
fn cargo_setup_refuses_build_that_is_an_array() {
    let _s = serial();
    refuse_case("build = [1, 2]\n");
}

#[test]
fn cargo_setup_refuses_non_string_rustc_wrapper() {
    let _s = serial();
    refuse_case("[build]\nrustc-wrapper = 5\n");
}

#[test]
fn cargo_setup_refuses_array_rustc_wrapper() {
    let _s = serial();
    refuse_case("[build]\nrustc-wrapper = [\"a\", \"b\"]\n");
}

#[test]
fn cargo_setup_refuses_dotted_non_string_rustc_wrapper() {
    let _s = serial();
    refuse_case("build.rustc-wrapper = 5\n");
}

#[test]
fn cargo_setup_refuses_dotted_foreign_rustc_wrapper() {
    let _s = serial();
    refuse_case("build.rustc-wrapper = \"/usr/bin/sccache\"\n");
}

#[test]
fn cargo_setup_refuses_inline_table_foreign_rustc_wrapper() {
    let _s = serial();
    refuse_case("build = { rustc-wrapper = \"/usr/bin/sccache\" }\n");
}

#[test]
fn cargo_setup_dotted_same_value_is_already_set_and_untouched() {
    let _s = serial();
    let e = env();
    let ch = e.d.path().join("ch");
    std::fs::create_dir_all(&ch).unwrap();
    let cfg = ch.join("config.toml");
    let orig = format!("# c\nbuild.rustc-wrapper = \"{}\"\n", shim_abs(&e));
    std::fs::write(&cfg, &orig).unwrap();
    let out = setup_run(&e, Some(&ch), None);
    assert_eq!(out.status.code(), Some(0), "{:?}", msg(&out));
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), orig);
}

#[test]
fn cargo_setup_adds_wrapper_to_dotted_build_keys_keeping_them() {
    let _s = serial();
    let e = env();
    let ch = e.d.path().join("ch");
    std::fs::create_dir_all(&ch).unwrap();
    let cfg = ch.join("config.toml");
    std::fs::write(&cfg, "build.jobs = 4 # keep me\n").unwrap();
    let out = setup_run(&e, Some(&ch), None);
    assert_eq!(out.status.code(), Some(0), "{:?}", msg(&out));
    let after = std::fs::read_to_string(&cfg).unwrap();
    assert!(after.contains("jobs = 4 # keep me"), "{after:?}");
    assert!(after.contains(&shim_abs(&e)), "{after:?}");
}

#[test]
fn cargo_setup_without_cargo_home_and_home_fails() {
    let _s = serial();
    let e = env();
    let out = setup_run(&e, None, None);
    assert!(
        matches!(out.status.code(), Some(c) if c != 0),
        "CARGO_HOME も HOME も無いのに成功: {:?}",
        out.status.code()
    );
    assert!(!msg(&out).is_empty(), "理由が出ていない");
}

#[test]
fn cargo_setup_uses_home_dot_cargo_when_cargo_home_unset() {
    let _s = serial();
    let e = env();
    let home = e.d.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let out = setup_run(&e, None, Some(&home));
    assert_eq!(out.status.code(), Some(0), "{:?}", msg(&out));
    let cfg = std::fs::read_to_string(home.join(".cargo/config.toml")).unwrap();
    assert!(cfg.contains(&shim_abs(&e)), "{cfg:?}");
}

#[test]
fn cargo_setup_preserves_comments_and_formatting() {
    let _s = serial();
    let e = env();
    let ch = e.d.path().join("ch");
    std::fs::create_dir_all(&ch).unwrap();
    let cfg = ch.join("config.toml");
    let orig = "# top comment\n\n[net]\nretry   =  2 # keep inline\n\n\n[build]\n# about jobs\njobs    = 4\n\n[target.x86_64-unknown-linux-gnu]\nlinker = \"clang\"   # fast\n";
    std::fs::write(&cfg, orig).unwrap();
    let out = setup_run(&e, Some(&ch), None);
    assert_eq!(out.status.code(), Some(0), "{:?}", msg(&out));
    let after = std::fs::read_to_string(&cfg).unwrap();
    let wrapper = format!("rustc-wrapper = \"{}\"", shim_abs(&e));
    assert!(after.contains(&wrapper), "{after:?}");
    // 追加した 1 行を除くと元のテキストと一字一句同じ。
    let removed: String = after
        .lines()
        .filter(|l| l.trim() != wrapper)
        .map(|l| format!("{l}\n"))
        .collect();
    assert_eq!(removed, orig, "コメント・書式が保持されていない");
}

#[test]
fn cargo_setup_write_failure_leaves_no_tmp_and_nonzero() {
    let _s = serial();
    let e = env();
    let ch = e.d.path().join("ch");
    std::fs::create_dir_all(&ch).unwrap();
    // 読み取り専用ディレクトリ: tmp も作れず書込は必ず失敗する（root でないことは確認済みの前提）。
    std::fs::set_permissions(&ch, std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = setup_run(&e, Some(&ch), None);
    let names: Vec<String> = std::fs::read_dir(&ch)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    std::fs::set_permissions(&ch, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        matches!(out.status.code(), Some(c) if c != 0),
        "書けないのに成功扱い: {:?} {:?}",
        out.status.code(),
        msg(&out)
    );
    assert!(
        names.is_empty(),
        "tmp または config.toml が残った: {names:?}"
    );
}

// ---------- probe cache vs the caller's bus environment (2026-12-15) ----------

/// systemd-run --user needs the caller's user bus (XDG_RUNTIME_DIR / DBUS_SESSION_BUS_ADDRESS).
/// This fake fails every call, probe and launch alike, when XDG_RUNTIME_DIR is empty or unset,
/// the way the real one prints "Failed to connect to bus: No medium found".
fn bus_bound_systemd_run(dir: &Path) -> PathBuf {
    let p = dir.join("bus-bound-systemd-run");
    std::fs::write(
        &p,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$PG_TEST_REC\"\n\
         [ -n \"$XDG_RUNTIME_DIR\" ] || { echo 'Failed to connect to bus: No medium found' >&2; exit 1; }\n\
         while [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// A probe success cached by a caller WITH a user bus must not be reused by a caller
/// WITHOUT one (e.g. `backlog done`, which runs the test under a cleared environment).
/// Observed 2026-12-15: the second caller hit the cache, launched systemd-run, got
/// "Failed to connect to bus" and the wrapper returned 1 as if rustc had failed, so the
/// build broke. Required: the second caller re-probes, the probe fails, and it degrades
/// (no scope, limit 1), so the compile itself still runs and exits 0.
#[test]
fn probe_cache_from_a_bus_caller_is_not_reused_by_a_busless_caller() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let root = fake_proc(d.path());
    let sr = bus_bound_systemd_run(d.path());
    let sr = sr.to_str().unwrap();
    let with_bus = [
        ("XDG_RUNTIME_DIR", "/run/user/4242"),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/4242/bus"),
    ];
    let a = run_wrapper(d.path(), &root, sr, "exit 0", &with_bus);
    assert_eq!(
        a.code,
        Some(0),
        "control: with a bus the scoped run succeeds: {:?}",
        a.stderr
    );
    assert!(
        cache_path(d.path()).exists(),
        "control: the probe success was cached"
    );
    assert_eq!(
        launches(d.path()),
        1,
        "control: the first run went through systemd-run"
    );

    let busless = [("XDG_RUNTIME_DIR", ""), ("DBUS_SESSION_BUS_ADDRESS", "")];
    let b = run_wrapper(d.path(), &root, sr, "exit 0", &busless);
    assert_eq!(
        b.code,
        Some(0),
        "a busless caller must not inherit the bus caller's probe result: {:?}",
        b.stderr
    );
    assert_degraded(&b);
}

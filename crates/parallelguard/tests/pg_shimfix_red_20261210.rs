//! pg-shimfix: rustc-wrapper 経路で `CARGO_BIN_EXE_<名前に - を含む bin>` が消える不具合の RED テスト
//! （独立テスト作成者が書いた。実装者の自己検証ではない）。2026-12-10 観測に基づく。
//!
//! 原因: dash は名前に `-` を含む環境変数を exec 先へ渡さない。shim も plugin launcher も
//! `#!/bin/sh` なので、rustc に届く前に env が消える。
//!
//! 固定する仕様:
//! - rustc に至る経路から sh を除く。
//! - shim `$PARALLELGUARD_SHIM_DIR/rustc-wrapper` は native バイナリ
//!   `<CLAUDE_PLUGIN_ROOT>/bin/parallelguard-<os>-<arch>` への **symlink**（`<os>`/`<arch>` の
//!   命名は bin/parallelguard の launcher の規則: linux/darwin、x86_64/arm64）。
//! - バイナリは argv[0] の basename が `rustc-wrapper` のとき、`rustc-wrapper` サブコマンドとして
//!   動く（argv[1..] が rustc とその引数）。
//! - symlink の付け替えは原子的（tmp symlink を作って rename）。tmp は残らない。
//! - native バイナリが無いときは shim を書かず、events（`$PARALLELGUARD_STATE_DIR/events.jsonl`）に
//!   「shim」を記録し、boundary は exit 0。
//!
//! テスト基盤に sh を使わない（使うとテスト自体が env を落とす）: 起動役は bash、偽 rustc は
//! `/usr/bin/env`（環境をそのまま stdout に出す）か bash スクリプト、偽 systemd-run は bash。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const ENV_KEY: &str = "CARGO_BIN_EXE_foo-bar";
const ENV_LINE: &str = "CARGO_BIN_EXE_foo-bar=/x";

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ---------- 環境 ----------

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

fn shim_path(e: &Env) -> PathBuf {
    e.shim_dir.join("rustc-wrapper")
}

/// bin/parallelguard の launcher と同じ命名規則（linux のみ。テストは /proc 前提）。
fn native_name() -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("parallelguard-linux-{arch}")
}

/// `<base>/<name>/bin/` に sh launcher（旧実装向け）と、`with_native` なら native バイナリを置く。
fn plugin_root(base: &Path, name: &str, with_native: bool) -> PathBuf {
    let r = base.join(name);
    std::fs::create_dir_all(r.join("bin")).unwrap();
    let l = r.join("bin/parallelguard");
    std::fs::write(&l, format!("#!/bin/sh\nexec '{BIN}' \"$@\"\n")).unwrap();
    std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o755)).unwrap();
    if with_native {
        let n = r.join("bin").join(native_name());
        std::fs::copy(BIN, &n).unwrap();
        std::fs::set_permissions(&n, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    r
}

fn boundary(e: &Env, event: &str, plugin_root: &Path) -> std::process::Output {
    use std::io::Write;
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

// ---------- fake /proc・fake systemd-run（sh 不使用） ----------

fn fake_proc(d: &Path) -> PathBuf {
    let p = d.join("proc");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(
        p.join("meminfo"),
        "MemTotal:       16000000 kB\nMemFree:         1000000 kB\nMemAvailable:    8000000 kB\n",
    )
    .unwrap();
    p
}

/// wrapper 自身（pid）を fake /proc に載せる（self_pid は cmdline を見ずに数えられる）。
fn put_self(root: &Path, pid: u32) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("cmdline"),
        b"/x/rustc-wrapper\0/usr/bin/env\0".to_vec(),
    )
    .unwrap();
    std::fs::write(
        d.join("stat"),
        format!("{pid} (rustc-wrapper) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 100 0 0 18446744073709551615\n"),
    )
    .unwrap();
}

/// `--` の後ろをそのまま exec する偽 systemd-run（bash。env を落とさない）。
fn fake_systemd_run(dir: &Path) -> PathBuf {
    let p = dir.join("fake-systemd-run");
    std::fs::write(
        &p,
        "#!/usr/bin/env bash\nwhile [ $# -gt 0 ] && [ \"$1\" != \"--\" ]; do shift; done\n[ $# -gt 0 ] || exit 0\nshift\nexec \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// `exe`（argv[0] = exe のパスそのまま）に `args` を渡して起動する。起動役は bash
/// （`read x; exec "$0" "$@"`）で、wrapper の順番待ちを fake /proc で解く。
/// `CARGO_BIN_EXE_foo-bar=/x` を子の env に入れる。
fn run_wrapper(d: &Path, exe: &Path, args: &[&str], systemd_run: &str) -> Ran {
    use std::io::{Read, Write};
    let root = fake_proc(d);
    let out_f = d.join("child.stdout");
    let err_f = d.join("child.stderr");
    let mut c = Command::new("bash")
        .arg("-c")
        .arg("read x; exec \"$0\" \"$@\"")
        .arg(exe)
        .args(args)
        .env_remove("PARALLELGUARD_RUSTC_TOKEN_MODE")
        .env(ENV_KEY, "/x")
        .env("PARALLELGUARD_SYSTEMD_RUN", systemd_run)
        .env("PARALLELGUARD_PROC_ROOT", &root)
        .env("PARALLELGUARD_RUSTC_TOKENS", "4")
        .env("PARALLELGUARD_RUSTC_TOKEN_DIR", d.join("tokens"))
        .env("PARALLELGUARD_STATE_DIR", d.join("wstate"))
        .stdin(Stdio::piped())
        .stdout(std::fs::File::create(&out_f).unwrap())
        .stderr(std::fs::File::create(&err_f).unwrap())
        .spawn()
        .unwrap();
    put_self(&root, c.id());
    let mut stdin = c.stdin.take().unwrap();
    stdin.write_all(b"go\n").unwrap();
    stdin.flush().unwrap();
    let t = Instant::now();
    let status = loop {
        if let Some(s) = c.try_wait().unwrap() {
            break s;
        }
        if t.elapsed() > Duration::from_secs(20) {
            let _ = c.kill();
            let _ = c.wait();
            panic!("20 秒以内に終了しない（wrapper が待ち続けている）");
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    drop(stdin);
    let mut stdout = String::new();
    let mut stderr = String::new();
    let _ = std::fs::File::open(&out_f)
        .unwrap()
        .read_to_string(&mut stdout);
    let _ = std::fs::File::open(&err_f)
        .unwrap()
        .read_to_string(&mut stderr);
    Ran {
        code: status.code(),
        stdout,
        stderr,
    }
}

// ---------- 1. env が届く ----------

fn env_reaches_rustc_via_shim(systemd_run: Option<()>) {
    let e = env();
    let pr = plugin_root(e.d.path(), "plug1", true);
    let out = boundary(&e, "SessionStart", &pr);
    assert_eq!(out.status.code(), Some(0));
    let shim = shim_path(&e);
    assert!(
        std::fs::symlink_metadata(&shim).is_ok(),
        "shim が生成されていない: {shim:?}"
    );
    let sr = match systemd_run {
        None => "off".to_string(),
        Some(()) => fake_systemd_run(e.d.path()).display().to_string(),
    };
    // 偽 rustc = /usr/bin/env（sh ではない。環境を stdout に出す）。
    let r = run_wrapper(e.d.path(), &shim, &["/usr/bin/env"], &sr);
    assert_eq!(r.code, Some(0), "stderr: {:?}", r.stderr);
    assert!(
        r.stdout.lines().any(|l| l == ENV_LINE),
        "名前に - を含む env が rustc に届いていない（{ENV_LINE} が無い）。\nstderr: {:?}\nstdout の CARGO 行: {:?}",
        r.stderr,
        r.stdout
            .lines()
            .filter(|l| l.starts_with("CARGO"))
            .collect::<Vec<_>>()
    );
}

#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn hyphenated_env_reaches_rustc_through_shim_without_systemd_run() {
    let _s = serial();
    env_reaches_rustc_via_shim(None);
}

#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn hyphenated_env_reaches_rustc_through_shim_with_fake_systemd_run() {
    let _s = serial();
    env_reaches_rustc_via_shim(Some(()));
}

// ---------- 2. shim は native への symlink ----------

#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn shim_is_symlink_to_native_binary_not_a_script() {
    let _s = serial();
    let e = env();
    let pr = plugin_root(e.d.path(), "plug1", true);
    assert_eq!(boundary(&e, "SessionStart", &pr).status.code(), Some(0));
    let shim = shim_path(&e);
    let md = std::fs::symlink_metadata(&shim).expect("shim が無い");
    assert!(
        md.file_type().is_symlink(),
        "shim が symlink でない: {md:?}"
    );
    let target = std::fs::read_link(&shim).unwrap();
    assert!(
        target.is_absolute(),
        "symlink の先が絶対パスでない: {target:?}"
    );
    let want = pr.join("bin").join(native_name());
    assert_eq!(
        std::fs::canonicalize(&target).unwrap(),
        std::fs::canonicalize(&want).unwrap(),
        "symlink の先が native バイナリでない（target={target:?}）"
    );
    assert_eq!(
        target.file_name().unwrap().to_string_lossy(),
        native_name(),
        "先が launcher（sh）ではなく native 名であること"
    );
    // 辿った先が sh スクリプトでないこと（ELF/Mach-O 等。`#!` で始まらない）。
    let head = std::fs::read(&shim).unwrap();
    assert!(!head.starts_with(b"#!"), "shim の実体がスクリプト");
}

// ---------- 3. argv[0] dispatch ----------

#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn binary_invoked_as_rustc_wrapper_symlink_acts_as_wrapper_and_passes_exit_code() {
    let _s = serial();
    let d = tempfile::tempdir().unwrap();
    let link = d.path().join("rustc-wrapper");
    std::os::unix::fs::symlink(BIN, &link).unwrap();
    // 偽 rustc: bash スクリプト（sh ではない）。終了コード 5。
    let rustc = d.path().join("fake-rustc");
    std::fs::write(&rustc, "#!/usr/bin/env bash\nexit 5\n").unwrap();
    std::fs::set_permissions(&rustc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let r = run_wrapper(d.path(), &link, &[rustc.to_str().unwrap()], "off");
    assert_eq!(
        r.code,
        Some(5),
        "rustc-wrapper として動いていない / 終了コード非透過。stderr: {:?}",
        r.stderr
    );
}

// ---------- 4. native が無いとき ----------

#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn no_native_binary_means_no_shim_and_logged_and_exit_0() {
    let _s = serial();
    let e = env();
    // launcher（sh）はあるが native は無い。
    let pr = plugin_root(e.d.path(), "plug1", false);
    let out = boundary(&e, "SessionStart", &pr);
    assert_eq!(out.status.code(), Some(0), "観測 hook なのでブロックしない");
    assert!(
        std::fs::symlink_metadata(shim_path(&e)).is_err(),
        "native が無いのに shim を書いた"
    );
    let log = std::fs::read_to_string(e.state.join("events.jsonl")).unwrap_or_default();
    assert!(
        log.contains("shim"),
        "events に shim を書けなかった理由が記録されていない: {log:?}"
    );
}

// ---------- 5. 付け替え ----------

#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn second_session_start_repoints_symlink_atomically_without_leftovers() {
    let _s = serial();
    let e = env();
    let p1 = plugin_root(e.d.path(), "plug-v1", true);
    let p2 = plugin_root(e.d.path(), "plug-v2", true);
    assert_eq!(boundary(&e, "SessionStart", &p1).status.code(), Some(0));
    let t1 = std::fs::read_link(shim_path(&e)).expect("1 回目で symlink になっていない");
    assert!(t1.to_string_lossy().contains("plug-v1"), "{t1:?}");
    assert_eq!(boundary(&e, "SessionStart", &p2).status.code(), Some(0));
    let t2 = std::fs::read_link(shim_path(&e)).expect("2 回目後に symlink でない");
    assert!(
        t2.to_string_lossy().contains("plug-v2") && !t2.to_string_lossy().contains("plug-v1"),
        "symlink の先が更新されていない: {t2:?}"
    );
    let names: Vec<_> = std::fs::read_dir(&e.shim_dir)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["rustc-wrapper"], "tmp が残っている: {names:?}");
}

/// 旧実装が書いた sh スクリプトの shim が残っていても、symlink に置き換わること。
#[test]
#[ignore = "RED(pg-shimfix): 実装待ち"]
fn legacy_sh_script_shim_is_replaced_by_symlink() {
    let _s = serial();
    let e = env();
    std::fs::create_dir_all(&e.shim_dir).unwrap();
    std::fs::write(
        shim_path(&e),
        "#!/bin/sh\nexec '/old/bin/parallelguard' rustc-wrapper \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(shim_path(&e), std::fs::Permissions::from_mode(0o755)).unwrap();
    let pr = plugin_root(e.d.path(), "plug1", true);
    assert_eq!(boundary(&e, "SessionStart", &pr).status.code(), Some(0));
    let md = std::fs::symlink_metadata(shim_path(&e)).unwrap();
    assert!(
        md.file_type().is_symlink(),
        "旧 sh shim が symlink に置換されていない"
    );
    let names: Vec<_> = std::fs::read_dir(&e.shim_dir)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["rustc-wrapper"], "tmp が残っている: {names:?}");
}

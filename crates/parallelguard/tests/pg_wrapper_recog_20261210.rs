//! wrapper 認識（新形 / 旧形）の独立テスト（実装者とは別に書いた）。
//!
//! `may_run` は fake /proc の cmdline から wrapper を数える。どちらかの起動形を数え漏らすと
//! 上限が効かない（fail-open）。固定する実挙動:
//! - 新形: argv[0] の basename が `rustc-wrapper`（shim symlink 経由）。
//! - 旧形: argv[0] の basename が **ちょうど** `parallelguard` かつ argv に `rustc-wrapper`。
//!   `parallelguard-linux-x86_64` のような basename は認識されない（RED、下の ignore テスト）。
//! - 無関係なプロセス（`/usr/bin/rustc`、bash の引数に文字列が入っているだけ等）は数えない。
//!   basename が `rustc-wrapper` の無関係プログラムは数える（制限側の誤計上なので許容）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::rustc_token::may_run;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SELF_PID: u32 = 4_000_100;
const P1: u32 = 4_000_001;
const P2: u32 = 4_000_002;

const NEW_FORM: &str =
    "/home/u/.parallelguard/bin/rustc-wrapper\0/usr/bin/rustc\0--crate-name\0x\0";
const OLD_FORM: &str = "/p/bin/parallelguard\0rustc-wrapper\0/usr/bin/rustc\0--crate-name\0x\0";
const OLD_FORM_SUFFIXED: &str =
    "/p/bin/parallelguard-linux-x86_64\0rustc-wrapper\0/usr/bin/rustc\0--crate-name\0x\0";

fn put(root: &Path, pid: u32, cmdline: &str, start: u64) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("cmdline"), cmdline).unwrap();
    std::fs::write(
        d.join("stat"),
        format!(
            "{pid} (x) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"
        ),
    )
    .unwrap();
}

fn put_self(root: &Path, start: u64) {
    put(root, SELF_PID, NEW_FORM, start);
}

fn known(d: Determination<bool>) -> bool {
    match d {
        Determination::Known(b) => b,
        Determination::Undetermined(u) => panic!("判定不能: {}", u.reason().as_str()),
    }
}

// 1
#[test]
fn new_form_older_wrapper_blocks_at_limit_1() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, NEW_FORM, 100);
    put_self(d.path(), 200);
    assert!(!known(may_run(d.path(), SELF_PID, 1)));
}

// 2
#[test]
fn old_form_older_wrapper_blocks_at_limit_1() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, OLD_FORM, 100);
    put_self(d.path(), 200);
    assert!(!known(may_run(d.path(), SELF_PID, 1)));
}

/// 旧形で basename が `parallelguard-linux-x86_64` の場合。実装は basename == "parallelguard" の
/// 完全一致なので数え漏らす（fail-open）。
#[test]
#[ignore = "RED: 旧形 argv[0] basename `parallelguard-linux-x86_64` を is_wrapper_cmdline が認識せず数え漏らす（上限が効かない）"]
fn old_form_with_platform_suffixed_binary_is_counted() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, OLD_FORM_SUFFIXED, 100);
    put_self(d.path(), 200);
    assert!(!known(may_run(d.path(), SELF_PID, 1)));
}

// 3
#[test]
fn mixed_forms_are_both_counted() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, NEW_FORM, 100);
    put(d.path(), P2, OLD_FORM, 150);
    put_self(d.path(), 200);
    assert!(
        !known(may_run(d.path(), SELF_PID, 2)),
        "古い 2 本 / limit=2 は待つ"
    );
    assert!(
        known(may_run(d.path(), SELF_PID, 3)),
        "古い 2 本 / limit=3 は走れる"
    );
}

// 4
#[test]
fn only_newer_wrappers_do_not_block() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, NEW_FORM, 300);
    put(d.path(), P2, OLD_FORM, 400);
    put_self(d.path(), 200);
    assert!(known(may_run(d.path(), SELF_PID, 1)));
}

// 5
#[test]
fn unrelated_processes_are_not_counted() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, "/usr/bin/rustc\0--crate-name\0x\0", 100);
    put(d.path(), P2, "/bin/bash\0-c\0echo rustc-wrapper\0", 101);
    put(d.path(), P2 + 1, "/p/bin/parallelguard\0gate\0", 102);
    put(d.path(), P2 + 2, "/usr/bin/cargo\0build\0", 103);
    put_self(d.path(), 200);
    assert!(known(may_run(d.path(), SELF_PID, 1)));
}

/// 実挙動の固定: basename が `rustc-wrapper` なら無関係プログラムでも数える。
/// 制限側（待つ側）への誤計上でしかないので許容（実装コメントにも同旨）。
#[test]
fn same_named_unrelated_program_is_counted_restrictive_side() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), P1, "/opt/other/rustc-wrapper\0--foo\0", 100);
    put_self(d.path(), 200);
    assert!(!known(may_run(d.path(), SELF_PID, 1)));
}

// 6
#[cfg(unix)]
#[test]
fn symlink_named_rustc_wrapper_without_args_exits_nonzero_without_hanging() {
    let d = tempfile::tempdir().unwrap();
    let link = d.path().join("rustc-wrapper");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_parallelguard"), &link).unwrap();
    let mut child = Command::new(&link)
        .env("PARALLELGUARD_STATE_DIR", d.path().join("state"))
        .env("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS", "5")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            assert!(!st.success(), "引数なしの wrapper は非 0 で終わる: {st:?}");
            return;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("引数なし起動が 20 秒経ってもハングしている");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

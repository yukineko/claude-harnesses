// 統合テストなので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 (N4) 順序契約: env (`reset`/`up`/`ready`) の実行位置は evidence の
//! precondition(批准・RED→GREEN 順序検査)を通過した後、HEAD/dirty 観測の前。
//! 受入基準: 未批准または precondition 違反のとき env は一切実行されない。
//! Source: `docs/specs/fde-n456.toml` R1。
//! helper は env_lifecycle.rs に倣って複製している。

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::{code, parse_resolved, show, stderr, Engagement, TempPlace};

const PREFIX: &str = "fde: env-not-ready:";
const CMD: &str = "touch cmd-ran; test -f fixed";

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn write_target_toml(e: &Engagement, body: &str) {
    let d = key_dir(e);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("target.toml"), body).unwrap();
}

fn ev(e: &Engagement, kind: &str, req: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", CMD])
}

fn cmd_ran(e: &Engagement) -> bool {
    e.root().join("cmd-ran").exists()
}

fn trace_lines(trace: &Path) -> Vec<String> {
    fs::read_to_string(trace)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn env_up(trace: &Path) -> String {
    format!("[env]\nup = \"echo up >> {}\"\n", trace.display())
}

fn fx() -> (Engagement, TempPlace) {
    (
        Engagement::ratified(&[("R1", "first")]),
        TempPlace::new("fde-envorder-"),
    )
}

/// (a) 順序違反 1: RED 無しの green。env も CMD も走らない。
#[test]
fn green_without_red_runs_neither_env_nor_cmd() {
    let (e, t) = fx();
    let trace = t.path.join("t");
    write_target_toml(&e, &env_up(&trace));
    let out = ev(&e, "green", "R1");
    assert_ne!(
        code(&out),
        Some(0),
        "GREEN without RED must be refused: {}",
        show(&out)
    );
    assert!(
        trace_lines(&trace).is_empty(),
        "env up must not run on a precondition violation: {:?}",
        trace_lines(&trace)
    );
    assert!(!cmd_ran(&e), "the CMD must not run: {}", show(&out));
}

/// (a) 順序違反 2: RED 済み要件への pass。env も CMD も走らない。
#[test]
fn pass_on_red_requirement_runs_neither_env_nor_cmd() {
    let (e, t) = fx();
    let trace = t.path.join("t");
    write_target_toml(&e, &env_up(&trace));
    assert_eq!(code(&ev(&e, "red", "R1")), Some(0), "setup RED");
    fs::remove_file(e.root().join("cmd-ran")).unwrap();
    fs::remove_file(&trace).unwrap();
    let out = ev(&e, "pass", "R1");
    assert_ne!(
        code(&out),
        Some(0),
        "PASS on a RED requirement must be refused: {}",
        show(&out)
    );
    assert!(
        trace_lines(&trace).is_empty(),
        "env up must not run on a precondition violation: {:?}",
        trace_lines(&trace)
    );
    assert!(!cmd_ran(&e), "the CMD must not run: {}", show(&out));
}

/// (b) 陽性対照: 同じ設定で順序が正しい red では env が走る。
#[test]
fn positive_control_red_runs_env() {
    let (e, t) = fx();
    let trace = t.path.join("t");
    write_target_toml(&e, &env_up(&trace));
    assert_eq!(code(&ev(&e, "red", "R1")), Some(0), "{}", "RED");
    assert_eq!(trace_lines(&trace), ["up"], "env up runs for a valid RED");
    assert!(cmd_ran(&e), "the CMD runs for a valid RED");
}

/// (c) 順序違反 + 壊れた env: env-not-ready ではなく precondition 違反で拒否。
#[test]
fn violation_with_broken_env_is_not_reported_as_env_not_ready() {
    let (e, _t) = fx();
    write_target_toml(&e, "[env]\nup = \"exit 7\"\n");
    let out = ev(&e, "green", "R1");
    assert_ne!(code(&out), Some(0), "must be refused: {}", show(&out));
    assert_ne!(
        code(&out),
        Some(2),
        "must not be the env-not-ready exit: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).contains(PREFIX),
        "precondition violation must be reported, not `{PREFIX}`: {}",
        show(&out)
    );
    assert!(!cmd_ran(&e), "the CMD must not run");
}

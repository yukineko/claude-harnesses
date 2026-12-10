//! RED(pg-queuefix): 待ち行列は「過負荷の間の順序」にだけ使う（2026-12-10 実機デッドロックの是正）。
//!
//! 不具合: IO PSI が平常でも、列の先頭に居る不在セッション（入力待ちで再試行しない・ticket は
//! TTL 90 秒まで残る）が全セッションを止めた。新仕様: 負荷 OK なら列の有無・順位に関係なく
//! 即 allow（自分の ticket は除去）。過負荷中は従来どおり enqueue して待つ。
//! 測れない負荷は過負荷扱い（deny）。
//!
//! 仕様の曖昧点（テストを書かない）: 負荷 OK で列ファイルが壊れているとき、列を読まずに allow
//! するのか、IO 失敗 deny を維持するのか。（既存 `corrupt_queue_file_denies` は後者を固定している。）

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::queue::{Queue, Turn};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 200;

fn me() -> u32 {
    std::process::id()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn queue_in(state: &Path) -> Queue {
    Queue::new(state.join("queue"))
}

fn psi(v: f64) -> String {
    format!(
        "some avg10={v:.2} avg60=0.08 avg300=0.51 total=356207756\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n"
    )
}

fn fake_proc(dir: &Path, cpu: f64, mem_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi(cpu)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi(0.0)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(0.0)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal:       8000000 kB\nMemAvailable:    {mem_kib} kB\n"),
    )
    .unwrap();
}

fn gate(proc_root: &Path, state: &Path, session: &str, tool: &str, id: &str) -> Output {
    let body = serde_json::json!({
        "session_id": session, "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": id, "tool_input": {"command": "true"},
    })
    .to_string();
    let mut c = Command::new(BIN)
        .arg("gate")
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", "8")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", BUDGET_MS.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn deny_reason(o: &Output) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).ok()?;
    if o.status.code() == Some(0) && v["hookSpecificOutput"]["permissionDecision"] == "deny" {
        Some(
            v["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap_or("")
                .to_string(),
        )
    } else {
        None
    }
}

fn is_allow(o: &Output) -> bool {
    o.status.code() == Some(0) && deny_reason(o).is_none()
}

fn idle_proc(p: &Path) {
    fake_proc(p, 0.0, 8 * 1024 * 1024);
}

fn overloaded_proc(p: &Path) {
    fake_proc(p, 70.0, 8 * 1024 * 1024);
}

#[test]
#[ignore = "RED(pg-queuefix): 実装待ち"]
fn idle_load_allows_even_if_live_others_are_queued() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_proc(p.path());
    let q = queue_in(s.path());
    q.enqueue("other1", me(), now()).unwrap();
    q.enqueue("other2", me(), now()).unwrap();
    let o = gate(p.path(), s.path(), "mine", "Bash", "i1");
    assert!(
        is_allow(&o),
        "平常負荷なら先頭の不在者に関係なく allow: {o:?}"
    );
}

#[test]
#[ignore = "RED(pg-queuefix): 実装待ち"]
fn idle_load_allows_third_in_queue_and_removes_own_ticket() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_proc(p.path());
    let q = queue_in(s.path());
    q.enqueue("other1", me(), now()).unwrap();
    q.enqueue("other2", me(), now()).unwrap();
    q.enqueue("mine", me(), now()).unwrap();
    assert_eq!(q.turn("mine", now()).unwrap(), Turn::Behind(2));
    let o = gate(p.path(), s.path(), "mine", "Bash", "i1");
    assert!(is_allow(&o), "3 番目でも allow: {o:?}");
    assert_eq!(
        q.turn("mine", now()).unwrap(),
        Turn::Absent,
        "allow 後は自分の ticket が列から消える"
    );
    assert_ne!(
        q.turn("other1", now()).unwrap(),
        Turn::Absent,
        "他人の ticket は触らない"
    );
}

#[test]
fn overload_denies_and_enqueues_own_ticket() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    let o = gate(p.path(), s.path(), "mine", "Bash", "i1");
    let r = deny_reason(&o).unwrap_or_else(|| panic!("過負荷は deny のはず: {o:?}"));
    assert!(r.contains("順番待ち") && r.contains("再試行"), "{r}");
    let q = queue_in(s.path());
    assert_ne!(
        q.turn("mine", now()).unwrap(),
        Turn::Absent,
        "過負荷で deny されたら列に入る"
    );
}

#[test]
#[ignore = "RED(pg-queuefix): 実装待ち"]
fn after_overload_clears_non_head_is_allowed() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    for (i, id) in ["a", "b", "c"].iter().enumerate() {
        let o = gate(p.path(), s.path(), id, "Bash", &format!("i{i}"));
        assert!(deny_reason(&o).is_some(), "{id} は過負荷で deny: {o:?}");
    }
    idle_proc(p.path());
    // 先頭は a。a は戻って来ない（不在）。c（3 番目）が通る。
    let o = gate(p.path(), s.path(), "c", "Bash", "i9");
    assert!(is_allow(&o), "過負荷が解けたら先頭でなくても allow: {o:?}");
    // 列外の新顔も通る。
    let o = gate(p.path(), s.path(), "newcomer", "Read", "i10");
    assert!(is_allow(&o), "列外も allow: {o:?}");
}

#[test]
fn unmeasurable_psi_is_not_idle() {
    let p = tempfile::tempdir().unwrap(); // pressure/* も meminfo も無い
    let s = tempfile::tempdir().unwrap();
    let o = gate(p.path(), s.path(), "mine", "Bash", "i1");
    assert!(
        deny_reason(&o).is_some(),
        "測れない負荷は平常扱いにしない（deny）: {o:?}"
    );
}

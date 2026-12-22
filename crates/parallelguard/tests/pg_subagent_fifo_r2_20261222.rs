//! RED(pg-subagent-only R2): Agent / Task の FIFO。ユーザー裁定 2026-12-22「先頭から順に通す」。
//!
//! 列に ticket がある間は、平常負荷に戻った後も先頭の session から順に通す。先頭でない session と、
//! 列にいない session の Agent / Task は末尾に並べて「前に N 人」で deny する（追い越さない）。
//! 先頭の ticket が期限切れで消えたら次が通る。列が空で平常負荷なら通す。
//!
//! DOES NOT PROVE: 実負荷（本物の /proc/pressure）の下で prompt が実際に通ること（偽 PROC_ROOT による
//! 判定ロジックの観測のみ。実負荷は事後確認）。90 秒 TTL の実時間経過（期限切れは ticket の last_seen を
//! 古くして再現する）。台帳 slot 上限・列ファイル破損・PSI 欠落の経路（既存 pg_fifo_* / pg_queuefix_* が担当）。
//! main の非 Agent/Task ツールの扱い（R1）、subagent の pause（R4）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::queue::{Queue, Turn};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 200;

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

fn assert_queue_deny(o: &Output, label: &str) {
    let r = deny_reason(o).unwrap_or_else(|| panic!("{label}: deny のはずが {o:?}"));
    assert!(r.contains("順番待ち"), "{label}: 理由に「順番待ち」: {r}");
    assert!(r.contains("再試行"), "{label}: 理由に「再試行」: {r}");
}

fn idle_proc(p: &Path) {
    fake_proc(p, 0.0, 8 * 1024 * 1024);
}

fn overloaded_proc(p: &Path) {
    fake_proc(p, 70.0, 8 * 1024 * 1024);
}

fn assert_behind(o: &Output, n: usize, label: &str) {
    assert_queue_deny(o, label);
    let r = deny_reason(o).unwrap();
    assert!(
        r.contains(&format!("前に {n} 人")),
        "{label}: 理由に「前に {n} 人」: {r}"
    );
}

fn queue(state: &Path) -> Queue {
    Queue::new(state.join("queue"))
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

// ---- 回帰ガード（現行実装で既に満たされるはずのもの）

#[test]
fn overload_agent_and_task_queue_in_order() {
    for tool in ["Agent", "Task"] {
        let p = tempfile::tempdir().unwrap();
        let s = tempfile::tempdir().unwrap();
        overloaded_proc(p.path());
        assert_behind(&gate(p.path(), s.path(), "s1", tool, "a1"), 0, tool);
        assert_behind(&gate(p.path(), s.path(), "s2", tool, "a2"), 1, tool);
        assert_behind(&gate(p.path(), s.path(), "s1", tool, "a3"), 0, tool);
        assert_eq!(queue(s.path()).turn("s1", now()).unwrap(), Turn::Head);
        assert_eq!(queue(s.path()).turn("s2", now()).unwrap(), Turn::Behind(1));
    }
}

#[test]
fn empty_queue_idle_load_allows_agent() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_proc(p.path());
    let o = gate(p.path(), s.path(), "s1", "Agent", "a1");
    assert!(is_allow(&o), "{o:?}");
}

// ---- RED: 平常負荷に戻った後も先頭から順

#[test]
fn recovered_load_still_serves_head_first() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    assert_behind(&gate(p.path(), s.path(), "s1", "Agent", "a1"), 0, "s1");
    assert_behind(&gate(p.path(), s.path(), "s2", "Agent", "a2"), 1, "s2");
    idle_proc(p.path());
    // 平常負荷でも s2 は先頭ではないので deny（前に 1 人）。
    let o = gate(p.path(), s.path(), "s2", "Agent", "a3");
    assert_behind(&o, 1, "s2 平常負荷");
    // 先頭の s1 は通る。
    let o = gate(p.path(), s.path(), "s1", "Agent", "a4");
    assert!(is_allow(&o), "s1 先頭は allow: {o:?}");
    // s1 が通った後は s2 が通る。
    let o = gate(p.path(), s.path(), "s2", "Agent", "a5");
    assert!(is_allow(&o), "s1 通過後の s2 は allow: {o:?}");
}

#[test]
fn session_not_in_queue_goes_to_tail_at_idle_load() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    assert_behind(&gate(p.path(), s.path(), "s1", "Agent", "a1"), 0, "s1");
    idle_proc(p.path());
    let o = gate(p.path(), s.path(), "s3", "Agent", "a2");
    assert_behind(&o, 1, "s3 は列にいない");
    assert_eq!(
        queue(s.path()).turn("s3", now()).unwrap(),
        Turn::Behind(1),
        "s3 の ticket が列の末尾に追加される"
    );
    assert_eq!(queue(s.path()).turn("s1", now()).unwrap(), Turn::Head);
}

#[test]
fn expired_head_lets_next_session_through_at_idle_load() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_proc(p.path());
    let q = queue(s.path());
    // s1 は期限切れ（last_seen=1, owner_pid=0 は生存扱い）。s2 は新しい。
    q.enqueue("s1", 0, 1).unwrap();
    q.enqueue("s2", 0, now()).unwrap();
    let o = gate(p.path(), s.path(), "s2", "Agent", "a1");
    assert!(is_allow(&o), "先頭が期限切れで消えた後の s2 は allow: {o:?}");
}

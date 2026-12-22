//! pg-subagent-only R1 RED: main セッション（payload に agent_id も agent_type も無い）の
//! Agent / Task 以外のツールは、過負荷・負荷測定不能でも待たず・deny せず・列に並ばない。
//!
//! 根拠: 裁定 2026-12-22「過負荷で止めるのは Agent / Task の起動だけ。Bash・Read・TaskStop など
//! 他のツールは負荷に関係なく通す。」（spec: pg-subagent-only R1）。
//! 旧契約（tests/load_tool_gate.rs:4「全ツール・main の区別なし」）はこの裁定で置き換わる（R3 で文書を直す）。
//!
//! # DOES NOT PROVE
//! - subagent payload（agent_id / agent_type あり）の挙動（R4 の範囲）。
//! - Agent / Task が過負荷で従来どおり deny されること（別要件）。
//! - 負荷以外の判定不能（壊れた config・payload のパース不能・tool_name 欠落・panic）の挙動（A3）。
//! - 列・台帳が壊れているときの挙動（A1。本ファイルは壊れていない状態のみ）。
//! - 実 /proc・実ホスト負荷での挙動（偽の PARALLELGUARD_PROC_ROOT のみ）。
//! - events ログへの追記が無いこと（観測するのは queue/ と subagents/ 配下の内容だけ）。
//! - タイミングは「待機予算 5000 ms を消費しない」ことだけを 2000 ms 未満で見る。短い待ちの有無は証明しない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::queue::Queue;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const TOOLS: [&str; 6] = ["Bash", "Read", "Grep", "Edit", "Write", "TaskStop"];
const GIB_KIB: u64 = 1024 * 1024;

fn psi(v: f64) -> String {
    format!(
        "some avg10={v:.2} avg60=0.08 avg300=0.51 total=356207756\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n"
    )
}

/// 偽 /proc。cpu / mem / io の some avg10 と MemAvailable(KiB) を指定する。
fn fake_proc(dir: &Path, cpu: f64, mem: f64, io: f64, mem_avail_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi(cpu)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi(mem)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(io)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal:       8000000 kB\nMemAvailable:    {mem_avail_kib} kB\n"),
    )
    .unwrap();
}

/// main の payload: agent_id も agent_type も無い。
fn gate(proc_root: &Path, state: &Path, tool: &str, budget_ms: u64) -> (Output, Duration) {
    let body = serde_json::json!({
        "session_id": "main-sess", "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": format!("tu-{tool}"),
        "tool_input": {"command": "true"},
    })
    .to_string();
    let t = Instant::now();
    let mut c = Command::new(BIN)
        .arg("gate")
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", "8")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", budget_ms.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let o = c.wait_with_output().unwrap();
    (o, t.elapsed())
}

/// queue/ と subagents/ 配下の全ファイルの (相対パス -> 内容)。無ければ空。
fn snapshot(state: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut m = BTreeMap::new();
    for sub in ["queue", "subagents"] {
        walk(&state.join(sub), Path::new(sub), &mut m);
    }
    m
}

fn walk(dir: &Path, rel: &Path, m: &mut BTreeMap<PathBuf, Vec<u8>>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let e = e.unwrap();
        let r = rel.join(e.file_name());
        if e.path().is_dir() {
            walk(&e.path(), &r, m);
        } else {
            m.insert(r, std::fs::read(e.path()).unwrap());
        }
    }
}

fn assert_passes(o: &Output, elapsed: Duration, label: &str) {
    let out = String::from_utf8_lossy(&o.stdout);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{label}: exit 0 のはず。stdout={out} stderr={}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(out.trim().is_empty(), "{label}: stdout は空のはず（deny されている）: {out}");
    assert!(
        elapsed < Duration::from_millis(2000),
        "{label}: 2000 ms 未満のはず（待たされている）: {elapsed:?}"
    );
}

fn check_all_tools(proc_root: &Path, state: &Path, budget_ms: u64, what: &str) {
    for tool in TOOLS {
        let (o, el) = gate(proc_root, state, tool, budget_ms);
        assert_passes(&o, el, &format!("{what} / {tool}"));
    }
}

#[test]
fn psi_cpu_overload_passes_main_non_agent_tools() {
    let d = tempfile::tempdir().unwrap();
    fake_proc(d.path(), 60.0, 0.0, 0.0, 4 * GIB_KIB);
    check_all_tools(d.path(), &d.path().join("st"), 200, "cpu PSI 60");
}

#[test]
fn psi_memory_overload_passes_main_non_agent_tools() {
    let d = tempfile::tempdir().unwrap();
    fake_proc(d.path(), 0.0, 60.0, 0.0, 4 * GIB_KIB);
    check_all_tools(d.path(), &d.path().join("st"), 200, "memory PSI 60");
}

#[test]
fn psi_io_overload_passes_main_non_agent_tools() {
    let d = tempfile::tempdir().unwrap();
    fake_proc(d.path(), 0.0, 0.0, 99.0, 4 * GIB_KIB);
    check_all_tools(d.path(), &d.path().join("st"), 200, "io PSI 99");
}

#[test]
fn low_mem_available_passes_main_non_agent_tools() {
    let d = tempfile::tempdir().unwrap();
    fake_proc(d.path(), 0.0, 0.0, 0.0, GIB_KIB - 1);
    check_all_tools(d.path(), &d.path().join("st"), 200, "MemAvailable < 1GiB");
}

#[test]
fn unmeasurable_load_passes_main_non_agent_tools() {
    let d = tempfile::tempdir().unwrap();
    // PSI ファイルも meminfo も無い偽 /proc = 測れない。
    check_all_tools(d.path(), &d.path().join("st"), 200, "load unmeasurable");
}

#[test]
fn large_wait_budget_is_not_consumed_under_overload() {
    let d = tempfile::tempdir().unwrap();
    fake_proc(d.path(), 99.0, 99.0, 99.0, GIB_KIB / 4);
    check_all_tools(d.path(), &d.path().join("st"), 5000, "budget 5000 overload");
}

#[test]
fn absent_queue_and_ledger_stay_absent() {
    let d = tempfile::tempdir().unwrap();
    let st = d.path().join("st");
    fake_proc(d.path(), 99.0, 0.0, 0.0, 4 * GIB_KIB);
    check_all_tools(d.path(), &st, 200, "overload, empty state");
    assert!(
        snapshot(&st).is_empty(),
        "ticket / slot が追加された: {:?}",
        snapshot(&st).keys().collect::<Vec<_>>()
    );
}

#[test]
fn existing_queue_is_unchanged_under_overload() {
    let d = tempfile::tempdir().unwrap();
    let st = d.path().join("st");
    // 別 session が既に列に並んでいる（生存 pid = このテストプロセス）。
    let q = Queue::new(st.join("queue"));
    q.enqueue("other-sess", std::process::id(), 1_000_000).unwrap();
    let before = snapshot(&st);
    assert!(
        before.keys().any(|k| k.ends_with("queue.json")),
        "fixture: queue.json が無い"
    );
    fake_proc(d.path(), 99.0, 0.0, 0.0, 4 * GIB_KIB);
    check_all_tools(d.path(), &st, 200, "overload, seeded queue");
    assert_eq!(snapshot(&st), before, "queue/ subagents/ の内容が変わった");
}

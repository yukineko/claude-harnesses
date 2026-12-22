//! pg-fifo 追加テスト: `Queue::enqueue_front` と、列の先頭で通ったあと台帳（subagent 上限）が
//! 満杯で deny になったとき先頭へ戻す経路（main.rs decide → admit_after_queue → enqueue_front）。
//!
//! 仕様: 先頭が remove された後に台帳 acquire が deny されたら、その session を列の先頭へ戻す
//! （既にいれば先頭へ移動・重複しない・戻り値 0）。deny 理由に順番保持の旨を書く。
//! 後続 session に追い越されない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::queue::{Queue, Turn};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 200;
const T0: u64 = 1_000_000;

fn me() -> u32 {
    std::process::id()
}

// ---------------------------------------------------------------- ライブラリ

#[test]
fn enqueue_front_on_empty_queue_is_head() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    assert_eq!(q.enqueue_front("a", me(), T0).unwrap(), 0);
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Head);
}

#[test]
fn enqueue_front_moves_tail_key_to_head_without_duplicate_and_keeps_order() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    for k in ["a", "b", "c"] {
        q.enqueue(k, me(), T0).unwrap();
    }
    assert_eq!(q.enqueue_front("c", me(), T0 + 1).unwrap(), 0);
    // 期待順: c, a, b（重複なし・他の相対順序保持）
    assert_eq!(q.turn("c", T0 + 1).unwrap(), Turn::Head);
    assert_eq!(q.turn("a", T0 + 1).unwrap(), Turn::Behind(1));
    assert_eq!(q.turn("b", T0 + 1).unwrap(), Turn::Behind(2));
    // 重複していないこと: c を remove したら c は Absent になり、a が先頭。
    q.remove("c").unwrap();
    assert_eq!(q.turn("c", T0 + 1).unwrap(), Turn::Absent);
    assert_eq!(q.turn("a", T0 + 1).unwrap(), Turn::Head);
    assert_eq!(q.turn("b", T0 + 1).unwrap(), Turn::Behind(1));
}

#[test]
fn enqueue_front_of_existing_head_stays_head_single_entry() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue("b", me(), T0).unwrap();
    assert_eq!(q.enqueue_front("a", me(), T0 + 1).unwrap(), 0);
    assert_eq!(q.turn("a", T0 + 1).unwrap(), Turn::Head);
    assert_eq!(q.turn("b", T0 + 1).unwrap(), Turn::Behind(1));
    q.remove("a").unwrap();
    assert_eq!(q.turn("a", T0 + 1).unwrap(), Turn::Absent);
}

#[test]
fn enqueue_front_adds_unregistered_key_at_front() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue("b", me(), T0).unwrap();
    assert_eq!(q.enqueue_front("z", me(), T0).unwrap(), 0);
    assert_eq!(q.turn("z", T0).unwrap(), Turn::Head);
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Behind(1));
    assert_eq!(q.turn("b", T0).unwrap(), Turn::Behind(2));
}

#[test]
fn enqueue_front_refreshes_last_seen() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path()).with_ttl(10);
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue_front("b", me(), T0 + 8).unwrap();
    // a は T0+10 で失効、b(T0+8) は T0+12 でも生存し先頭。
    assert_eq!(q.turn("b", T0 + 12).unwrap(), Turn::Head);
    assert_eq!(q.turn("a", T0 + 12).unwrap(), Turn::Absent);
}

#[test]
fn enqueue_front_empty_key_is_err_and_not_queued() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    assert!(q.enqueue_front("", me(), T0).is_err());
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Empty);
}

#[test]
fn enqueue_front_on_corrupt_state_is_err() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    let mut n = 0;
    for e in std::fs::read_dir(d.path()).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            std::fs::write(&p, "{not json \u{0}\u{1}").unwrap();
            n += 1;
        }
    }
    assert!(n > 0, "前提: 状態ファイルが実在する");
    assert!(q.enqueue_front("b", me(), T0).is_err());
}

// ---------------------------------------------------------------- バイナリ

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

/// 余裕 1 枠（cores=4, MemAvailable 3GiB, PSI 0）。
fn idle_one_slot(p: &Path) {
    fake_proc(p, 0.0, 3 * 1024 * 1024);
}

fn overloaded(p: &Path) {
    fake_proc(p, 70.0, 3 * 1024 * 1024);
}

fn run(proc_root: &Path, state: &Path, sub: &str, body: &str) -> Output {
    let mut c = Command::new(BIN)
        .arg(sub)
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", "4")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", BUDGET_MS.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn gate(p: &Path, s: &Path, sess: &str, tool: &str, id: &str) -> Output {
    let body = serde_json::json!({
        "session_id": sess, "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": id, "tool_input": {"command": "true"},
    })
    .to_string();
    run(p, s, "gate", &body)
}

fn post_sync(p: &Path, s: &Path, sess: &str, tool: &str, id: &str) -> Output {
    let body = serde_json::json!({
        "session_id": sess, "hook_event_name": "PostToolUse",
        "tool_name": tool, "tool_use_id": id, "tool_input": {},
        "tool_response": {"status": "completed", "agentId": "a1"},
    })
    .to_string();
    run(p, s, "post", &body)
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

#[test]
fn head_denied_by_full_ledger_keeps_its_turn_and_is_not_overtaken() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_one_slot(p.path());
    // s0 が唯一の subagent 枠を保持（列は空なので通過）。
    let o = gate(p.path(), s.path(), "s0", "Agent", "t0");
    assert!(is_allow(&o), "s0 allow: {o:?}");

    // s1 は過負荷で列に並ぶ。
    // 裁定 2026-12-22 R1「過負荷で止めるのは Agent / Task の起動と subagent 内のツールだけ」:
    // main の Bash は列に並ばなくなったので、列に並ぶ操作は Agent に改めた（旧: "Bash"）。
    overloaded(p.path());
    let o = gate(p.path(), s.path(), "s1", "Agent", "b1");
    assert!(
        deny_reason(&o).is_some_and(|r| r.contains("順番待ち")),
        "{o:?}"
    );

    // 負荷 OK に戻れば、s2 は列に並ばず即 allow（列は過負荷の間の順序にだけ使う）。
    idle_one_slot(p.path());
    let o = gate(p.path(), s.path(), "s2", "Read", "r2");
    assert!(is_allow(&o), "{o:?}");

    // s1 は先頭なので列を通るが、台帳が満杯で deny。順番保持の旨が理由にある。
    let o = gate(p.path(), s.path(), "s1", "Agent", "t1");
    let r = deny_reason(&o).unwrap_or_else(|| panic!("s1 は台帳満杯で deny のはず: {o:?}"));
    assert!(
        r.contains("順番") && r.contains("保持"),
        "順番保持の旨: {r}"
    );

    // 負荷 OK なので s2 の Read は通る。Agent は s1 が先頭の列があるので末尾に並んで deny（R2）。
    let o = gate(p.path(), s.path(), "s2", "Read", "r2b");
    assert!(is_allow(&o), "s2/Read: {o:?}");
    let o = gate(p.path(), s.path(), "s2", "Agent", "t2");
    let r = deny_reason(&o).unwrap_or_else(|| panic!("s2/Agent は deny のはず: {o:?}"));
    // 裁定 2026-12-22 R2「平常負荷でも列が空でなければ、列にいない session の Agent / Task は末尾に
    // 並べて「前に N 人」で deny する（追い越さない）」: 旧期待値は「順番待ちではない」（台帳満杯の deny）。
    assert!(
        r.contains("順番待ち") && r.contains("前に 1 人"),
        "s2/Agent は s1 の後ろに並んで deny: {r}"
    );

    // s0 の slot を post で解放 → s1 が通り、続いて s2 も通る。
    let o = post_sync(p.path(), s.path(), "s0", "Agent", "t0");
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let o = gate(p.path(), s.path(), "s1", "Agent", "t1b");
    assert!(is_allow(&o), "s1 allow: {o:?}");
    let o = gate(p.path(), s.path(), "s2", "Read", "r2c");
    assert!(is_allow(&o), "s2 allow: {o:?}");
}

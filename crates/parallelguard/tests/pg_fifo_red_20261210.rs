//! RED(pg-fifo): セッション横断 FIFO 待ち行列（ユーザー裁定 2026-12-10「FIFOでqueueでいい」）。
//!
//! 過負荷で deny されたセッションは `PARALLELGUARD_STATE_DIR` 配下の共通キューに並び、
//! 負荷が戻ったあとは先頭のセッションだけが通る（早い者勝ちで飢えさせない）。
//!
//! 仕様の解釈（仕様で曖昧だった点・テスト作成者の選択）:
//! - 列ファイル名は仕様に無いので、壊れた状態ファイルのテストは「state dir（lib では queue dir）
//!   配下の全ファイルを壊す」ことで実装非依存にしている。ただし壊すのは enqueue 済みの
//!   ticket が存在する状態（= 列ファイルが実在する状態）にしてから。
//! - lib の期限切れ境界は仕様どおり `last_seen + ttl <= now` で除去（ちょうど ttl 経過で除去）。
//! - 空 key は `enqueue` だけ Err を固定する（`turn("")` / `remove("")` は仕様に無い）。
//! - バイナリの owner_pid は claude 祖先 or 0 で、テストからは制御できないので
//!   死んだ owner の回収はライブラリ層だけで観測する。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::queue::{Queue, Turn};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 200;
const T0: u64 = 1_000_000;

// ---------------------------------------------------------------- ライブラリ

fn me() -> u32 {
    std::process::id()
}

fn dead_pid() -> u32 {
    let mut c = Command::new("true").stdout(Stdio::null()).spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    pid
}

/// dir 配下の全ファイルを壊れた内容で上書きする。1 つも無ければ panic（前提の崩れを隠さない）。
fn corrupt_all_files(dir: &Path) -> usize {
    let mut n = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                std::fs::write(&p, "{not json \u{0}\u{1}").unwrap();
                n += 1;
            }
        }
    }
    assert!(n > 0, "壊す対象の状態ファイルが {dir:?} に存在しない");
    n
}

#[test]
fn enqueue_order_is_position() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    assert_eq!(q.enqueue("a", me(), T0).unwrap(), 0);
    assert_eq!(q.enqueue("b", me(), T0).unwrap(), 1);
    assert_eq!(q.enqueue("c", me(), T0).unwrap(), 2);
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Head);
    assert_eq!(q.turn("b", T0).unwrap(), Turn::Behind(1));
    assert_eq!(q.turn("c", T0).unwrap(), Turn::Behind(2));
}

#[test]
fn empty_queue_turn_is_empty() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Empty);
}

#[test]
fn unknown_key_in_nonempty_queue_is_absent() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    assert_eq!(q.turn("zzz", T0).unwrap(), Turn::Absent);
}

#[test]
fn duplicate_enqueue_keeps_position() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue("b", me(), T0).unwrap();
    assert_eq!(q.enqueue("a", me(), T0 + 1).unwrap(), 0);
    assert_eq!(q.enqueue("b", me(), T0 + 1).unwrap(), 1);
    assert_eq!(q.turn("a", T0 + 1).unwrap(), Turn::Head);
    assert_eq!(q.turn("b", T0 + 1).unwrap(), Turn::Behind(1));
}

#[test]
fn duplicate_enqueue_refreshes_last_seen() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path()).with_ttl(10);
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue("b", me(), T0 + 5).unwrap();
    q.enqueue("a", me(), T0 + 8).unwrap(); // a の last_seen を更新
                                           // T0+12: 更新なしなら a(T0+10) は失効、b(T0+15) は生存。更新ありなら両方生存。
    assert_eq!(q.turn("a", T0 + 12).unwrap(), Turn::Head);
    assert_eq!(q.turn("b", T0 + 12).unwrap(), Turn::Behind(1));
}

#[test]
fn remove_promotes_next_to_head() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue("b", me(), T0).unwrap();
    q.enqueue("c", me(), T0).unwrap();
    q.remove("a").unwrap();
    assert_eq!(q.turn("b", T0).unwrap(), Turn::Head);
    assert_eq!(q.turn("c", T0).unwrap(), Turn::Behind(1));
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Absent);
    q.remove("b").unwrap();
    q.remove("c").unwrap();
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Empty);
}

#[test]
fn remove_unknown_key_is_ok_and_harmless() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    q.remove("nobody").unwrap();
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Head);
}

#[test]
fn ttl_expiry_reclaims_head_and_boundary_is_inclusive() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path()).with_ttl(10);
    q.enqueue("a", me(), T0).unwrap();
    q.enqueue("b", me(), T0 + 5).unwrap();
    // ttl 手前: a は生きている
    assert_eq!(q.turn("a", T0 + 9).unwrap(), Turn::Head);
    // last_seen + ttl <= now で a は除去され b が先頭
    assert_eq!(q.turn("b", T0 + 10).unwrap(), Turn::Head);
    assert_eq!(q.turn("a", T0 + 10).unwrap(), Turn::Absent);
    // b も失効すると列は空
    assert_eq!(q.turn("b", T0 + 15).unwrap(), Turn::Empty);
}

#[test]
fn default_ttl_is_90_seconds() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    assert_eq!(q.turn("a", T0 + 89).unwrap(), Turn::Head);
    assert_eq!(q.turn("a", T0 + 90).unwrap(), Turn::Empty);
}

#[test]
fn dead_owner_ticket_is_reclaimed() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("dead", dead_pid(), T0).unwrap();
    q.enqueue("live", me(), T0).unwrap();
    assert_eq!(q.turn("live", T0).unwrap(), Turn::Head);
    assert_eq!(q.turn("dead", T0).unwrap(), Turn::Absent);
}

#[test]
fn dead_owner_alone_leaves_queue_empty() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("dead", dead_pid(), T0).unwrap();
    assert_eq!(q.turn("dead", T0).unwrap(), Turn::Empty);
}

#[test]
fn owner_pid_zero_is_reclaimed_by_ttl_only() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path()).with_ttl(10);
    q.enqueue("z", 0, T0).unwrap();
    assert_eq!(q.turn("z", T0 + 9).unwrap(), Turn::Head);
    assert_eq!(q.turn("z", T0 + 10).unwrap(), Turn::Empty);
}

#[test]
fn empty_key_is_rejected_and_not_queued() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    assert!(q.enqueue("", me(), T0).is_err());
    assert_eq!(q.turn("a", T0).unwrap(), Turn::Empty);
}

#[test]
fn corrupt_state_file_errs_on_enqueue_and_turn() {
    let d = tempfile::tempdir().unwrap();
    let q = Queue::new(d.path());
    q.enqueue("a", me(), T0).unwrap();
    corrupt_all_files(d.path());
    assert!(q.enqueue("b", me(), T0).is_err(), "enqueue は Err");
    assert!(q.turn("a", T0).is_err(), "turn は Err（空列扱いしない）");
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

// 裁定 2026-12-22（pg-subagent-only R1/R2）で期待値を改めた:
//  R1「過負荷で止めるのは Agent / Task の起動と subagent 内のツールだけ」: main の Bash / Read は
//     列に並ばず常に allow になったので、列を観測するこのテストの呼び出しは Agent に改めた（旧: Bash / Read）。
//  R2「先頭から順に通す」: 平常負荷でも列が空でなければ、先頭でない session の Agent は
//     「前に N 人」で deny する（旧: 負荷 OK なら先頭でなくても allow）。
#[test]
fn overload_deny_mentions_queue_and_retry() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    let o = gate(p.path(), s.path(), "s1", "Agent", "i1");
    assert_queue_deny(&o, "overload");
}

#[test]
fn fifo_order_is_observed_across_sessions() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    assert_queue_deny(&gate(p.path(), s.path(), "s1", "Agent", "i1"), "s1 過負荷");
    idle_proc(p.path());
    // 負荷 OK に戻っても、列に s1 がいる間は s2 は s1 の後ろ（R2: 追い越さない）。
    let o = gate(p.path(), s.path(), "s2", "Agent", "i2");
    assert_queue_deny(&o, "負荷 OK でも先頭でなければ deny");
    assert!(
        deny_reason(&o).is_some_and(|r| r.contains("前に 1 人")),
        "s1 の後ろ（前に 1 人）: {o:?}"
    );
    // s1 は先頭 -> 通る（ticket を消す）。
    let o = gate(p.path(), s.path(), "s1", "Agent", "i3");
    assert!(is_allow(&o), "s1 先頭は allow: {o:?}");
    // 次は s2。
    let o = gate(p.path(), s.path(), "s2", "Agent", "i4");
    assert!(is_allow(&o), "s2 が繰り上がって allow: {o:?}");
    // 列は空に戻り、新顔 s3 も即 allow。
    let o = gate(p.path(), s.path(), "s3", "Agent", "i5");
    assert!(is_allow(&o), "列が空に戻ったら即 allow: {o:?}");
}

#[test]
fn fifo_order_when_both_denied_under_overload() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    assert_queue_deny(&gate(p.path(), s.path(), "s1", "Agent", "i1"), "s1");
    assert_queue_deny(&gate(p.path(), s.path(), "s2", "Agent", "i2"), "s2");
    idle_proc(p.path());
    // 負荷 OK に戻っても、s2 が先に再試行したら先頭でないので deny（R2）。先頭の s1 から順に通る。
    let o = gate(p.path(), s.path(), "s2", "Agent", "i3");
    assert_queue_deny(&o, "s2 は先頭でない");
    assert!(
        deny_reason(&o).is_some_and(|r| r.contains("前に 1 人")),
        "s2 は s1 の後ろ（前に 1 人）: {o:?}"
    );
    assert!(is_allow(&gate(p.path(), s.path(), "s1", "Agent", "i4")));
    assert!(is_allow(&gate(p.path(), s.path(), "s2", "Agent", "i5")));
}

#[test]
fn empty_queue_and_idle_load_allows_immediately() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_proc(p.path());
    for (i, t) in ["Bash", "Read", "Edit", "Agent", "Task", "mcp__x__y"]
        .iter()
        .enumerate()
    {
        let o = gate(p.path(), s.path(), &format!("s{i}"), t, &format!("id{i}"));
        assert!(is_allow(&o), "{t}: {o:?}");
    }
}

#[test]
fn corrupt_queue_file_denies() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    assert_queue_deny(&gate(p.path(), s.path(), "s1", "Agent", "i1"), "並ぶ");
    corrupt_all_files(s.path());
    idle_proc(p.path());
    // 負荷 OK でも、列を判定できないので deny（空列＝通過とは読まない）。
    let o = gate(p.path(), s.path(), "s1", "Agent", "i2");
    assert!(deny_reason(&o).is_some(), "壊れた列は deny: {o:?}");
    let o = gate(p.path(), s.path(), "s9", "Agent", "i3");
    assert!(deny_reason(&o).is_some(), "他セッションも deny: {o:?}");
}

#[test]
fn empty_session_id_denies() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    idle_proc(p.path());
    let o = gate(p.path(), s.path(), "", "Agent", "i1");
    assert!(deny_reason(&o).is_some(), "session_id 空 (idle): {o:?}");
    overloaded_proc(p.path());
    let o = gate(p.path(), s.path(), "", "Agent", "i2");
    assert!(deny_reason(&o).is_some(), "session_id 空 (過負荷): {o:?}");
}

#[test]
fn queue_file_lives_under_state_dir() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    assert_queue_deny(&gate(p.path(), s.path(), "s1", "Agent", "i1"), "s1");
    // 全セッション共通: state dir 配下に何かが書かれている（セッション別ディレクトリは作らない）。
    let n = std::fs::read_dir(s.path()).unwrap().count();
    assert!(n > 0, "state dir 配下に列の状態が無い");
    assert!(
        !s.path().join("s1").exists(),
        "session_id 名のディレクトリを作ってはならない（列は全セッション共通）"
    );
}

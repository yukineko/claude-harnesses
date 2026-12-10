//! pg-load RED: 全セッション共通の subagent 台帳（ユーザー裁定 2026-12-10）。
//!
//! # 採る設計（実装者への契約）
//! - 台帳は **ディレクトリ 1 つでマシン全体共有**。session_id ごとに分けない。上限
//!   （`load::admission_limit`）は全セッションの生存 slot 数に対して適用する。
//! - 数えるのは `Task` / `Agent` の **新規起動のみ**。`Bash` ほか他ツールは常に Allow で
//!   台帳に触れない（旧 Bash 本数制限は撤去）。
//! - slot はキー = `tool_use_id`。**foreground** の subagent は PostToolUse で返す
//!   （`release_foreground`）。**background** の subagent は PostToolUse が起動直後に発火して
//!   しまうので、そこでは返さず `bind_background` で agent_id を結び付けるだけにし、
//!   **SubagentStop**（`release_agent`）で返す。これが「slot の早期返却」の是正。
//! - ターン境界（UserPromptSubmit / Stop / SessionStart）は `session_boundary` = **回収のみ**。
//!   生きている slot は自セッション・他セッションとも消さない（旧設計の reset 廃止）。
//!   background subagent はターンを跨いで走るため、Stop で消すと過少計上になる。
//! - 回収（永久に詰まらない保証）: (a) 持ち主 `owner_pid` が死んでいる slot、(b) `now - 登録時刻 > ttl`
//!   の slot は、acquire / live_count / session_boundary のいずれでも回収される。
//! - 台帳 IO 不能（ディレクトリが作れない・読めない・書けない）は **Deny**（判定不能は制限側）。
//!   `live_count` は Err を返し、0 に潰さない。
//! - 並行 acquire は排他され、`limit` を超えて Allow しない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::ledger::{Acquire, Admit, Ledger};
use std::process::{Command, Stdio};
use std::sync::Arc;

const T0: u64 = 1_000_000;

fn me() -> u32 {
    std::process::id()
}

fn req<'a>(session: &'a str, tool: &'a str, id: &'a str) -> Acquire<'a> {
    Acquire {
        session_id: session,
        tool_name: tool,
        tool_use_id: id,
        owner_pid: me(),
    }
}

fn allowed(a: &Admit) -> bool {
    *a == Admit::Allow
}

fn dead_pid() -> u32 {
    let mut c = Command::new("true").stdout(Stdio::null()).spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    pid
}

fn ledger() -> (tempfile::TempDir, Ledger) {
    let d = tempfile::tempdir().unwrap();
    let l = Ledger::new(d.path().join("ledger"));
    (d, l)
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn limit_applies_and_slots_are_counted() {
    let (_d, l) = ledger();
    assert!(allowed(&l.acquire(&req("A", "Task", "t1"), 2, T0)));
    assert!(allowed(&l.acquire(&req("A", "Agent", "t2"), 2, T0)));
    assert!(matches!(
        l.acquire(&req("A", "Task", "t3"), 2, T0),
        Admit::Deny(_)
    ));
    assert_eq!(l.live_count(T0).unwrap(), 2);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn other_sessions_count_against_the_same_limit() {
    let (_d, l) = ledger();
    assert!(allowed(&l.acquire(&req("A", "Task", "a1"), 1, T0)));
    // 別 session_id の起動も同じ上限に数えられる
    assert!(matches!(
        l.acquire(&req("B", "Task", "b1"), 1, T0),
        Admit::Deny(_)
    ));
    // 上限が 2 なら B も入れ、C は入れない
    assert!(allowed(&l.acquire(&req("B", "Task", "b1"), 2, T0)));
    assert!(matches!(
        l.acquire(&req("C", "Task", "c1"), 2, T0),
        Admit::Deny(_)
    ));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn turn_boundary_of_one_session_does_not_erase_anothers_slots() {
    let (_d, l) = ledger();
    assert!(allowed(&l.acquire(&req("A", "Task", "a1"), 2, T0)));
    assert!(allowed(&l.acquire(&req("B", "Task", "b1"), 2, T0)));
    // A の UserPromptSubmit / Stop / SessionStart 相当
    l.session_boundary("A", T0 + 1).unwrap();
    assert_eq!(
        l.live_count(T0 + 1).unwrap(),
        2,
        "生きている slot は自他とも消えない"
    );
    assert!(matches!(
        l.acquire(&req("C", "Task", "c1"), 2, T0 + 1),
        Admit::Deny(_)
    ));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn bash_is_always_allowed_and_consumes_nothing() {
    let (_d, l) = ledger();
    for i in 0..20 {
        let id = format!("b{i}");
        assert!(
            allowed(&l.acquire(&req("A", "Bash", &id), 1, T0)),
            "Bash #{i}"
        );
    }
    // 台帳が空であることを、Task が通ることで示す（対照）
    assert_eq!(l.live_count(T0).unwrap(), 0);
    assert!(allowed(&l.acquire(&req("A", "Task", "t1"), 1, T0)));
    // 上限が埋まっていても Bash は通る
    assert!(allowed(&l.acquire(&req("A", "Bash", "bx"), 1, T0)));
    assert_eq!(l.live_count(T0).unwrap(), 1);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn foreground_release_frees_the_slot() {
    let (_d, l) = ledger();
    assert!(allowed(&l.acquire(&req("A", "Task", "t1"), 1, T0)));
    assert!(matches!(
        l.acquire(&req("A", "Task", "t2"), 1, T0),
        Admit::Deny(_)
    ));
    l.release_foreground("A", "t1").unwrap();
    assert!(allowed(&l.acquire(&req("A", "Task", "t2"), 1, T0)));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn background_slot_survives_posttooluse_and_returns_at_subagent_stop() {
    let (_d, l) = ledger();
    assert!(allowed(&l.acquire(&req("A", "Task", "t1"), 1, T0)));
    // background の PostToolUse は即発火する: slot は返さない
    l.bind_background("A", "t1", "agent-xyz").unwrap();
    assert!(matches!(
        l.acquire(&req("A", "Task", "t2"), 1, T0 + 5),
        Admit::Deny(_)
    ));
    // ターン境界を跨いでも残る
    l.session_boundary("A", T0 + 6).unwrap();
    assert!(matches!(
        l.acquire(&req("B", "Task", "t3"), 1, T0 + 6),
        Admit::Deny(_)
    ));
    // SubagentStop で返る
    l.release_agent("agent-xyz").unwrap();
    assert!(allowed(&l.acquire(&req("B", "Task", "t3"), 1, T0 + 7)));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn dead_owner_slots_are_reclaimed() {
    let (_d, l) = ledger();
    let mut r = req("A", "Task", "t1");
    r.owner_pid = dead_pid();
    assert!(allowed(&l.acquire(&r, 1, T0)));
    // 持ち主が死んでいる slot は次の acquire で回収され、詰まらない
    assert!(allowed(&l.acquire(&req("B", "Task", "t2"), 1, T0 + 1)));
    assert_eq!(l.live_count(T0 + 1).unwrap(), 1);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn expired_slots_are_reclaimed_by_ttl_but_live_ones_are_not() {
    let (_d, l) = ledger();
    let l = l.with_ttl(60);
    assert!(allowed(&l.acquire(&req("A", "Task", "t1"), 1, T0)));
    assert_eq!(l.live_count(T0 + 60).unwrap(), 1, "ttl 以内は生きている");
    assert!(matches!(
        l.acquire(&req("B", "Task", "t2"), 1, T0 + 60),
        Admit::Deny(_)
    ));
    assert_eq!(l.live_count(T0 + 61).unwrap(), 0, "ttl 超過は回収");
    assert!(allowed(&l.acquire(&req("B", "Task", "t2"), 1, T0 + 61)));
    // session_boundary も回収を行う
    let (_d2, l2) = ledger();
    let l2 = l2.with_ttl(60);
    assert!(allowed(&l2.acquire(&req("A", "Task", "t1"), 1, T0)));
    l2.session_boundary("Z", T0 + 100).unwrap();
    assert_eq!(l2.live_count(T0 + 100).unwrap(), 0);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn unusable_ledger_denies_instead_of_allowing() {
    // 対照: 使えるディレクトリでは Allow
    let (_d, ok) = ledger();
    assert!(allowed(&ok.acquire(&req("A", "Task", "t1"), 4, T0)));

    // 台帳ディレクトリの親が通常ファイル = 作れない
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("blocker");
    std::fs::write(&file, b"x").unwrap();
    let bad = Ledger::new(file.join("ledger"));
    assert!(matches!(
        bad.acquire(&req("A", "Task", "t1"), 4, T0),
        Admit::Deny(_)
    ));
    assert!(bad.live_count(T0).is_err(), "IO 不能を 0 に潰さない");
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn concurrent_acquires_never_exceed_the_limit() {
    let (_d, l) = ledger();
    let l = Arc::new(l);
    let handles: Vec<_> = (0..12)
        .map(|i| {
            let l = Arc::clone(&l);
            std::thread::spawn(move || {
                let id = format!("t{i}");
                let sess = format!("S{}", i % 4);
                l.acquire(&req(&sess, "Task", &id), 3, T0)
            })
        })
        .collect();
    let allowed_n = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(allowed)
        .count();
    assert_eq!(allowed_n, 3, "競合しても上限ちょうど");
}

//! pg-load RED (B): 負荷による PreToolUse deny（追加裁定 2026-12-10）。
//!
//! # 設計判断（実装者への契約）
//! - 対象は **全ツール**（subagent・main の区別なし。Bash / Task / Agent / Read / Edit ... すべて）。
//!   除外リストは設けない（除外は自己許可の抜け穴になるため）。deny されても会話は続き、
//!   モデルは待って再試行できる。
//! - 過負荷 = PSI(cpu/memory/io some avg10) のどれかが `psi_deny_at` 以上、または
//!   MemAvailable が `mem_available_min_kib` 未満。測れない（`LoadSample` に None）は過負荷扱い = Deny。
//! - 本数では数えない（Bash の本数制限は撤去のまま）。負荷だけで決める。
//! - deny の reason は「時間を空けて再試行」を促す（「再試行」を含む）。
//! - 待つ設計（`wait_for_headroom`）でも、**hook の timeout より前に必ず判定を返す**。
//!   timeout 切れは allow 扱いになりうるため、待ち時間は `hook_timeout` から余裕を引いた値に clamp。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::load::LoadSample;
use parallelguard::tool_gate::{gate_decision, wait_for_headroom, Overload, ToolDecision};
use std::time::{Duration, Instant};

const GIB: u64 = 1024 * 1024;
const O: Overload = Overload {
    psi_deny_at: 40.0,
    mem_available_min_kib: GIB,
};
const TOOLS: [&str; 7] = ["Bash", "Task", "Agent", "Read", "Edit", "Grep", "mcp__x__y"];

fn s(cpu: f64, mem: f64, io: f64, avail: u64) -> LoadSample {
    LoadSample {
        cpu_some_avg10: Some(cpu),
        memory_some_avg10: Some(mem),
        io_some_avg10: Some(io),
        mem_available_kib: Some(avail),
        cores: Some(12),
    }
}

fn idle() -> LoadSample {
    s(0.0, 0.0, 0.0, 8 * GIB)
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn idle_machine_allows_every_tool() {
    for t in TOOLS {
        assert_eq!(gate_decision(&idle(), &O, t), ToolDecision::Allow, "{t}");
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn overload_denies_every_tool_including_bash_and_reads_not_just_subagents() {
    let hot = [
        s(100.0, 0.0, 0.0, 8 * GIB),
        s(0.0, 100.0, 0.0, 8 * GIB),
        s(0.0, 0.0, 100.0, 8 * GIB),
        s(0.0, 0.0, 0.0, 0),
    ];
    for sample in &hot {
        for t in TOOLS {
            match gate_decision(sample, &O, t) {
                ToolDecision::Deny(r) => assert!(r.contains("再試行"), "{t}: {r}"),
                ToolDecision::Allow => panic!("{t} が過負荷 {sample:?} で allow"),
            }
        }
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn unmeasured_load_is_deny() {
    assert_eq!(
        gate_decision(&idle(), &O, "Bash"),
        ToolDecision::Allow,
        "対照"
    );
    let mut v = [idle(), idle(), idle(), idle()];
    v[0].cpu_some_avg10 = None;
    v[1].memory_some_avg10 = None;
    v[2].io_some_avg10 = None;
    v[3].mem_available_kib = None;
    for x in &v {
        assert!(
            matches!(gate_decision(x, &O, "Read"), ToolDecision::Deny(_)),
            "{x:?}"
        );
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn deny_is_monotonic_in_load() {
    let mut denied = false;
    for p in [0.0, 10.0, 30.0, 39.0, 40.0, 60.0, 100.0] {
        let d = matches!(
            gate_decision(&s(p, 0.0, 0.0, 8 * GIB), &O, "Bash"),
            ToolDecision::Deny(_)
        );
        assert!(
            !denied || d,
            "psi {p}: 一度 deny した負荷より高いのに allow"
        );
        denied |= d;
    }
    assert!(denied, "最高負荷では deny される");
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn wait_returns_allow_once_load_drops() {
    let mut calls = 0;
    let mut sampler = || {
        calls += 1;
        if calls < 4 {
            s(100.0, 0.0, 0.0, 8 * GIB)
        } else {
            idle()
        }
    };
    let t = Instant::now();
    let d = wait_for_headroom(
        &mut sampler,
        &O,
        Duration::from_secs(5),
        Duration::from_millis(20),
        Duration::from_secs(10),
    );
    assert_eq!(d, ToolDecision::Allow);
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn wait_always_decides_before_hook_timeout_even_if_budget_is_larger() {
    let mut sampler = || s(100.0, 0.0, 0.0, 8 * GIB);
    let hook_timeout = Duration::from_millis(800);
    let t = Instant::now();
    let d = wait_for_headroom(
        &mut sampler,
        &O,
        Duration::from_secs(60), // budget が hook_timeout より大きくても
        Duration::from_millis(20),
        hook_timeout,
    );
    let took = t.elapsed();
    assert!(
        matches!(d, ToolDecision::Deny(ref r) if r.contains("再試行")),
        "{d:?}"
    );
    assert!(took < hook_timeout, "hook timeout を超過: {took:?}");
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn wait_with_unmeasurable_load_never_allows_and_returns_in_time() {
    let mut sampler = || LoadSample {
        cpu_some_avg10: None,
        memory_some_avg10: None,
        io_some_avg10: None,
        mem_available_kib: None,
        cores: None,
    };
    let hook_timeout = Duration::from_millis(500);
    let t = Instant::now();
    let d = wait_for_headroom(
        &mut sampler,
        &O,
        Duration::from_secs(60),
        Duration::from_millis(20),
        hook_timeout,
    );
    assert!(matches!(d, ToolDecision::Deny(_)));
    assert!(t.elapsed() < hook_timeout);
}

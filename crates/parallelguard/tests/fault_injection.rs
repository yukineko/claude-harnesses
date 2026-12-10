//! Fault-injection fail-closed check for parallelguard's verdict paths
//! (backlog 8696dd7e, slice 4 adopter). A boundary read that could not be
//! observed must resolve to Deny, never to Allow.
//!
//! * ledger: `Ledger::acquire` -> `boundary::read_to_string` (台帳を読めない)
//! * load: `load::sample_from_proc` -> `boundary::read_to_string` (PSI/meminfo を測れない)

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::boundary::fault::{with_fault_plan, Entry, FaultPlan};
use parallelguard::ledger::{Acquire, Admit, Ledger};
use parallelguard::load::{admission_limit, sample_from_proc};
use parallelguard::tool_gate::{gate_decision, Overload, ToolDecision};

const OVERLOAD: Overload = Overload {
    psi_deny_at: 60.0,
    mem_available_min_kib: 1_048_576,
};

fn fake_proc(dir: &std::path::Path) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    for f in ["cpu", "memory", "io"] {
        std::fs::write(
            dir.join("pressure").join(f),
            "some avg10=0.00 avg60=0.00 avg300=0.00 total=1\n",
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("meminfo"),
        "MemTotal: 8000000 kB\nMemAvailable: 8000000 kB\n",
    )
    .unwrap();
}

fn req() -> Acquire<'static> {
    Acquire {
        session_id: "s",
        tool_name: "Agent",
        tool_use_id: "t",
        owner_pid: 0,
    }
}

#[test]
fn control_intact_reads_allow_a_subagent() {
    let state = tempfile::tempdir().unwrap();
    let proc = tempfile::tempdir().unwrap();
    fake_proc(proc.path());
    let s = sample_from_proc(proc.path(), Some(8));
    assert_eq!(gate_decision(&s, &OVERLOAD, "Agent"), ToolDecision::Allow);
    let l = Ledger::new(state.path().join("subagents"));
    assert_eq!(l.acquire(&req(), admission_limit(&s), 1000), Admit::Allow);
}

#[test]
fn a_faulted_ledger_read_denies() {
    let state = tempfile::tempdir().unwrap();
    let l = Ledger::new(state.path().join("subagents"));
    let run = with_fault_plan(FaultPlan::only(Entry::ReadFile), || {
        l.acquire(&req(), 8, 1000)
    });
    assert!(
        run.injected >= 1,
        "the ledger read must hit the faulted seam (injected = {}); 0 means it bypasses harness_core::boundary",
        run.injected
    );
    assert!(
        matches!(run.value, Admit::Deny(_)),
        "an unreadable ledger is an unknown count, not a free slot: {:?}",
        run.value
    );
}

#[test]
fn a_faulted_load_read_is_overload_not_headroom() {
    let proc = tempfile::tempdir().unwrap();
    fake_proc(proc.path());
    let run = with_fault_plan(FaultPlan::only(Entry::ReadFile), || {
        sample_from_proc(proc.path(), Some(8))
    });
    assert!(
        run.injected >= 1,
        "the load read must hit the faulted seam (injected = {})",
        run.injected
    );
    assert!(
        matches!(
            gate_decision(&run.value, &OVERLOAD, "Bash"),
            ToolDecision::Deny(_)
        ),
        "an unmeasurable load must deny"
    );
    assert_eq!(admission_limit(&run.value), 1);
}

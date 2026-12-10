//! pg-load RED (C): freeze/deny でも高負荷が続くときの「退避 → kill」（追加裁定 2026-12-10、
//! ユーザー原文「pauseだけでは止められないならdistillしてkillでいい」）。
//!
//! # 設計（実装者への契約）
//! - 判定 `should_escalate` は純関数: 窓内の全サンプルが **観測された** 高負荷で、窓が
//!   `sustained_secs` を覆い、サンプル数 `min_samples` 以上。一瞬の山・途中で下がった
//!   （freeze が効いた）履歴・None（未観測）を含む窓では false。
//! - 順序の不変条件: **退避ノートの書き込みが成功する前には kill しない**。ノート失敗 →
//!   kill せず `NoteFailedNotKilled`（退避なし kill をするかは人間の判断待ち。ここでは固定しない
//!   のではなく「kill しない」側で固定する）。
//! - 対象選択は `Selector`（プラガブル）。選び方は固定しない。範囲外 index でも panic しない。
//! - 退避ノートは決定論的（LLM 不使用）。同じ入力 → 同じ内容。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::escalation::{
    default_selector, escalate_if_needed, pick_target, should_escalate, write_rescue_note,
    Candidate, CandidateKind, EscalationPolicy, Outcome, RescueSnapshot,
};
use std::cell::RefCell;
use std::io;

const P: EscalationPolicy = EscalationPolicy {
    high_at: 50.0,
    sustained_secs: 60,
    min_samples: 4,
};

fn hist(pts: &[(u64, f64)]) -> Vec<(u64, Option<f64>)> {
    pts.iter().map(|&(t, v)| (t, Some(v))).collect()
}

fn sustained() -> Vec<(u64, Option<f64>)> {
    hist(&[(0, 90.0), (20, 80.0), (40, 95.0), (60, 70.0)])
}

fn cands() -> Vec<Candidate> {
    vec![
        Candidate {
            pid: 101,
            kind: CandidateKind::BuildScope,
            label: "build".into(),
        },
        Candidate {
            pid: 202,
            kind: CandidateKind::ClaudeSession,
            label: "session".into(),
        },
    ]
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn sustained_high_load_escalates() {
    assert!(should_escalate(&sustained(), &P));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn momentary_spike_does_not_escalate() {
    assert!(should_escalate(&sustained(), &P), "対照");
    // 1 点だけの山
    assert!(!should_escalate(&hist(&[(60, 99.0)]), &P));
    // 直近だけ高い（窓を覆っていない）
    assert!(!should_escalate(
        &hist(&[(0, 5.0), (30, 5.0), (50, 99.0), (60, 99.0)]),
        &P
    ));
    // 窓を覆っているがサンプル数が足りない
    assert!(!should_escalate(&hist(&[(0, 99.0), (60, 99.0)]), &P));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn load_that_dipped_below_threshold_in_window_does_not_escalate() {
    assert!(should_escalate(&sustained(), &P), "対照");
    let dipped = hist(&[(0, 90.0), (20, 80.0), (40, 10.0), (60, 95.0)]);
    assert!(
        !should_escalate(&dipped, &P),
        "freeze で一度収まったなら kill しない"
    );
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn unobserved_samples_never_justify_a_kill() {
    assert!(should_escalate(&sustained(), &P), "対照");
    let mut h = sustained();
    h[2].1 = None;
    assert!(!should_escalate(&h, &P));
    assert!(!should_escalate(&[], &P));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn old_history_outside_window_is_ignored() {
    // 窓の外（古い）に低い値があっても、窓内が持続高負荷なら発火
    let mut h = hist(&[(0, 1.0)]);
    h.extend(hist(&[(100, 90.0), (120, 80.0), (140, 95.0), (160, 70.0)]));
    assert!(should_escalate(&h, &P));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn pick_target_delegates_to_selector_and_survives_bad_choices() {
    let c = cands();
    let first = |_: &[Candidate]| Some(0usize);
    let last = |cs: &[Candidate]| Some(cs.len() - 1);
    assert_eq!(pick_target(&c, &first).unwrap().pid, 101);
    assert_eq!(pick_target(&c, &last).unwrap().pid, 202);
    assert!(pick_target(&c, &|_: &[Candidate]| Some(99)).is_none());
    assert!(pick_target(&c, &|_: &[Candidate]| None).is_none());
    assert!(pick_target(&[], &first).is_none());
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn note_is_written_before_kill_in_that_order() {
    let log = RefCell::new(Vec::<String>::new());
    let mut note = |c: &Candidate| {
        log.borrow_mut().push(format!("note:{}", c.pid));
        Ok(())
    };
    let mut kill = |c: &Candidate| {
        log.borrow_mut().push(format!("kill:{}", c.pid));
        Ok(())
    };
    let out = escalate_if_needed(
        &sustained(),
        &P,
        &cands(),
        &|_| Some(1),
        &mut note,
        &mut kill,
    );
    assert_eq!(out, Outcome::Killed(202));
    assert_eq!(*log.borrow(), ["note:202", "kill:202"]);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn failed_note_means_no_kill() {
    let killed = RefCell::new(false);
    let mut note = |_: &Candidate| Err(io::Error::other("disk full"));
    let mut kill = |_: &Candidate| {
        *killed.borrow_mut() = true;
        Ok(())
    };
    let out = escalate_if_needed(
        &sustained(),
        &P,
        &cands(),
        &|_| Some(0),
        &mut note,
        &mut kill,
    );
    assert!(
        matches!(out, Outcome::NoteFailedNotKilled(ref m) if m.contains("disk full")),
        "{out:?}"
    );
    assert!(!*killed.borrow(), "退避に失敗したら kill しない");
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn no_escalation_means_neither_note_nor_kill() {
    let calls = RefCell::new(0);
    let mut note = |_: &Candidate| {
        *calls.borrow_mut() += 1;
        Ok(())
    };
    let mut kill = |_: &Candidate| {
        *calls.borrow_mut() += 1;
        Ok(())
    };
    // 対照: 持続高負荷なら呼ばれる
    let o = escalate_if_needed(
        &sustained(),
        &P,
        &cands(),
        &|_| Some(0),
        &mut note,
        &mut kill,
    );
    assert_eq!(o, Outcome::Killed(101));
    *calls.borrow_mut() = 0;
    let spike = hist(&[(60, 99.0)]);
    let out = escalate_if_needed(&spike, &P, &cands(), &|_| Some(0), &mut note, &mut kill);
    assert_eq!(out, Outcome::NotNeeded);
    assert_eq!(*calls.borrow(), 0);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn no_target_means_no_kill() {
    let mut note = |_: &Candidate| Ok(());
    let mut kill = |_: &Candidate| -> io::Result<()> { panic!("kill されてはいけない") };
    let out = escalate_if_needed(&sustained(), &P, &cands(), &|_| None, &mut note, &mut kill);
    assert_eq!(out, Outcome::NoTarget);
}

fn snap() -> RescueSnapshot {
    RescueSnapshot {
        session_id: "sess-123".into(),
        target_label: "build".into(),
        cwd: "/work/x".into(),
        taken_at: 1_700_000_000,
        pressure_history: vec![(0, 90.0), (60, 95.0)],
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn rescue_note_is_written_deterministically() {
    let d = tempfile::tempdir().unwrap();
    let p1 = write_rescue_note(d.path(), &snap()).unwrap();
    let body1 = std::fs::read_to_string(&p1).unwrap();
    assert!(
        body1.contains("sess-123") && body1.contains("build"),
        "{body1}"
    );
    assert!(p1.starts_with(d.path()));
    let d2 = tempfile::tempdir().unwrap();
    let p2 = write_rescue_note(d2.path(), &snap()).unwrap();
    assert_eq!(
        body1,
        std::fs::read_to_string(p2).unwrap(),
        "同じ入力は同じ内容"
    );
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn rescue_note_to_unwritable_dir_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let blocker = d.path().join("f");
    std::fs::write(&blocker, b"x").unwrap();
    assert!(write_rescue_note(&blocker.join("sub"), &snap()).is_err());
}

fn kind_of(c: &[Candidate], i: Option<usize>) -> Option<CandidateKind> {
    i.and_then(|i| c.get(i)).map(|c| c.kind)
}

fn cand(pid: u32, kind: CandidateKind) -> Candidate {
    Candidate {
        pid,
        kind,
        label: format!("c{pid}"),
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn default_selector_prefers_build_scope_whenever_present() {
    use CandidateKind::{BuildScope as B, ClaudeSession as S};
    let orders: [Vec<Candidate>; 4] = [
        vec![cand(1, B), cand(2, S)],
        vec![cand(2, S), cand(1, B)],
        vec![cand(2, S), cand(3, S), cand(1, B), cand(4, B)],
        vec![cand(1, B)],
    ];
    for c in &orders {
        assert_eq!(kind_of(c, default_selector(c)), Some(B), "{c:?}");
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn default_selector_picks_session_only_when_no_build_scope() {
    use CandidateKind::{BuildScope as B, ClaudeSession as S};
    let c = vec![cand(2, S), cand(3, S)];
    assert_eq!(kind_of(&c, default_selector(&c)), Some(S));
    // 対照: BuildScope が混ざれば session は選ばれない
    let mixed = vec![cand(2, S), cand(1, B)];
    assert_eq!(kind_of(&mixed, default_selector(&mixed)), Some(B));
    assert_eq!(default_selector(&[]), None);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn two_stage_escalation_kills_build_first_then_session_if_load_persists() {
    use CandidateKind::{BuildScope as B, ClaudeSession as S};
    let log = RefCell::new(Vec::<u32>::new());
    let mut note = |_: &Candidate| Ok(());
    let mut kill = |c: &Candidate| {
        log.borrow_mut().push(c.pid);
        Ok(())
    };
    let all = vec![cand(1, B), cand(2, S)];
    // 1 段目: build が先
    let o1 = escalate_if_needed(
        &sustained(),
        &P,
        &all,
        &default_selector,
        &mut note,
        &mut kill,
    );
    assert_eq!(o1, Outcome::Killed(1));
    // build は死んだ。高負荷が（新しい窓でも）続く → 2 段目で session
    let later: Vec<(u64, Option<f64>)> =
        hist(&[(100, 90.0), (120, 80.0), (140, 95.0), (160, 70.0)]);
    let remaining = vec![cand(2, S)];
    let o2 = escalate_if_needed(
        &later,
        &P,
        &remaining,
        &default_selector,
        &mut note,
        &mut kill,
    );
    assert_eq!(o2, Outcome::Killed(2));
    assert_eq!(*log.borrow(), [1, 2]);
    // build kill で負荷が収まった（窓内に低い値）なら session は kill しない
    let recovered = hist(&[(100, 90.0), (120, 5.0), (140, 95.0), (160, 70.0)]);
    let o3 = escalate_if_needed(
        &recovered,
        &P,
        &remaining,
        &default_selector,
        &mut note,
        &mut kill,
    );
    assert_eq!(o3, Outcome::NotNeeded);
    assert_eq!(*log.borrow(), [1, 2], "収まったなら追加 kill なし");
}

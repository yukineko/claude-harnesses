//! disk governor: L1 -> L2 -> L3 -> L4 のエスカレーション、停止状態の観測、起動の単一化。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod disk_common;

use std::fs;

use disk_common::*;
use harness_core::verdict::Determination;
use parallelguard::disk::*;

const KB400: usize = 400_000;
const MB4: usize = 4_000_000;

fn contains(events: &[Event], pred: impl Fn(&Event) -> bool) -> Option<usize> {
    events.iter().position(pred)
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn l1_sufficient_stops_there_without_pause_or_deeper_cleanup() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let dirty = w.add_worktree("w-dirty");
    let live = w.add_worktree("w-live");
    fs::write(dirty.join("a.txt"), "DIRTY\n").unwrap();
    for p in [&merged, &dirty, &live] {
        w.write_target(p, KB400);
    }
    let mut ctx = Ctx::new(&w);
    ctx.live = Live::paths(vec![live.join("src")]);
    ctx.sim.set_free(1_000);

    let rep = run_governor(&w.paths(), &cfg(1_001, 10), &ctx.ports());

    assert!(!merged.exists(), "control: L1 の片付けは実行された");
    assert_eq!(rep.reached, Level::L1);
    assert!(!rep.halted);
    assert_eq!(ctx.pauser.count("pause"), 0, "L1 で足りたのに pause した");
    assert!(
        live.join("target").exists(),
        "稼働中の target/ は L3 まで消さない"
    );
    assert!(dirty.join("a.txt").exists());
    assert_eq!(
        fs::read_dir(&w.salvage_dir).unwrap().count(),
        0,
        "L1 で salvage は不要"
    );
    assert_eq!(read_state(&w.state), Determination::known(GovState::Idle));
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn plans_are_nested_l1_within_l2_within_l3_and_l3_reaches_live_targets() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let live = w.add_worktree("w-live");
    let dirty = w.add_worktree("w-dirty");
    fs::write(dirty.join("a.txt"), "DIRTY\n").unwrap();
    for p in [&merged, &live, &dirty] {
        w.write_target(p, KB400);
    }
    let mut ctx = Ctx::new(&w);
    ctx.live = Live::paths(vec![live.join("src")]);
    let (p1, p2, p3) = (
        plan_cleanup(&w.paths(), &ctx.ports(), Level::L1),
        plan_cleanup(&w.paths(), &ctx.ports(), Level::L2),
        plan_cleanup(&w.paths(), &ctx.ports(), Level::L3),
    );
    let tgts = |p: &Plan| p.items.iter().map(|i| i.target.clone()).collect::<Vec<_>>();
    assert!(!tgts(&p1).is_empty(), "前提: L1 に候補がある");
    for t in tgts(&p1) {
        assert!(tgts(&p2).contains(&t), "L1 の候補が L2 に無い: {t:?}");
    }
    for t in tgts(&p2) {
        assert!(tgts(&p3).contains(&t), "L2 の候補が L3 に無い: {t:?}");
    }
    assert!(!tgts(&p2).contains(&Target::WorktreeTarget(live.clone())));
    assert!(tgts(&p3).contains(&Target::WorktreeTarget(live.clone())));
    let d3 = p3
        .items
        .iter()
        .find(|i| i.target == Target::Worktree(dirty.clone()))
        .expect("L3 は dirty worktree を salvage 付きで候補にする");
    assert!(d3.salvage);
    assert!(!tgts(&p1).contains(&Target::Worktree(dirty)));
    assert!(p1.items.iter().all(|i| !i.reason.is_empty()));
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn l2_pauses_before_any_l3_deletion_then_resumes_once_recovered() {
    let w = World::new();
    let merged = w.add_worktree("w-merged"); // L1 で 400KB
    let live = w.add_worktree("w-live"); // L3 でのみ 4MB
    w.write_target(&merged, KB400);
    w.write_target(&live, MB4);
    let mut ctx = Ctx::new(&w);
    ctx.live = Live::paths(vec![live.join("src")]);
    ctx.sim.set_free(100);
    // L1 後 ~400KB < t2(2MB)、L3 後 ~4.4MB >= t1(3MB)
    let rep = run_governor(&w.paths(), &cfg(3_000_000, 2_000_000), &ctx.ports());

    assert_eq!(rep.reached, Level::L3);
    assert!(!rep.halted);
    let paused = contains(&rep.events, |e| *e == Event::Paused).expect("L2 で pause していない");
    let live_del = contains(
        &rep.events,
        |e| matches!(e, Event::Deleted { target: Target::WorktreeTarget(p), .. } if *p == live),
    )
    .expect("L3 で稼働中 target/ を消していない");
    let resumed =
        contains(&rep.events, |e| *e == Event::Resumed).expect("回復後に resume していない");
    assert!(paused < live_del, "pause より前に稼働中の物を消した");
    assert!(live_del < resumed);
    assert!(!ctx.pauser.is_paused());
    assert_eq!(read_state(&w.state), Determination::known(GovState::Idle));
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn l4_halts_stays_paused_and_reports_what_was_deleted_kept_and_why() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let dirty = w.add_worktree("w-dirty");
    fs::write(dirty.join("a.txt"), "DIRTY\n").unwrap();
    w.write_target(&merged, KB400);
    let mut ctx = Ctx::new(&w);
    ctx.salvage = Box::new(FailingSalvage); // dirty は消せず残る
    ctx.sim.set_free(10);
    let c = cfg(900_000_000, 800_000_000);

    let rep = run_governor(&w.paths(), &c, &ctx.ports());

    assert_eq!(rep.reached, Level::L4);
    assert!(rep.halted);
    assert!(rep.events.contains(&Event::Halted));
    assert!(ctx.pauser.is_paused(), "止まっているはずが resume された");
    assert_eq!(ctx.pauser.count("resume"), 0);
    assert_eq!(read_state(&w.state), Determination::known(GovState::Halted));
    match deny_reason_if_halted(&w.state) {
        Determination::Known(Some(r)) => assert!(!r.is_empty()),
        other => panic!("halted なのに PreToolUse が deny を返さない: {other:?}"),
    }
    let text = rep.render();
    assert!(
        text.contains(&merged.display().to_string()),
        "消したものが報告に無い"
    );
    assert!(
        text.contains(&dirty.display().to_string()),
        "残したものが報告に無い"
    );
    assert!(
        text.contains("800000000"),
        "足りない理由（閾値）が報告に無い"
    );
    let Determination::Known(free) = rep.final_free else {
        panic!("fixture probe は測れる: {:?}", rep.final_free)
    };
    assert!(text.contains(&free.to_string()), "現在の空きが報告に無い");
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn halt_persists_across_runs_while_space_is_still_short() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    w.write_target(&merged, KB400);
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);
    let c = unreachable_cfg();
    let first = run_governor(&w.paths(), &c, &ctx.ports());
    assert!(first.halted, "前提: 1 回目で停止");

    let second = run_governor(&w.paths(), &c, &ctx.ports());

    assert!(second.halted);
    assert_eq!(read_state(&w.state), Determination::known(GovState::Halted));
    assert_eq!(
        ctx.pauser.count("resume"),
        0,
        "空きが足りないまま自動 resume した"
    );
}

#[test]
#[ignore = "RED(disk-gov): deny_reason_if_halted is a stub that always returns Known(None)"]
fn deny_check_is_fail_closed_on_corrupt_state_and_quiet_when_idle() {
    let w = World::new();
    assert_eq!(deny_reason_if_halted(&w.state), Determination::known(None));
    // 実際に状態を書かせてから（ファイル名は実装が決める）、監査ログ以外を全部壊す。
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);
    run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());
    let mut corrupted = 0;
    for e in fs::read_dir(&w.state).unwrap().flatten() {
        if e.path().is_file() && e.path() != audit_log_path(&w.state) {
            fs::write(e.path(), "\u{0}garbage{{{").unwrap();
            corrupted += 1;
        }
    }
    assert!(corrupted > 0, "状態ファイルが state_dir に書かれていない");
    assert!(
        matches!(
            deny_reason_if_halted(&w.state),
            Determination::Undetermined(_)
        ),
        "壊れた状態を「止まっていない」と読んだ"
    );
    assert!(matches!(
        read_state(&w.state),
        Determination::Undetermined(_)
    ));
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn unmeasurable_free_is_not_sufficient_and_only_safe_cleanup_runs() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let dirty = w.add_worktree("w-dirty");
    fs::write(dirty.join("a.txt"), "DIRTY\n").unwrap();
    w.write_target(&merged, KB400);
    w.write_target(&dirty, KB400);
    let ctx = Ctx::new(&w);
    let probe = FixedProbe(
        [(
            std::path::PathBuf::from("/sim"),
            Determination::undetermined("df failed"),
        )]
        .into_iter()
        .collect(),
    );
    let ports = Ports {
        probe: &probe,
        ..ctx.ports()
    };

    let rep = run_governor(&w.paths(), &cfg(1_001, 10), &ports);

    assert!(matches!(rep.initial_free, Determination::Undetermined(_)));
    assert!(rep.reached >= Level::L1, "測れないのに「足りている」扱い");
    assert!(!merged.exists(), "control: L1 の安全な片付けは行う");
    assert!(
        dirty.join("a.txt").exists(),
        "測れない状態で踏み込んだ削除（L3）をした"
    );
    assert_eq!(fs::read_dir(&w.salvage_dir).unwrap().count(), 0);
}

#[test]
#[ignore = "RED(disk-gov): run_governor is a stub that reports Ok and does nothing"]
fn pause_failure_halts_without_l3_deletions() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let live = w.add_worktree("w-live");
    w.write_target(&merged, KB400);
    w.write_target(&live, KB400);
    let mut ctx = Ctx::new(&w);
    ctx.pauser.fail = true;
    ctx.live = Live::paths(vec![live.join("src")]);
    ctx.sim.set_free(10);

    let rep = run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    assert!(!merged.exists(), "control: L1 は pause 不要で実行される");
    assert!(
        rep.events
            .iter()
            .any(|e| matches!(e, Event::PauseFailed(_))),
        "pause 失敗が記録されていない"
    );
    assert!(
        rep.halted,
        "build を止められないまま踏み込まず、報告して止まる"
    );
    assert!(
        live.join("target").exists(),
        "build が走り続けうるのに稼働中 worktree の target/ を消した"
    );
}

#[test]
#[ignore = "RED(disk-gov): try_lock is a stub that always returns Known(None)"]
fn governor_lock_is_single_flight_and_undetermined_when_unusable() {
    let w = World::new();
    let first = try_lock(&w.state);
    let guard = match first {
        Determination::Known(Some(g)) => g,
        other => panic!("空いているのにロックが取れない: {other:?}"),
    };
    assert!(
        matches!(try_lock(&w.state), Determination::Known(None)),
        "保持中に 2 つ目が取れた（多重起動）"
    );
    drop(guard);
    assert!(
        matches!(try_lock(&w.state), Determination::Known(Some(_))),
        "drop 後に解放されない"
    );
    // state_dir がファイルの下 = ロック機構が使えない。
    let blocker = w.tmp.path().join("file");
    fs::write(&blocker, "x").unwrap();
    assert!(
        matches!(
            try_lock(&blocker.join("sub")),
            Determination::Undetermined(_)
        ),
        "ロックできないことを「他が保持中」や「取れた」と読んだ"
    );
}

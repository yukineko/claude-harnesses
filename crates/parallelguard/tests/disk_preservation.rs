//! disk governor: 保全の不変条件。
//!
//! どのテストにも「消えるべき対照（control）」を入れてある。何もしない実装が「保全した」と
//! 偽って通ることを防ぐため（保全の assert だけでは、削除しない実装が常に通る）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod disk_common;

use std::fs;

use disk_common::*;
use harness_core::verdict::Determination;
use parallelguard::disk::*;

const KB400: usize = 400_000;

/// L1 だけで足りる状況（空きは t1 の直下、t2 は十分小さい）。
fn l1_only(ctx: &Ctx) -> Config {
    ctx.sim.set_free(1_000);
    cfg(1_001, 10)
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn l1_removes_clean_merged_but_keeps_dirty_and_unmerged() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let dirty = w.add_worktree("w-dirty");
    let unmerged = w.add_worktree("w-unmerged");
    fs::write(dirty.join("a.txt"), "DIRTY-WORK\n").unwrap();
    w.commit_file(&unmerged, "u.txt", "UNMERGED-COMMIT\n");
    for p in [&merged, &dirty, &unmerged] {
        w.write_target(p, KB400);
    }
    let tip = git(&unmerged, &["rev-parse", "HEAD"]);
    let ctx = Ctx::new(&w);
    let c = l1_only(&ctx);

    let rep = run_governor(&w.paths(), &c, &ctx.ports());

    assert!(!merged.exists(), "control: clean+merged は消える");
    assert!(!w.worktree_listed(&merged));
    assert_eq!(
        fs::read_to_string(dirty.join("a.txt")).unwrap(),
        "DIRTY-WORK\n"
    );
    assert_eq!(
        fs::read_to_string(unmerged.join("u.txt")).unwrap(),
        "UNMERGED-COMMIT\n"
    );
    assert_eq!(git(&unmerged, &["rev-parse", "HEAD"]), tip);
    assert!(deleted(&rep.events).contains(&Target::Worktree(merged)));
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn dirty_content_already_in_main_is_removed_without_a_patch() {
    let w = World::new();
    let contained = w.add_worktree("w-contained");
    // worktree の未コミット変更と同じ内容を main が既に持っている。
    fs::write(contained.join("a.txt"), "ALREADY-IN-MAIN\n").unwrap();
    w.commit_file(&w.main, "a.txt", "ALREADY-IN-MAIN\n");
    w.write_target(&contained, KB400);
    let ctx = Ctx::new(&w);
    let c = l1_only(&ctx);

    let rep = run_governor(&w.paths(), &c, &ctx.ports());

    let t = Target::Worktree(contained.clone());
    assert!(
        !contained.exists(),
        "main に入っている未コミット内容は L1 で消せる"
    );
    assert!(deleted(&rep.events).contains(&t));
    assert_eq!(salvage_name_of(&rep.events, &t), None, "パッチ不要");
    assert_eq!(fs::read_dir(&w.salvage_dir).unwrap().count(), 0);
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn l3_salvages_dirty_worktree_as_a_verified_patch_before_removing_it() {
    let w = World::new();
    let dirty = w.add_worktree("w-dirty");
    fs::write(dirty.join("a.txt"), "MODIFIED-CONTENT\n").unwrap();
    fs::write(dirty.join("new.txt"), "UNTRACKED-CONTENT\n").unwrap();
    w.write_target(&dirty, KB400);
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);

    let rep = run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    let t = Target::Worktree(dirty.clone());
    let name = salvage_name_of(&rep.events, &t).expect("dirty worktree は salvage 付きで消える");
    let patch = String::from_utf8(ctx.salvage.get(&name).unwrap()).unwrap();
    assert!(
        patch.contains("MODIFIED-CONTENT"),
        "tracked の変更が patch に無い"
    );
    assert!(
        patch.contains("UNTRACKED-CONTENT"),
        "untracked の内容が patch に無い"
    );
    assert!(!dirty.exists());
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn salvage_write_failure_or_unverifiable_readback_keeps_the_worktree() {
    for corrupt in [false, true] {
        let w = World::new();
        let merged = w.add_worktree("w-merged");
        let dirty = w.add_worktree("w-dirty");
        fs::write(dirty.join("a.txt"), "PRECIOUS\n").unwrap();
        w.write_target(&merged, KB400);
        w.write_target(&dirty, KB400);
        let mut ctx = Ctx::new(&w);
        ctx.salvage = if corrupt {
            Box::new(CorruptingSalvage(DirSalvage::new(w.salvage_dir.clone())))
        } else {
            Box::new(FailingSalvage)
        };
        ctx.sim.set_free(10);

        let rep = run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

        assert!(
            !merged.exists(),
            "control(corrupt={corrupt}): 無関係な対象は消える"
        );
        assert_eq!(
            fs::read_to_string(dirty.join("a.txt")).unwrap(),
            "PRECIOUS\n",
            "salvage を検証できないのに消した (corrupt={corrupt})"
        );
        assert!(kept_whats(&rep.events).contains(&dirty.display().to_string()));
    }
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn live_worktree_source_survives_every_level_but_its_target_goes_at_l3() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let live = w.add_worktree("w-live");
    fs::write(live.join("a.txt"), "LIVE-WIP\n").unwrap();
    w.write_target(&merged, KB400);
    w.write_target(&live, KB400);
    let cwd = live.join("crates").join("x");
    fs::create_dir_all(&cwd).unwrap();
    let mut ctx = Ctx::new(&w);
    ctx.live = Live::paths(vec![cwd]);
    ctx.sim.set_free(10);

    let rep = run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    assert_eq!(rep.reached, Level::L4);
    assert!(!merged.exists(), "control");
    assert_eq!(
        fs::read_to_string(live.join("a.txt")).unwrap(),
        "LIVE-WIP\n"
    );
    assert!(w.worktree_listed(&live));
    assert!(
        w.branch_exists("w-live"),
        "稼働中 worktree の branch も残る"
    );
    assert!(
        !live.join("target").exists(),
        "L3 では稼働中でも target/ は消す"
    );
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn live_scratchpad_and_temp_are_kept_dead_ones_removed() {
    let w = World::new();
    let dead_s = w.scratch_root.join("dead-sess");
    let live_s = w.scratch_root.join("live-sess");
    let dead_t = w.temp_root.join("dead-sess");
    let live_t = w.temp_root.join("live-sess");
    for d in [&dead_s, &live_s, &dead_t, &live_t] {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join("f.bin"), vec![1u8; KB400]).unwrap();
    }
    let mut ctx = Ctx::new(&w);
    ctx.live = Live::paths(vec![live_s.clone(), live_t.join("sub")]);
    let c = l1_only(&ctx);

    run_governor(&w.paths(), &c, &ctx.ports());

    assert!(
        !dead_s.exists() && !dead_t.exists(),
        "control: 死んだセッションの物は消える"
    );
    assert!(live_s.join("f.bin").exists());
    assert!(
        live_t.join("f.bin").exists(),
        "cwd が配下にあるだけでも稼働中"
    );
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn unknown_liveness_removes_nothing_session_bound_but_cache_still_goes() {
    let w = World::new();
    let wt = w.add_worktree("w-merged");
    w.write_target(&wt, KB400);
    let sess = w.scratch_root.join("sess");
    fs::create_dir_all(&sess).unwrap();
    fs::write(sess.join("f"), vec![1u8; KB400]).unwrap();
    let stale = w.cache.join("p").join("0.1.0");
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("bin"), vec![1u8; KB400]).unwrap();
    let mut ctx = Ctx::new(&w);
    ctx.live = Live::unknown();
    ctx.cache = FakeCache::stale(vec![stale.clone()]);
    ctx.sim.set_free(10);

    run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    assert!(
        !stale.exists(),
        "control: セッション非依存の stale cache は消える"
    );
    assert!(
        wt.exists(),
        "何が稼働中か分からないので worktree は消さない"
    );
    assert!(sess.join("f").exists());
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn main_tree_and_unpushed_main_commits_are_never_touched() {
    let w = World::new();
    w.commit_file(&w.main, "unpushed.txt", "UNPUSHED\n");
    fs::write(w.main.join("a.txt"), "MAIN-WIP\n").unwrap();
    fs::create_dir_all(w.main.join("target")).unwrap();
    fs::write(w.main.join("target").join("x"), "t").unwrap();
    let tip = git(&w.main, &["rev-parse", "main"]);
    let merged = w.add_worktree("w-merged");
    w.write_target(&merged, KB400);
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);

    let rep = run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    assert!(!merged.exists(), "control");
    assert_eq!(git(&w.main, &["rev-parse", "main"]), tip);
    assert_eq!(
        fs::read_to_string(w.main.join("a.txt")).unwrap(),
        "MAIN-WIP\n"
    );
    assert!(w.main.join("unpushed.txt").exists());
    assert!(
        w.main.join("target").join("x").exists(),
        "main 作業ツリーの target/ も対象外"
    );
    assert!(w.branch_exists("main"));
    for t in deleted(&rep.events) {
        assert!(
            !t.display().starts_with(&w.main.display().to_string()),
            "main の作業ツリー配下を削除対象にした: {t:?}"
        );
    }
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn worktree_whose_git_state_cannot_be_read_is_kept_at_every_level() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let broken = w.add_worktree("w-broken");
    let alien = w.wt_root.join("not-a-worktree");
    fs::create_dir_all(&alien).unwrap();
    fs::write(alien.join("f"), "x").unwrap();
    w.write_target(&merged, KB400);
    w.write_target(&broken, KB400);
    fs::write(broken.join(".git"), "garbage, not a gitdir pointer\n").unwrap();
    fs::write(broken.join("a.txt"), "UNKNOWN-STATE\n").unwrap();
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);

    run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    assert!(!merged.exists(), "control");
    assert_eq!(
        fs::read_to_string(broken.join("a.txt")).unwrap(),
        "UNKNOWN-STATE\n"
    );
    assert!(
        alien.join("f").exists(),
        "worktree でないディレクトリは対象外"
    );
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn other_repos_worktrees_under_a_shared_root_are_never_touched() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    let other = w.other_repo_worktree("other-wt");
    w.write_target(&merged, KB400);
    w.write_target(&other, KB400);
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);

    run_governor(&w.paths(), &unreachable_cfg(), &ctx.ports());

    assert!(!merged.exists(), "control");
    assert!(other.join("o.txt").exists());
    assert!(other.join("target").join("debug").join("blob.bin").exists());
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn plan_is_revalidated_right_before_each_deletion() {
    let w = World::new();
    let a = w.add_worktree("w-a"); // 変わらない: control
    let b = w.add_worktree("w-b"); // plan 後に未コミットファイルが増える
    let c = w.add_worktree("w-c"); // plan 後に commit が増える（unmerged 化）
    let d = w.add_worktree("w-d"); // plan 後に稼働中になる
    for p in [&a, &b, &c, &d] {
        w.write_target(p, KB400);
    }
    let ctx = Ctx::new(&w);
    ctx.sim.set_free(10);
    let paths = w.paths();
    let plan = plan_cleanup(&paths, &ctx.ports(), Level::L1);
    for p in [&a, &b, &c, &d] {
        assert!(
            plan.items
                .iter()
                .any(|i| i.target == Target::Worktree(p.clone())),
            "前提: {p:?} は L1 の plan に入っている"
        );
    }

    fs::write(b.join("late.txt"), "LATE\n").unwrap();
    w.commit_file(&c, "late.txt", "LATE-COMMIT\n");
    ctx.live.set(Determination::known(vec![d.join("src")]));
    let events = execute_plan(&paths, &ctx.ports(), &plan);

    assert!(!a.exists(), "control");
    assert!(
        b.join("late.txt").exists(),
        "plan 後に dirty になったものを消した"
    );
    assert!(
        c.join("late.txt").exists(),
        "plan 後に unmerged になったものを消した"
    );
    assert!(d.exists(), "plan 後に稼働中になったものを消した");
    let kept = kept_whats(&events);
    for p in [&b, &c, &d] {
        assert!(
            kept.contains(&p.display().to_string()),
            "Kept に残っていない: {p:?}"
        );
    }
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn merged_branches_go_at_l1_unmerged_only_after_a_verified_bundle_at_l3() {
    let w = World::new();
    git(&w.main, &["branch", "b-merged"]);
    // 未マージ branch: 一時 worktree で commit して worktree だけ外す。
    let tmp = w.add_worktree("b-unmerged");
    w.commit_file(&tmp, "u.txt", "UNMERGED-BRANCH-WORK\n");
    git(
        &w.main,
        &["worktree", "remove", "--force", tmp.to_str().unwrap()],
    );
    let tip = git(&w.main, &["rev-parse", "b-unmerged"]);

    // L1 のみ
    let ctx = Ctx::new(&w);
    let c = l1_only(&ctx);
    run_governor(&w.paths(), &c, &ctx.ports());
    assert!(
        !w.branch_exists("b-merged"),
        "control: merged branch は消える"
    );
    assert!(
        w.branch_exists("b-unmerged"),
        "L1 では未マージ branch を消さない"
    );
    assert!(w.branch_exists("main"));

    // L3 到達 + 退避不能 → 残る
    let mut bad = Ctx::new(&w);
    bad.salvage = Box::new(FailingSalvage);
    bad.sim.set_free(10);
    run_governor(&w.paths(), &unreachable_cfg(), &bad.ports());
    assert!(
        w.branch_exists("b-unmerged"),
        "bundle を退避できないのに branch を消した"
    );

    // L3 到達 + 退避可 → bundle を検証してから消える
    let ctx2 = Ctx::new(&w);
    ctx2.sim.set_free(10);
    let rep = run_governor(&w.paths(), &unreachable_cfg(), &ctx2.ports());
    assert!(!w.branch_exists("b-unmerged"));
    let name = salvage_name_of(&rep.events, &Target::Branch("b-unmerged".into()))
        .expect("未マージ branch は bundle 付きで消える");
    let bundle = w.tmp.path().join("readback.bundle");
    fs::write(&bundle, ctx2.salvage.get(&name).unwrap()).unwrap();
    git(&w.main, &["bundle", "verify", bundle.to_str().unwrap()]);
    assert!(
        git(&w.main, &["bundle", "list-heads", bundle.to_str().unwrap()]).contains(&tip),
        "bundle に branch の tip が含まれない"
    );
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn plugin_cache_removes_only_stale_and_unknown_staleness_removes_nothing() {
    let w = World::new();
    let mk = |v: &str| {
        let d = w.cache.join("p").join(v);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("bin"), vec![1u8; KB400]).unwrap();
        d
    };
    let (old, cur) = (mk("0.1.0"), mk("0.2.0"));
    let merged = w.add_worktree("w-merged");
    w.write_target(&merged, KB400);

    // 判定可能: 古いものだけ消える
    let mut ctx = Ctx::new(&w);
    ctx.cache = FakeCache::stale(vec![old.clone()]);
    let c = l1_only(&ctx);
    run_governor(&w.paths(), &c, &ctx.ports());
    assert!(!old.exists() && cur.exists());
    assert!(!merged.exists(), "control");

    // 判定不能: 何も消さない
    let (old2, cur2) = (mk("0.3.0"), mk("0.4.0"));
    let merged2 = w.add_worktree("w-merged2");
    w.write_target(&merged2, KB400);
    let mut ctx2 = Ctx::new(&w);
    ctx2.cache = FakeCache(std::cell::RefCell::new(Determination::undetermined(
        "registry unreadable",
    )));
    ctx2.sim.set_free(10);
    run_governor(&w.paths(), &unreachable_cfg(), &ctx2.ports());
    assert!(
        old2.exists() && cur2.exists(),
        "stale か分からない cache を消した"
    );
    assert!(!merged2.exists(), "control");

    // TOCTOU: plan 後に current になったら消さない
    let (flip, gone) = (mk("0.5.0"), mk("0.6.0"));
    let ctx3 = Ctx::new(&w);
    *ctx3.cache.0.borrow_mut() = Determination::known(vec![flip.clone(), gone.clone()]);
    let plan = plan_cleanup(&w.paths(), &ctx3.ports(), Level::L1);
    *ctx3.cache.0.borrow_mut() = Determination::known(vec![gone.clone()]);
    execute_plan(&w.paths(), &ctx3.ports(), &plan);
    assert!(flip.exists(), "plan 後に current 扱いになった版を消した");
    assert!(!gone.exists(), "control");
}

#[test]
#[ignore = "RED(disk-gov): plan_cleanup/execute_plan are stubs that do nothing"]
fn every_deletion_is_recorded_with_a_reason_in_the_audit_log() {
    let w = World::new();
    let merged = w.add_worktree("w-merged");
    w.write_target(&merged, KB400);
    git(&w.main, &["branch", "b-merged"]);
    let ctx = Ctx::new(&w);
    let c = l1_only(&ctx);

    let rep = run_governor(&w.paths(), &c, &ctx.ports());

    let log = fs::read_to_string(audit_log_path(&w.state)).expect("監査ログが無い");
    let mut logged = Vec::new();
    for line in log.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).expect("監査ログは JSON Lines");
        for k in ["target", "kind", "reason"] {
            assert!(
                v[k].as_str().is_some_and(|s| !s.is_empty()),
                "監査ログ行に {k} が無い/空: {line}"
            );
        }
        logged.push(v["target"].as_str().unwrap().to_string());
    }
    let del = deleted(&rep.events);
    assert!(!del.is_empty(), "control: 何かは消している");
    for t in &del {
        assert!(logged.contains(&t.display()), "ログに無い削除: {t:?}");
    }
    for e in &rep.events {
        if let Event::Deleted { reason, .. } = e {
            assert!(!reason.is_empty());
        }
    }
}

//! pg-w3 RED: 監視プロセスの選出・ディスク起因の発火/再開・分類・停止対象選択・
//! 停止記録・対応の実行（docs/specs/parallelguard.md「W3」節, ユーザー裁定 2026-12-10）。
//! 実機の `/proc` には依存しない。kill はしない（Actuator の stop/resume のみ）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::monitor::*;
use std::io;
use std::path::{Path, PathBuf};

const RED: &str = "RED(pg-w3): 実装待ち";

// ---------- 1. 選出 ----------

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn leader_first_call_acquires() {
    let d = tempfile::tempdir().unwrap();
    assert!(matches!(
        try_become_leader(d.path()),
        Determination::Known(Some(_))
    ));
    assert!(d.path().join("monitor.lock").exists());
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn leader_second_call_while_held_is_none() {
    let d = tempfile::tempdir().unwrap();
    let g = try_become_leader(d.path());
    assert!(matches!(g, Determination::Known(Some(_))), "{RED}");
    assert!(matches!(
        try_become_leader(d.path()),
        Determination::Known(None)
    ));
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn leader_takeover_after_drop() {
    let d = tempfile::tempdir().unwrap();
    let g = try_become_leader(d.path());
    assert!(matches!(g, Determination::Known(Some(_))));
    drop(g);
    assert!(matches!(
        try_become_leader(d.path()),
        Determination::Known(Some(_))
    ));
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn leader_stale_lock_file_content_is_ignored() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("monitor.lock"), "pid=1 alive").unwrap();
    assert!(matches!(
        try_become_leader(d.path()),
        Determination::Known(Some(_))
    ));
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn leader_io_failure_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("no/such/dir");
    assert!(matches!(
        try_become_leader(&missing),
        Determination::Undetermined(_)
    ));
}

// ---------- 2. DiskTracker ----------

fn psi(cpu: Option<f64>, memory: Option<f64>, io: Option<f64>) -> PsiTriple {
    PsiTriple { cpu, memory, io }
}
fn hot() -> PsiTriple {
    psi(Some(5.0), Some(5.0), Some(70.0))
}
fn calm() -> PsiTriple {
    psi(Some(5.0), Some(5.0), Some(5.0))
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_triggers_on_third_consecutive() {
    let mut t = DiskTracker::new();
    assert_eq!(t.observe(&hot()), DiskEvent::None);
    assert_eq!(t.observe(&hot()), DiskEvent::None);
    assert_eq!(t.observe(&hot()), DiskEvent::Trigger);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_trigger_boundaries_io60_cpu_mem_below_20() {
    let mut t = DiskTracker::new();
    let edge = psi(Some(19.9), Some(19.9), Some(60.0));
    t.observe(&edge);
    t.observe(&edge);
    assert_eq!(t.observe(&edge), DiskEvent::Trigger);
    let mut t = DiskTracker::new();
    let no = psi(Some(20.0), Some(5.0), Some(90.0));
    for _ in 0..5 {
        assert_eq!(t.observe(&no), DiskEvent::None);
    }
    let mut t = DiskTracker::new();
    let no = psi(Some(5.0), Some(20.0), Some(90.0));
    for _ in 0..5 {
        assert_eq!(t.observe(&no), DiskEvent::None);
    }
    let mut t = DiskTracker::new();
    let no = psi(Some(5.0), Some(5.0), Some(59.9));
    for _ in 0..5 {
        assert_eq!(t.observe(&no), DiskEvent::None);
    }
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_interruption_resets_trigger_count() {
    let mut t = DiskTracker::new();
    t.observe(&hot());
    t.observe(&hot());
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&hot()), DiskEvent::None);
    assert_eq!(t.observe(&hot()), DiskEvent::None);
    assert_eq!(t.observe(&hot()), DiskEvent::Trigger);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_idle_never_resumes_or_triggers() {
    let mut t = DiskTracker::new();
    for _ in 0..5 {
        assert_eq!(t.observe(&calm()), DiskEvent::None);
    }
}

fn triggered() -> DiskTracker {
    let mut t = DiskTracker::new();
    t.observe(&hot());
    t.observe(&hot());
    assert_eq!(t.observe(&hot()), DiskEvent::Trigger);
    t
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_resumes_after_three_calm_io_below_20() {
    let mut t = triggered();
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::Resume);
    // 未停止状態へ戻る: calm の連続では再発火しない
    assert_eq!(t.observe(&calm()), DiskEvent::None);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_stopped_state_does_not_retrigger() {
    let mut t = triggered();
    for _ in 0..5 {
        assert_eq!(t.observe(&hot()), DiskEvent::None);
    }
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_resume_count_resets_on_io_ge_20() {
    let mut t = triggered();
    t.observe(&calm());
    t.observe(&calm());
    let mid = psi(Some(5.0), Some(5.0), Some(20.0));
    assert_eq!(t.observe(&mid), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::Resume);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_stopped_io_none_resets_resume_count() {
    let mut t = triggered();
    t.observe(&calm());
    t.observe(&calm());
    let blind = psi(Some(5.0), Some(5.0), None);
    assert_eq!(t.observe(&blind), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::Resume);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_stopped_io_nan_resets_resume_count() {
    let mut t = triggered();
    t.observe(&calm());
    t.observe(&calm());
    let nan = psi(Some(5.0), Some(5.0), Some(f64::NAN));
    assert_eq!(t.observe(&nan), DiskEvent::None);
    assert_eq!(t.observe(&calm()), DiskEvent::None);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_io_none_counts_as_overloaded_for_trigger() {
    let mut t = DiskTracker::new();
    let blind = psi(Some(5.0), Some(5.0), None);
    t.observe(&blind);
    t.observe(&blind);
    assert_eq!(t.observe(&blind), DiskEvent::Trigger);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn tracker_cpu_or_memory_none_never_triggers() {
    let mut t = DiskTracker::new();
    let a = psi(None, Some(5.0), Some(90.0));
    for _ in 0..5 {
        assert_eq!(t.observe(&a), DiskEvent::None);
    }
    let mut t = DiskTracker::new();
    let b = psi(Some(5.0), None, Some(90.0));
    for _ in 0..5 {
        assert_eq!(t.observe(&b), DiskEvent::None);
    }
    let mut t = DiskTracker::new();
    let c = psi(Some(f64::NAN), Some(5.0), Some(90.0));
    for _ in 0..5 {
        assert_eq!(t.observe(&c), DiskEvent::None);
    }
}

// ---------- 3. 分類 ----------

fn ds(i: Option<u64>, o: Option<u64>) -> DiagSample {
    DiagSample {
        pswpin: i,
        pswpout: o,
    }
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn classify_unchanged_swap_is_disk() {
    assert_eq!(
        classify(&ds(Some(10), Some(20)), &ds(Some(10), Some(20))),
        Cause::Disk
    );
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn classify_swap_in_or_out_increase_is_memory() {
    assert_eq!(
        classify(&ds(Some(10), Some(20)), &ds(Some(11), Some(20))),
        Cause::Memory
    );
    assert_eq!(
        classify(&ds(Some(10), Some(20)), &ds(Some(10), Some(21))),
        Cause::Memory
    );
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn classify_unmeasurable_is_disk() {
    assert_eq!(
        classify(&ds(None, Some(1)), &ds(Some(1), Some(1))),
        Cause::Disk
    );
    assert_eq!(
        classify(&ds(Some(1), Some(1)), &ds(Some(1), None)),
        Cause::Disk
    );
    assert_eq!(classify(&ds(None, None), &ds(None, None)), Cause::Disk);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn space_low_rules() {
    assert!(!space_low(Some(10), Some(100)), "ちょうど 10% は低くない");
    assert!(space_low(Some(9), Some(100)));
    assert!(!space_low(Some(50), Some(100)));
    assert!(space_low(None, Some(100)));
    assert!(space_low(Some(50), None));
    assert!(space_low(None, None));
}

// ---------- 4. 停止対象の選択 ----------

fn p(pid: u32, comm: &str, d: Option<u64>) -> ProcIo {
    ProcIo {
        pid,
        comm: comm.to_string(),
        io_delta: d,
    }
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn select_top_by_io_desc_limited_to_max() {
    let procs = [
        p(10, "a", Some(5)),
        p(11, "b", Some(50)),
        p(12, "c", Some(20)),
    ];
    assert_eq!(select_stop_targets(&procs, 999, 2), vec![11, 12]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn select_ties_by_pid_ascending() {
    let procs = [
        p(30, "a", Some(7)),
        p(20, "b", Some(7)),
        p(25, "c", Some(7)),
    ];
    assert_eq!(select_stop_targets(&procs, 999, 3), vec![20, 25, 30]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn select_excludes_protected_processes() {
    let procs = [
        p(1, "whatever", Some(999)),
        p(500, "self", Some(999)),
        p(501, "claude", Some(999)),
        p(502, "init", Some(999)),
        p(503, "systemd", Some(999)),
        p(504, "systemd-journal", Some(999)),
        p(505, "tmux", Some(999)),
        p(506, "tmux: server", Some(999)),
        p(507, "sshd", Some(999)),
        p(600, "cargo", Some(1)),
    ];
    assert_eq!(select_stop_targets(&procs, 500, 20), vec![600]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn select_skips_none_and_zero_io() {
    let procs = [p(10, "a", None), p(11, "b", Some(0)), p(12, "c", Some(3))];
    assert_eq!(select_stop_targets(&procs, 999, 5), vec![12]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn select_max_zero_is_empty() {
    let procs = [p(10, "a", Some(3))];
    assert!(select_stop_targets(&procs, 999, 0).is_empty());
}

// ---------- 5. StoppedSet ----------

fn pid(n: u32) -> Stopped {
    Stopped::Pid {
        pid: n,
        starttime: 100 + u64::from(n),
    }
}
fn scope(s: &str) -> Stopped {
    Stopped::Scope(PathBuf::from(s))
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn stopped_load_missing_file_is_known_empty() {
    let d = tempfile::tempdir().unwrap();
    match StoppedSet::load(d.path()) {
        Determination::Known(s) => assert!(s.resume_order().is_empty()),
        other => panic!("Known(空) のはず: {other:?}"),
    }
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn stopped_load_corrupt_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("stopped.json"), "{not json").unwrap();
    assert!(matches!(
        StoppedSet::load(d.path()),
        Determination::Undetermined(_)
    ));
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn stopped_roundtrip_and_reverse_order() {
    let d = tempfile::tempdir().unwrap();
    let mut s = match StoppedSet::load(d.path()) {
        Determination::Known(s) => s,
        other => panic!("{other:?}"),
    };
    s.push(scope("/sys/fs/cgroup/a.scope"));
    s.push(pid(7));
    s.push(pid(9));
    s.save(d.path()).unwrap();
    assert!(d.path().join("stopped.json").exists());
    let back = match StoppedSet::load(d.path()) {
        Determination::Known(s) => s,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        back.resume_order(),
        vec![pid(9), pid(7), scope("/sys/fs/cgroup/a.scope")]
    );
}

// ---------- 6. respond_disk / resume_all ----------

#[derive(Default)]
struct Fake {
    stops: Vec<Stopped>,
    resumes: Vec<Stopped>,
    fail_stop: Vec<Stopped>,
    fail_resume: Vec<Stopped>,
}
impl Actuator for Fake {
    fn stop(&mut self, t: &Stopped) -> io::Result<()> {
        self.stops.push(t.clone());
        if self.fail_stop.contains(t) {
            return Err(io::Error::other("stop failed"));
        }
        Ok(())
    }
    fn resume(&mut self, t: &Stopped) -> io::Result<()> {
        self.resumes.push(t.clone());
        if self.fail_resume.contains(t) {
            return Err(io::Error::other("resume failed"));
        }
        Ok(())
    }
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn respond_note_failure_stops_nothing() {
    let mut act = Fake::default();
    let mut set = StoppedSet::default();
    let mut note = || -> io::Result<PathBuf> { Err(io::Error::other("disk full")) };
    let out = respond_disk(&mut note, &[pid(1), pid(2)], &mut act, &mut set);
    assert_eq!(out, RespondOutcome::NoteFailedNothingStopped);
    assert!(act.stops.is_empty());
    assert!(set.resume_order().is_empty());
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn respond_note_ok_stops_all_targets_in_order_and_records() {
    let mut act = Fake::default();
    let mut set = StoppedSet::default();
    let mut note = || -> io::Result<PathBuf> { Ok(PathBuf::from("/tmp/note.md")) };
    let t = [scope("/s/a"), pid(5), pid(6)];
    let out = respond_disk(&mut note, &t, &mut act, &mut set);
    assert_eq!(
        out,
        RespondOutcome::Stopped {
            stopped: 3,
            failed: 0
        }
    );
    assert_eq!(act.stops, t.to_vec());
    assert_eq!(set.resume_order(), vec![pid(6), pid(5), scope("/s/a")]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn respond_failed_stop_is_not_recorded() {
    let mut act = Fake {
        fail_stop: vec![pid(5)],
        ..Fake::default()
    };
    let mut set = StoppedSet::default();
    let mut note = || -> io::Result<PathBuf> { Ok(PathBuf::from("/tmp/note.md")) };
    let out = respond_disk(&mut note, &[pid(4), pid(5), pid(6)], &mut act, &mut set);
    assert_eq!(
        out,
        RespondOutcome::Stopped {
            stopped: 2,
            failed: 1
        }
    );
    assert_eq!(act.stops.len(), 3, "失敗しても残りは試す");
    assert_eq!(set.resume_order(), vec![pid(6), pid(4)]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn pid_matches_checks_starttime_field() {
    let d = tempfile::tempdir().unwrap();
    // comm に空白と ')' を含んでも starttime(22 番目) を正しく読む
    put_stat(d.path(), 4242, "we ird) name", 777);
    assert!(pid_matches(d.path(), 4242, 777));
    assert!(
        !pid_matches(d.path(), 4242, 778),
        "pid 再利用: 不一致は false"
    );
    assert!(!pid_matches(d.path(), 9999, 777), "存在しない");
    std::fs::write(d.path().join("4242/stat"), "garbage").unwrap();
    assert!(
        !pid_matches(d.path(), 4242, 777),
        "読めない/パース不能は false"
    );
}

/// /proc/<pid>/stat を作る。starttime は 22 番目のフィールド。
fn put_stat(root: &Path, pid: u32, comm: &str, starttime: u64) {
    let dir = root.join(pid.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    // pid (comm) state ppid pgrp session tty tpgid flags minflt cminflt majflt cmajflt
    // utime stime cutime cstime priority nice num_threads itrealvalue starttime ...
    let line = format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {starttime} 0 0\n");
    std::fs::write(dir.join("stat"), line).unwrap();
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn resume_all_reverse_order_and_clears_set() {
    let d = tempfile::tempdir().unwrap();
    put_stat(d.path(), 5, "a", 105);
    put_stat(d.path(), 6, "b", 106);
    let mut set = StoppedSet::default();
    set.push(scope("/s/a"));
    set.push(pid(5));
    set.push(pid(6));
    let mut act = Fake::default();
    let out = resume_all(&mut act, &mut set, d.path());
    assert_eq!(act.resumes, vec![pid(6), pid(5), scope("/s/a")]);
    assert_eq!(
        out,
        ResumeOutcome {
            resumed: 3,
            failed: 0,
            gone: 0
        }
    );
    assert!(set.resume_order().is_empty());
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn resume_all_failed_stays_in_set_for_retry() {
    let d = tempfile::tempdir().unwrap();
    put_stat(d.path(), 5, "a", 105);
    let mut set = StoppedSet::default();
    set.push(scope("/s/a"));
    set.push(pid(5));
    let mut act = Fake {
        fail_resume: vec![pid(5)],
        ..Fake::default()
    };
    let out = resume_all(&mut act, &mut set, d.path());
    assert_eq!(
        out,
        ResumeOutcome {
            resumed: 1,
            failed: 1,
            gone: 0
        }
    );
    assert_eq!(set.resume_order(), vec![pid(5)]);
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn resume_all_pid_mismatch_is_not_resumed_and_dropped() {
    let d = tempfile::tempdir().unwrap();
    put_stat(d.path(), 5, "reused", 999); // 記録は 105 → 別プロセス
                                          // pid 6 は /proc に無い
    let mut set = StoppedSet::default();
    set.push(pid(5));
    set.push(pid(6));
    set.push(scope("/s/a"));
    let mut act = Fake::default();
    let out = resume_all(&mut act, &mut set, d.path());
    assert_eq!(
        act.resumes,
        vec![scope("/s/a")],
        "不一致 pid に SIGCONT しない"
    );
    assert_eq!(
        out,
        ResumeOutcome {
            resumed: 1,
            failed: 0,
            gone: 2
        }
    );
    assert!(set.resume_order().is_empty());
}

#[test]
#[ignore = "RED(pg-w3): 実装待ち"]
fn respond_then_resume_counts_match_targets() {
    let d = tempfile::tempdir().unwrap();
    put_stat(d.path(), 5, "a", 105);
    put_stat(d.path(), 6, "b", 106);
    let mut act = Fake::default();
    let mut set = StoppedSet::default();
    let mut note = || -> io::Result<PathBuf> { Ok(PathBuf::from("/tmp/n")) };
    let t = [pid(5), pid(6)];
    respond_disk(&mut note, &t, &mut act, &mut set);
    resume_all(&mut act, &mut set, d.path());
    assert_eq!(act.stops.len(), t.len());
    assert_eq!(act.resumes.len(), t.len());
}

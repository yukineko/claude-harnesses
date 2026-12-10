//! pg-w3 追加テスト（独立作成）: monitor.rs の fail-closed 境界を突く。
//! 実機の `/proc` には依存しない。kill はしない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::monitor::*;
use std::io;
use std::path::{Path, PathBuf};

fn pid(n: u32) -> Stopped {
    Stopped::Pid {
        pid: n,
        starttime: 100 + u64::from(n),
    }
}
fn scope(s: &str) -> Stopped {
    Stopped::Scope(PathBuf::from(s))
}
fn p(pid: u32, comm: &str, d: Option<u64>) -> ProcIo {
    ProcIo {
        pid,
        comm: comm.to_string(),
        io_delta: d,
    }
}
fn psi(cpu: f64, memory: f64, io: f64) -> PsiTriple {
    PsiTriple {
        cpu: Some(cpu),
        memory: Some(memory),
        io: Some(io),
    }
}
fn ds(i: Option<u64>, o: Option<u64>) -> DiagSample {
    DiagSample {
        pswpin: i,
        pswpout: o,
    }
}
fn put_stat(root: &Path, pid: u32, comm: &str, starttime: u64) {
    let dir = root.join(pid.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let line = format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {starttime} 0 0\n");
    std::fs::write(dir.join("stat"), line).unwrap();
}

#[derive(Default)]
struct Fake {
    stops: Vec<Stopped>,
    resumes: Vec<Stopped>,
}
impl Actuator for Fake {
    fn stop(&mut self, t: &Stopped) -> io::Result<()> {
        self.stops.push(t.clone());
        Ok(())
    }
    fn resume(&mut self, t: &Stopped) -> io::Result<()> {
        self.resumes.push(t.clone());
        Ok(())
    }
}

// ---------- 1. resume_all: 確認不能は failed で残す ----------

#[test]
fn resume_all_unparsable_stat_is_failed_and_kept() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("7")).unwrap();
    std::fs::write(d.path().join("7/stat"), "garbage").unwrap();
    let mut set = StoppedSet::default();
    set.push(pid(7));
    let mut act = Fake::default();
    let out = resume_all(&mut act, &mut set, d.path());
    assert!(act.resumes.is_empty(), "確認できない pid に SIGCONT しない");
    assert_eq!(
        out,
        ResumeOutcome {
            resumed: 0,
            failed: 1,
            gone: 0
        }
    );
    assert_eq!(set.resume_order(), vec![pid(7)]);
}

#[test]
fn resume_all_unreadable_stat_is_failed_and_kept() {
    let d = tempfile::tempdir().unwrap();
    // stat がディレクトリ = 読めない（存在しないのとは別）
    std::fs::create_dir_all(d.path().join("8/stat")).unwrap();
    let mut set = StoppedSet::default();
    set.push(pid(8));
    let mut act = Fake::default();
    let out = resume_all(&mut act, &mut set, d.path());
    assert_eq!(out.gone, 0, "読めないを gone（居ない）にしない");
    assert_eq!(out.failed, 1);
    assert_eq!(set.len(), 1);
}

#[test]
fn resume_all_unknown_does_not_block_others() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("7")).unwrap();
    std::fs::write(d.path().join("7/stat"), "garbage").unwrap();
    put_stat(d.path(), 9, "ok", 109);
    let mut set = StoppedSet::default();
    set.push(pid(9));
    set.push(pid(7));
    let mut act = Fake::default();
    let out = resume_all(&mut act, &mut set, d.path());
    assert_eq!(act.resumes, vec![pid(9)]);
    assert_eq!((out.resumed, out.failed, out.gone), (1, 1, 0));
    assert_eq!(set.resume_order(), vec![pid(7)]);
}

// ---------- 2. select_stop_targets ----------

#[test]
#[ignore = "RED: 重複 pid が dedup されず同じ pid が max 枠を二重に消費し、二重 stop/二重記録になる"]
fn select_duplicate_pid_is_returned_once() {
    let procs = [
        p(10, "a", Some(9)),
        p(10, "a", Some(9)),
        p(11, "b", Some(1)),
    ];
    assert_eq!(select_stop_targets(&procs, 999, 3), vec![10, 11]);
}

#[test]
fn select_max_larger_than_candidates_returns_all() {
    let procs = [p(10, "a", Some(2)), p(11, "b", Some(1))];
    assert_eq!(select_stop_targets(&procs, 999, 100), vec![10, 11]);
}

#[test]
fn select_excludes_self_pid_only() {
    let procs = [p(10, "a", Some(9)), p(11, "b", Some(8))];
    assert_eq!(select_stop_targets(&procs, 10, 5), vec![11]);
}

#[test]
fn select_excludes_pid_one_only() {
    let procs = [p(1, "a", Some(99)), p(11, "b", Some(8))];
    assert_eq!(select_stop_targets(&procs, 999, 5), vec![11]);
}

#[test]
fn select_empty_input_is_empty() {
    assert!(select_stop_targets(&[], 999, 5).is_empty());
}

#[test]
#[ignore = "RED: protected_comm は大文字小文字を区別するため comm `Claude` が除外されず止める側（危険側）に倒れる"]
fn select_excludes_capitalized_claude() {
    let procs = [p(10, "Claude", Some(99)), p(11, "b", Some(1))];
    assert_eq!(select_stop_targets(&procs, 999, 5), vec![11]);
}

#[test]
#[ignore = "RED: protected_comm は大文字小文字を区別するため comm `SSHD` が除外されず止める側（危険側）に倒れる"]
fn select_excludes_uppercase_sshd() {
    let procs = [p(10, "SSHD", Some(99)), p(11, "b", Some(1))];
    assert_eq!(select_stop_targets(&procs, 999, 5), vec![11]);
}

#[test]
fn select_lowercase_protected_prefixes_are_excluded() {
    let procs = [
        p(10, "claude", Some(99)),
        p(11, "sshd", Some(98)),
        p(12, "systemd-journal", Some(97)),
        p(13, "tmux: server", Some(96)),
        p(14, "init", Some(95)),
        p(15, "ok", Some(1)),
    ];
    assert_eq!(select_stop_targets(&procs, 999, 10), vec![15]);
}

// ---------- 3. classify ----------

#[test]
fn classify_counter_decrease_is_disk() {
    assert_eq!(
        classify(&ds(Some(100), Some(100)), &ds(Some(50), Some(50))),
        Cause::Disk
    );
}

#[test]
fn classify_one_side_grew_other_decreased_is_memory() {
    assert_eq!(
        classify(&ds(Some(10), Some(100)), &ds(Some(11), Some(50))),
        Cause::Memory
    );
}

#[test]
fn classify_partial_none_with_growth_is_disk() {
    assert_eq!(
        classify(&ds(Some(1), None), &ds(Some(9), Some(9))),
        Cause::Disk
    );
}

// ---------- 4. space_low ----------

#[test]
fn space_low_near_u64_max_does_not_overflow() {
    assert!(!space_low(Some(u64::MAX), Some(u64::MAX)));
    assert!(!space_low(Some(u64::MAX / 10 + 1), Some(u64::MAX)));
    assert!(space_low(Some(u64::MAX / 10 - 1), Some(u64::MAX)));
    assert!(space_low(Some(0), Some(u64::MAX)));
}

#[test]
fn space_low_total_zero_is_true() {
    assert!(space_low(Some(0), Some(0)));
    assert!(space_low(Some(5), Some(0)));
}

#[test]
fn space_low_unmeasured_is_true() {
    assert!(space_low(None, Some(100)));
    assert!(space_low(Some(100), None));
    assert!(space_low(None, None));
}

// ---------- 5. StoppedSet ----------

#[test]
fn stopped_load_directory_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir(d.path().join("stopped.json")).unwrap();
    assert!(matches!(
        StoppedSet::load(d.path()),
        Determination::Undetermined(_)
    ));
}

#[test]
fn stopped_save_twice_overwrites() {
    let d = tempfile::tempdir().unwrap();
    let mut a = StoppedSet::default();
    a.push(pid(1));
    a.push(pid(2));
    a.save(d.path()).unwrap();
    let mut b = StoppedSet::default();
    b.push(pid(3));
    b.save(d.path()).unwrap();
    match StoppedSet::load(d.path()) {
        Determination::Known(s) => assert_eq!(s, b),
        other => panic!("{other:?}"),
    }
}

#[test]
fn stopped_mixed_scope_and_pid_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let mut a = StoppedSet::default();
    a.push(scope("/sys/fs/cgroup/x.scope"));
    a.push(pid(4));
    a.push(scope("/sys/fs/cgroup/y.scope"));
    a.save(d.path()).unwrap();
    match StoppedSet::load(d.path()) {
        Determination::Known(s) => {
            assert_eq!(s, a);
            assert_eq!(s.len(), 3);
            assert_eq!(s.resume_order()[0], scope("/sys/fs/cgroup/y.scope"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn stopped_save_without_state_dir_is_err() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("no/such");
    assert!(StoppedSet::default().save(&missing).is_err());
}

// ---------- 6. DiskTracker ----------

fn feed(t: &mut DiskTracker, s: &PsiTriple, n: usize) -> Vec<DiskEvent> {
    (0..n).map(|_| t.observe(s)).collect()
}

#[test]
fn tracker_trigger_resume_retrigger_roundtrip() {
    let mut t = DiskTracker::new();
    let hot = psi(5.0, 5.0, 70.0);
    let calm = psi(5.0, 5.0, 5.0);
    assert_eq!(
        feed(&mut t, &hot, 3),
        vec![DiskEvent::None, DiskEvent::None, DiskEvent::Trigger]
    );
    assert_eq!(
        feed(&mut t, &calm, 3),
        vec![DiskEvent::None, DiskEvent::None, DiskEvent::Resume]
    );
    assert_eq!(
        feed(&mut t, &hot, 3),
        vec![DiskEvent::None, DiskEvent::None, DiskEvent::Trigger]
    );
}

#[test]
fn tracker_resumes_while_stopped_even_if_cpu_memory_high() {
    let mut t = DiskTracker::new();
    feed(&mut t, &psi(5.0, 5.0, 70.0), 3);
    let s = psi(90.0, 90.0, 5.0);
    assert_eq!(
        feed(&mut t, &s, 3),
        vec![DiskEvent::None, DiskEvent::None, DiskEvent::Resume]
    );
}

#[test]
fn tracker_does_not_retrigger_while_stopped() {
    let mut t = DiskTracker::new();
    feed(&mut t, &psi(5.0, 5.0, 70.0), 3);
    assert!(feed(&mut t, &psi(5.0, 5.0, 99.0), 10)
        .iter()
        .all(|e| *e == DiskEvent::None));
}

// ---------- 7. respond_disk ----------

#[test]
fn respond_empty_targets_note_ok_stops_zero_note_once() {
    let mut calls = 0;
    let mut note = || -> io::Result<PathBuf> {
        calls += 1;
        Ok(PathBuf::from("/tmp/n"))
    };
    let mut act = Fake::default();
    let mut set = StoppedSet::default();
    let out = respond_disk(&mut note, &[], &mut act, &mut set);
    assert_eq!(
        out,
        RespondOutcome::Stopped {
            stopped: 0,
            failed: 0
        }
    );
    assert_eq!(calls, 1);
    assert!(set.is_empty());
}

#[test]
fn respond_note_called_once_with_many_targets() {
    let mut calls = 0;
    let mut note = || -> io::Result<PathBuf> {
        calls += 1;
        Ok(PathBuf::from("/tmp/n"))
    };
    let mut act = Fake::default();
    let mut set = StoppedSet::default();
    respond_disk(&mut note, &[pid(1), pid(2), pid(3)], &mut act, &mut set);
    assert_eq!(calls, 1);
    assert_eq!(act.stops.len(), 3);
}

#[test]
fn respond_note_failure_never_calls_stop() {
    let mut note = || -> io::Result<PathBuf> { Err(io::Error::other("disk full")) };
    let mut act = Fake::default();
    let mut set = StoppedSet::default();
    let out = respond_disk(&mut note, &[pid(1), pid(2)], &mut act, &mut set);
    assert_eq!(out, RespondOutcome::NoteFailedNothingStopped);
    assert!(act.stops.is_empty());
    assert!(set.is_empty());
}

// ---------- 8. 選出 ----------

#[test]
fn leader_independent_per_state_dir() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let ga = try_become_leader(a.path());
    let gb = try_become_leader(b.path());
    assert!(matches!(ga, Determination::Known(Some(_))));
    assert!(matches!(gb, Determination::Known(Some(_))));
    // 同じ dir の 2 回目は取れない
    assert!(matches!(
        try_become_leader(a.path()),
        Determination::Known(None)
    ));
}

#[test]
fn space_low_exactly_ten_percent_is_not_low() {
    assert!(!space_low(Some(10), Some(100)));
    assert!(space_low(Some(9), Some(100)));
}

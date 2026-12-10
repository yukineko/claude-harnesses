//! W3 監視プロセス（pg-w3, ユーザー裁定 2026-12-10）の公開 API。
//!
//! **このファイルの中身は RED テスト作成者が置いた「スタブ」である。** 実装ではない。
//! 各関数は `tests/pg_w3_red_20261210.rs` が **落ちる** 値を返すだけで、実装者が
//! 本物に置き換える。シグネチャはテストが固定している。

use harness_core::verdict::Determination;
use std::io;
use std::path::{Path, PathBuf};

/// 監視プロセスの選出ロックの保持者（drop でロック解放）。
#[derive(Debug)]
pub struct LeaderGuard(());

/// `state_dir/monitor.lock` の排他ロックで singleton を選ぶ。
pub fn try_become_leader(_state_dir: &Path) -> Determination<Option<LeaderGuard>> {
    Determination::known(None)
}

/// PSI avg10 の三つ組。`None` は測れない。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PsiTriple {
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    pub io: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskEvent {
    None,
    Trigger,
    Resume,
}

/// ディスク起因の発火/再開を追跡する状態機械。
#[derive(Debug, Default)]
pub struct DiskTracker(());

impl DiskTracker {
    pub fn new() -> Self {
        DiskTracker(())
    }

    pub fn observe(&mut self, _s: &PsiTriple) -> DiskEvent {
        DiskEvent::Resume
    }
}

/// 診断用の vmstat サンプル。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagSample {
    pub pswpin: Option<u64>,
    pub pswpout: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Memory,
    Disk,
}

pub fn classify(before: &DiagSample, after: &DiagSample) -> Cause {
    // スタブ: わざと逆（pswpin が変わらなければ Memory）。
    if before.pswpin == after.pswpin {
        Cause::Memory
    } else {
        Cause::Disk
    }
}

pub fn space_low(_free_bytes: Option<u64>, _total_bytes: Option<u64>) -> bool {
    false
}

/// 上位 IO プロセスの測定値。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcIo {
    pub pid: u32,
    pub comm: String,
    pub io_delta: Option<u64>,
}

pub fn select_stop_targets(_procs: &[ProcIo], _self_pid: u32, _max: usize) -> Vec<u32> {
    vec![1]
}

/// 止めた対象（再開できる停止）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
    Scope(PathBuf),
    Pid { pid: u32, starttime: u64 },
}

/// 停止記録（`state_dir/stopped.json`）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoppedSet(Vec<Stopped>);

impl StoppedSet {
    pub fn load(_state_dir: &Path) -> Determination<StoppedSet> {
        Determination::known(StoppedSet(vec![Stopped::Scope(PathBuf::from("stub"))]))
    }

    pub fn push(&mut self, _t: Stopped) {}

    pub fn save(&self, _state_dir: &Path) -> io::Result<()> {
        Ok(())
    }

    /// 停止した順の逆順。
    pub fn resume_order(&self) -> Vec<Stopped> {
        self.0.clone()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub trait Actuator {
    fn stop(&mut self, t: &Stopped) -> io::Result<()>;
    fn resume(&mut self, t: &Stopped) -> io::Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RespondOutcome {
    NoteFailedNothingStopped,
    Stopped { stopped: usize, failed: usize },
}

pub fn respond_disk(
    _note: &mut dyn FnMut() -> io::Result<PathBuf>,
    _targets: &[Stopped],
    _act: &mut dyn Actuator,
    _set: &mut StoppedSet,
) -> RespondOutcome {
    RespondOutcome::Stopped {
        stopped: 0,
        failed: 0,
    }
}

/// `resumed`: 再開できた数 / `failed`: 失敗して set に残した数 /
/// `gone`: pid 不一致（もう存在しない）で再開せず set から除いた数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumeOutcome {
    pub resumed: usize,
    pub failed: usize,
    pub gone: usize,
}

pub fn pid_matches(_proc_root: &Path, _pid: u32, _starttime: u64) -> bool {
    true
}

pub fn resume_all(
    _act: &mut dyn Actuator,
    _set: &mut StoppedSet,
    _proc_root: &Path,
) -> ResumeOutcome {
    ResumeOutcome {
        resumed: 0,
        failed: 0,
        gone: 0,
    }
}

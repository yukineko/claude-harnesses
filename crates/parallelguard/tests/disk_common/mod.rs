//! disk governor テスト共通のフィクスチャ。すべて tempdir 内（実機の worktree / ディスク /
//! plugin cache には触れない）。
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use harness_core::verdict::Determination;
use parallelguard::disk::*;
use tempfile::TempDir;

pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {dir:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub fn dir_size(p: &Path) -> u64 {
    let Ok(md) = fs::symlink_metadata(p) else {
        return 0;
    };
    if md.is_dir() {
        fs::read_dir(p)
            .map(|rd| rd.flatten().map(|e| dir_size(&e.path())).sum())
            .unwrap_or(0)
    } else {
        md.len()
    }
}

pub struct World {
    pub tmp: TempDir,
    pub main: PathBuf,
    pub wt_root: PathBuf,
    pub cache: PathBuf,
    pub temp_root: PathBuf,
    pub scratch_root: PathBuf,
    pub state: PathBuf,
    pub salvage_dir: PathBuf,
}

impl World {
    pub fn new() -> World {
        let tmp = TempDir::new().unwrap();
        let r = tmp.path().to_path_buf();
        let w = World {
            main: r.join("main"),
            wt_root: r.join("wt"),
            cache: r.join("cache"),
            temp_root: r.join("temp"),
            scratch_root: r.join("scratch"),
            state: r.join("state"),
            salvage_dir: r.join("salvage"),
            tmp,
        };
        for d in [
            &w.main,
            &w.wt_root,
            &w.cache,
            &w.temp_root,
            &w.scratch_root,
            &w.state,
            &w.salvage_dir,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        git(&w.main, &["init", "-q", "-b", "main"]);
        fs::write(w.main.join("a.txt"), "base\n").unwrap();
        git(&w.main, &["add", "a.txt"]);
        git(&w.main, &["commit", "-q", "-m", "init"]);
        w
    }

    pub fn paths(&self) -> Paths {
        Paths {
            main_repo: self.main.clone(),
            main_branch: "main".into(),
            worktree_roots: vec![self.wt_root.clone()],
            temp_roots: vec![self.temp_root.clone()],
            scratchpad_roots: vec![self.scratch_root.clone()],
            state_dir: self.state.clone(),
        }
    }

    /// `main` の現在の tip から worktree（branch 名 = name）を作る。clean かつ merged の状態。
    pub fn add_worktree(&self, name: &str) -> PathBuf {
        let p = self.wt_root.join(name);
        git(
            &self.main,
            &["worktree", "add", "-q", "-b", name, p.to_str().unwrap()],
        );
        p
    }

    pub fn commit_file(&self, dir: &Path, file: &str, content: &str) {
        fs::write(dir.join(file), content).unwrap();
        git(dir, &["add", file]);
        git(dir, &["commit", "-q", "-m", &format!("edit {file}")]);
    }

    pub fn write_target(&self, wt: &Path, bytes: usize) {
        let d = wt.join("target").join("debug");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("blob.bin"), vec![7u8; bytes]).unwrap();
    }

    /// 別リポジトリ（main とは無関係）の worktree を、共有 worktree root の下に作る。
    pub fn other_repo_worktree(&self, name: &str) -> PathBuf {
        let repo = self.tmp.path().join("other-repo");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("o.txt"), "o\n").unwrap();
        git(&repo, &["add", "o.txt"]);
        git(&repo, &["commit", "-q", "-m", "o"]);
        let p = self.wt_root.join(name);
        git(
            &repo,
            &["worktree", "add", "-q", "-b", name, p.to_str().unwrap()],
        );
        p
    }

    pub fn worktree_listed(&self, wt: &Path) -> bool {
        git(&self.main, &["worktree", "list", "--porcelain"]).contains(&wt.display().to_string())
    }

    pub fn branch_exists(&self, b: &str) -> bool {
        Command::new("git")
            .args(["rev-parse", "--verify", "-q", &format!("refs/heads/{b}")])
            .current_dir(&self.main)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

// ---- fakes -------------------------------------------------------------

/// ディスクのシミュレータ。free = capacity - (監視ディレクトリの総サイズ)。
/// 実際にファイルが消えると free が増える（削除が観測可能な形で効く）。
pub struct SimDisk {
    pub watch: Vec<PathBuf>,
    pub capacity: Cell<u64>,
}

impl SimDisk {
    pub fn used(&self) -> u64 {
        self.watch.iter().map(|p| dir_size(p)).sum()
    }
    /// いまの空きがちょうど `bytes` になるよう capacity を設定する。
    pub fn set_free(&self, bytes: u64) {
        self.capacity.set(self.used() + bytes);
    }
}

impl FreeProbe for SimDisk {
    fn free_bytes(&self, _mount: &Path) -> Determination<u64> {
        Determination::known(self.capacity.get().saturating_sub(self.used()))
    }
}

pub struct FixedProbe(pub HashMap<PathBuf, Determination<u64>>);

impl FreeProbe for FixedProbe {
    fn free_bytes(&self, m: &Path) -> Determination<u64> {
        self.0
            .get(m)
            .cloned()
            .unwrap_or_else(|| Determination::undetermined("no such mount in fixture"))
    }
}

#[derive(Default)]
pub struct RecPauser {
    pub fail: bool,
    pub calls: RefCell<Vec<&'static str>>,
}

impl RecPauser {
    pub fn is_paused(&self) -> bool {
        self.calls.borrow().last() == Some(&"pause")
    }
    pub fn count(&self, what: &str) -> usize {
        self.calls.borrow().iter().filter(|c| **c == what).count()
    }
}

impl Pauser for RecPauser {
    fn pause(&self) -> io::Result<()> {
        if self.fail {
            return Err(io::Error::other("fixture: pause failed"));
        }
        self.calls.borrow_mut().push("pause");
        Ok(())
    }
    fn resume(&self) -> io::Result<()> {
        self.calls.borrow_mut().push("resume");
        Ok(())
    }
}

pub struct Live(pub RefCell<Determination<Vec<PathBuf>>>);

impl Live {
    pub fn none() -> Live {
        Live(RefCell::new(Determination::known(vec![])))
    }
    pub fn paths(v: Vec<PathBuf>) -> Live {
        Live(RefCell::new(Determination::known(v)))
    }
    pub fn unknown() -> Live {
        Live(RefCell::new(Determination::undetermined(
            "fixture: liveness unknown",
        )))
    }
    pub fn set(&self, d: Determination<Vec<PathBuf>>) {
        *self.0.borrow_mut() = d;
    }
}

impl Liveness for Live {
    fn live_paths(&self) -> Determination<Vec<PathBuf>> {
        self.0.borrow().clone()
    }
}

pub struct FakeCache(pub RefCell<Determination<Vec<PathBuf>>>);

impl FakeCache {
    pub fn stale(v: Vec<PathBuf>) -> FakeCache {
        FakeCache(RefCell::new(Determination::known(v)))
    }
}

impl PluginCache for FakeCache {
    fn stale_versions(&self) -> Determination<Vec<PathBuf>> {
        self.0.borrow().clone()
    }
}

/// put が常に失敗する salvage。
pub struct FailingSalvage;

impl Salvage for FailingSalvage {
    fn put(&self, _: &str, _: &[u8]) -> io::Result<()> {
        Err(io::Error::other("fixture: salvage disk full"))
    }
    fn get(&self, _: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::other("fixture: nothing stored"))
    }
}

/// put は成功を返すが、読み戻すと別の内容になる salvage（書けたが検証できない）。
pub struct CorruptingSalvage(pub DirSalvage);

impl Salvage for CorruptingSalvage {
    fn put(&self, name: &str, _bytes: &[u8]) -> io::Result<()> {
        self.0.put(name, b"corrupted")
    }
    fn get(&self, name: &str) -> io::Result<Vec<u8>> {
        self.0.get(name)
    }
}

/// 1 テスト分の注入物一式。
pub struct Ctx {
    pub sim: SimDisk,
    pub pauser: RecPauser,
    pub live: Live,
    pub cache: FakeCache,
    pub salvage: Box<dyn Salvage>,
}

impl Ctx {
    pub fn new(w: &World) -> Ctx {
        Ctx {
            sim: SimDisk {
                watch: vec![
                    w.main.clone(),
                    w.wt_root.clone(),
                    w.cache.clone(),
                    w.temp_root.clone(),
                    w.scratch_root.clone(),
                ],
                capacity: Cell::new(0),
            },
            pauser: RecPauser::default(),
            live: Live::none(),
            cache: FakeCache::stale(vec![]),
            salvage: Box::new(DirSalvage::new(w.salvage_dir.clone())),
        }
    }
    pub fn ports(&self) -> Ports<'_> {
        Ports {
            probe: &self.sim,
            pauser: &self.pauser,
            salvage: self.salvage.as_ref(),
            liveness: &self.live,
            plugin_cache: &self.cache,
        }
    }
}

pub fn cfg(t1: u64, t2: u64) -> Config {
    Config {
        mounts: vec![PathBuf::from("/sim")],
        thresholds: Thresholds::new(t1, t2).unwrap(),
    }
}

/// どれだけ片付けても届かない閾値（L4 まで昇格させる）。
pub fn unreachable_cfg() -> Config {
    cfg(u64::MAX / 2, u64::MAX / 4)
}

pub fn deleted(events: &[Event]) -> Vec<Target> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Deleted { target, .. } => Some(target.clone()),
            _ => None,
        })
        .collect()
}

pub fn kept_whats(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Kept { what, .. } => Some(what.clone()),
            _ => None,
        })
        .collect()
}

pub fn salvage_name_of(events: &[Event], t: &Target) -> Option<String> {
    events.iter().find_map(|e| match e {
        Event::Deleted {
            target, salvaged, ..
        } if target == t => salvaged.clone(),
        _ => None,
    })
}

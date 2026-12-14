// Integration-test support: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t10 R1/R2 のテストが共有する fixture（独立したテスト作者が書く。CLAUDE.md §2(a)）。
//!
//! `fde evidence pass|red` を CLI として黒箱で叩き、CMD が一時 HOME 下のキャッシュに
//! 書けたか（pass: exit 0 で記録 / exit 1 で記録なし）、exit 2 と CMD 未実行を観測する。
//!
//! - 書き込みはすべて `std::env::temp_dir()` 配下（target・state・spec・HOME・decoy）。
//! - ネットワークと npm 等の実ツールは使わない。CMD は `touch` / `mkdir -p` / `sh -c` だけ。
//! - プロファイルの基準ホームは cargo feature `test-home` の下で環境変数 `FDE_TEST_HOME`。
//!   既定では `FDE_TEST_HOME` も env の `HOME` も効かない（実際のアカウントホームが基準）。
//! - マーカー（package.json 等）は **批准前に commit** する。批准時の sha のツリーで判定するため。
//! - CMD の書き込み先が拒否されたのか（exit 1）と、そもそも CMD が走らなかったのか（exit 2）を
//!   区別するため、CMD は必ず先に `<root>/cmd-ran` を作る（root は常に書ける）。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::common::{
    code, fde_bin, git, show, snapshot_files, spec_toml, stderr, TempPlace, TempRepo,
    SESSION_ID_VAR, TEST_SESSION_ID,
};

/// 呼び出し元の env から漏れてはならない変数（キャッシュ場所の上書き・git の漏れ）。
const SCRUB_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "npm_config_cache",
    "NPM_CONFIG_CACHE",
    "YARN_CACHE_FOLDER",
    "PIP_CACHE_DIR",
    "UV_CACHE_DIR",
    "GRADLE_USER_HOME",
    "FDE_TEST_HOME",
];

pub struct Opts<'a> {
    /// 批准前に commit するマーカーファイル名（中身は `{}`）。
    pub committed: &'a [&'a str],
    /// true なら target は main repo の linked worktree。
    pub worktree: bool,
    /// Some(rel) なら FDE_STATE_DIR を `$HOME/<rel>` にする。
    pub state_in_home: Option<&'a str>,
}

pub struct Fx {
    pub main: TempRepo,
    /// fde を走らせる cwd（main repo か linked worktree の root）。
    pub root: PathBuf,
    pub state: PathBuf,
    /// 基準ホーム（`FDE_TEST_HOME` に渡す）。
    pub home: TempPlace,
    /// 環境変数 HOME に渡す別の場所。symlink の先などにも使う。
    pub other: TempPlace,
    _wt_holder: Option<TempPlace>,
    _state_holder: Option<TempPlace>,
    _spec_dir: TempPlace,
}

impl Fx {
    pub fn new(committed: &[&str]) -> Fx {
        Fx::build(Opts {
            committed,
            worktree: false,
            state_in_home: None,
        })
    }

    pub fn build(o: Opts) -> Fx {
        let main = TempRepo::new();
        let home = TempPlace::new("fde-t10-home-");
        let other = TempPlace::new("fde-t10-other-");
        let spec_dir = TempPlace::new("fde-t10-spec-");
        let (root, wt_holder) = if o.worktree {
            let holder = TempPlace::new("fde-t10-wt-");
            let wt = holder.path.join("wt");
            git(
                &main.root,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "fde-t10-wt",
                    wt.to_str().unwrap(),
                ],
            );
            git(&wt, &["config", "user.name", "fde-test"]);
            git(&wt, &["config", "user.email", "fde-test@example.invalid"]);
            (wt.canonicalize().unwrap(), Some(holder))
        } else {
            (main.root.clone(), None)
        };
        let (state, state_holder) = match o.state_in_home {
            Some(rel) => {
                let p = home.path.join(rel);
                fs::create_dir_all(&p).unwrap();
                (p, None)
            }
            None => {
                let h = TempPlace::new("fde-t10-state-");
                (h.path.clone(), Some(h))
            }
        };
        for f in o.committed {
            fs::write(root.join(f), "{}\n").unwrap();
        }
        if !o.committed.is_empty() {
            let mut a = vec!["add"];
            a.extend(o.committed.iter().copied());
            git(&root, &a);
            git(&root, &["commit", "-q", "-m", "markers"]);
        }
        let spec = spec_dir.path.join("spec.toml");
        fs::write(&spec, spec_toml("t10", &[("R1", "first")])).unwrap();
        let fx = Fx {
            main,
            root,
            state,
            home,
            other,
            _wt_holder: wt_holder,
            _state_holder: state_holder,
            _spec_dir: spec_dir,
        };
        let sp = spec.to_str().unwrap();
        let b = fx.fde(&["begin", "--spec", sp]);
        assert_eq!(code(&b), Some(0), "fde begin: {}", show(&b));
        let r = fx.fde(&["ratify", "--spec", sp]);
        assert_eq!(code(&r), Some(0), "fde ratify: {}", show(&r));
        let s = fx.fde(&["status"]);
        assert_eq!(code(&s), Some(0), "ratified: {}", show(&s));
        fx
    }

    fn command(&self, args: &[&str], env: &[(&str, &Path)]) -> Output {
        let mut c = Command::new(fde_bin());
        c.current_dir(&self.root)
            .args(args)
            .env("FDE_STATE_DIR", &self.state)
            .env(SESSION_ID_VAR, TEST_SESSION_ID);
        for v in SCRUB_ENV {
            c.env_remove(v);
        }
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().expect("spawn fde")
    }

    pub fn fde(&self, args: &[&str]) -> Output {
        self.command(args, &[])
    }

    /// 既定の env: `FDE_TEST_HOME` = 一時 HOME、`HOME` = 別の場所（基準が FDE_TEST_HOME であることも観測する）。
    pub fn base_env(&self) -> Vec<(&'static str, PathBuf)> {
        vec![
            ("FDE_TEST_HOME", self.home.path.clone()),
            ("HOME", self.other.path.clone()),
        ]
    }

    /// `fde evidence <kind> --req R1 --cmd CMD`。`extra` は base_env の後に適用（上書き可）。
    pub fn evidence(&self, kind: &str, cmd: &str, extra: &[(&str, &Path)]) -> Output {
        let base = self.base_env();
        let mut env: Vec<(&str, &Path)> = base.iter().map(|(k, v)| (*k, v.as_path())).collect();
        env.extend(extra.iter().copied());
        self.command(&["evidence", kind, "--req", "R1", "--cmd", cmd], &env)
    }

    /// env を base_env なしで完全に指定する（既定ビルドの検査用）。
    pub fn evidence_raw_env(&self, kind: &str, cmd: &str, env: &[(&str, &Path)]) -> Output {
        self.command(&["evidence", kind, "--req", "R1", "--cmd", cmd], env)
    }

    pub fn h(&self, rel: &str) -> PathBuf {
        self.home.path.join(rel)
    }

    pub fn mk(&self, rel: &str) -> PathBuf {
        let p = self.h(rel);
        fs::create_dir_all(&p).unwrap();
        p
    }

    pub fn ran_path(&self) -> PathBuf {
        self.root.join("cmd-ran")
    }

    pub fn cmd_ran(&self) -> bool {
        self.ran_path().exists()
    }

    pub fn reset_ran(&self) {
        let _ = fs::remove_file(self.ran_path());
    }

    /// `touch <root>/cmd-ran && touch <target>`。
    pub fn touch_cmd(&self, target: &Path) -> String {
        format!(
            "touch {} && touch {}",
            self.ran_path().display(),
            target.display()
        )
    }

    /// `touch <root>/cmd-ran && mkdir -p <dir> && touch <dir>/probe`。
    pub fn mkdir_touch_cmd(&self, dir: &Path) -> String {
        format!(
            "touch {} && mkdir -p {} && touch {}/probe",
            self.ran_path().display(),
            dir.display(),
            dir.display()
        )
    }

    /// 記録された evidence の件数（ledger が無ければ 0）。
    pub fn records(&self) -> usize {
        for (p, bytes) in snapshot_files(&self.state) {
            if p.file_name().is_some_and(|n| n == "evidence.json") {
                let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                return v["records"].as_array().map(|a| a.len()).unwrap_or(0);
            }
        }
        0
    }

    pub fn state_snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        snapshot_files(&self.state)
    }

    /// 肯定: pass が exit 0 で記録され、target に書けて、プロファイル行が stderr に出る側の共通検査。
    pub fn assert_pass_writes(&self, target: &Path, extra: &[(&str, &Path)], what: &str) -> Output {
        self.reset_ran();
        let before = self.records();
        let out = self.evidence("pass", &self.touch_cmd(target), extra);
        assert_eq!(
            code(&out),
            Some(0),
            "{what}: pass must be recorded: {}",
            show(&out)
        );
        assert!(self.cmd_ran(), "{what}: CMD must have run: {}", show(&out));
        assert!(
            target.exists(),
            "{what}: {target:?} must be written: {}",
            show(&out)
        );
        assert_eq!(self.records(), before + 1, "{what}: one record added");
        out
    }

    /// 拒否: CMD は走ったが書き込みが拒否され、pass は exit 1・記録なし。
    pub fn assert_pass_refused(
        &self,
        target: &Path,
        extra: &[(&str, &Path)],
        what: &str,
    ) -> Output {
        self.reset_ran();
        let before = self.records();
        let out = self.evidence("pass", &self.touch_cmd(target), extra);
        assert_eq!(
            code(&out),
            Some(1),
            "{what}: pass must exit 1: {}",
            show(&out)
        );
        assert_no_usage(&out, what);
        assert!(
            self.cmd_ran(),
            "{what}: CMD must have run (refused write, not skipped): {}",
            show(&out)
        );
        assert!(
            !target.exists(),
            "{what}: {target:?} must not be written: {}",
            show(&out)
        );
        assert_eq!(self.records(), before, "{what}: nothing recorded");
        out
    }

    /// 判定不能: exit 2、CMD 未実行、記録なし、state と HOME のツリーが変わらない。
    pub fn assert_exit2(&self, extra: &[(&str, &Path)], what: &str) -> Output {
        self.reset_ran();
        let state_before = self.state_snapshot();
        let home_before = tree(&self.home.path);
        let other_before = tree(&self.other.path);
        let probe = self.other.path.join("never-written");
        let out = self.evidence("pass", &self.touch_cmd(&probe), extra);
        assert_eq!(code(&out), Some(2), "{what}: must exit 2: {}", show(&out));
        assert_no_usage(&out, what);
        assert!(
            !self.cmd_ran(),
            "{what}: the CMD must not have run: {}",
            show(&out)
        );
        assert!(!probe.exists());
        assert_eq!(
            state_before,
            self.state_snapshot(),
            "{what}: nothing recorded"
        );
        assert_eq!(self.records(), 0, "{what}: no record");
        assert_eq!(
            home_before,
            tree(&self.home.path),
            "{what}: nothing created under HOME"
        );
        assert_eq!(
            other_before,
            tree(&self.other.path),
            "{what}: nothing created elsewhere"
        );
        out
    }
}

/// clap の usage エラーでたまたま 2 になったものを exit 2 の根拠にしない。
pub fn assert_no_usage(out: &Output, what: &str) {
    let e = stderr(out);
    assert!(
        !e.contains("Usage:") && !e.contains("unexpected argument"),
        "{what}: a clap usage error is not the expected failure: {}",
        show(out)
    );
}

/// ディレクトリツリー（symlink は辿らない）。`相対パス -> 種別(+symlink 先)`。
pub fn tree(dir: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(base: &Path, d: &Path, out: &mut BTreeMap<PathBuf, String>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for ent in rd {
            let p = ent.unwrap().path();
            let rel = p.strip_prefix(base).unwrap().to_path_buf();
            let md = fs::symlink_metadata(&p).unwrap();
            if md.file_type().is_symlink() {
                out.insert(rel, format!("symlink->{:?}", fs::read_link(&p).unwrap()));
            } else if md.is_dir() {
                out.insert(rel, "dir".into());
                walk(base, &p, out);
            } else {
                out.insert(rel, format!("file:{}", md.len()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// stderr に `fde: sandbox profiles:` の行があり、profile 名とマーカー名を含む。
pub fn assert_profile_line(out: &Output, profile: &str, marker: &str, what: &str) {
    let e = stderr(out);
    let line = e
        .lines()
        .find(|l| l.contains("fde: sandbox profiles:"))
        .unwrap_or_else(|| panic!("{what}: no `fde: sandbox profiles:` line: {}", show(out)));
    assert!(
        line.contains(profile),
        "{what}: line lacks {profile}: {line}"
    );
    assert!(line.contains(marker), "{what}: line lacks {marker}: {line}");
}

pub fn assert_no_profile_line(out: &Output, what: &str) {
    assert!(
        !stderr(out).contains("fde: sandbox profiles:"),
        "{what}: no profile line expected: {}",
        show(out)
    );
}

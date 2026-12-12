// Shared fixture for the delegated push-grant tests (R1-R3). Integration-test only.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use sha2::{Digest, Sha256};

#[path = "../common/mod.rs"]
pub mod common;
pub use common::{git, TempPlace};

pub const URL: &str = "https://example.invalid/org/repo.git";
pub const REF: &str = "refs/heads/main";

pub fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A temp account home, a temp state dir, a fake overwatch on PATH, an empty
/// global gitconfig, and a git repo on `main` with a fast-forward-able tip.
pub struct Fx {
    pub home: TempPlace,
    pub state: TempPlace,
    pub bin: TempPlace,
    pub cfg: TempPlace,
    pub repo: TempPlace,
    pub old_sha: String,
    pub sha: String,
}

impl Fx {
    pub fn new() -> Self {
        let home = TempPlace::new("pd-home-");
        let state = TempPlace::new("pd-state-");
        let bin = TempPlace::new("pd-bin-");
        let cfg = TempPlace::new("pd-cfg-");
        let repo = TempPlace::new("pd-repo-");
        fs::write(cfg.path.join("gitconfig"), "").unwrap();
        // fake overwatch: logs argv, answers recorded:true
        let log = bin.path.join("overwatch.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\npwd >> {}\necho '{{\"recorded\":true}}'\n",
            log.display(),
            log.display()
        );
        let ow = bin.path.join("overwatch");
        fs::write(&ow, script).unwrap();
        fs::set_permissions(&ow, fs::Permissions::from_mode(0o755)).unwrap();

        let r = &repo.path;
        git(r, &["init", "-q", "-b", "main"]);
        git(r, &["config", "user.name", "pd"]);
        git(r, &["config", "user.email", "pd@example.invalid"]);
        git(r, &["config", "commit.gpgsign", "false"]);
        git(r, &["remote", "add", "origin", URL]);
        fs::write(r.join("a.txt"), "1\n").unwrap();
        git(r, &["add", "a.txt"]);
        git(r, &["commit", "-q", "-m", "one"]);
        let old_sha = git(r, &["rev-parse", "HEAD"]).trim().to_string();
        git(r, &["update-ref", "refs/remotes/origin/main", &old_sha]);
        fs::write(r.join("a.txt"), "2\n").unwrap();
        git(r, &["commit", "-q", "-am", "two"]);
        let sha = git(r, &["rev-parse", "refs/heads/main"]).trim().to_string();
        let fx = Fx {
            home,
            state,
            bin,
            cfg,
            repo,
            old_sha,
            sha,
        };
        fx.write_push_toml(&format!("remotes = [\"{URL}\"]\n"));
        fx
    }

    pub fn fde_dir(&self) -> PathBuf {
        self.home.path.join(".fde")
    }
    pub fn grants_dir(&self) -> PathBuf {
        self.fde_dir().join("push-grants")
    }
    pub fn overwatch_log(&self) -> String {
        fs::read_to_string(self.bin.path.join("overwatch.log")).unwrap_or_default()
    }

    pub fn write_push_toml(&self, text: &str) {
        fs::create_dir_all(self.fde_dir()).unwrap();
        let p = self.fde_dir().join("push.toml");
        let _ = fs::remove_dir_all(&p);
        let _ = fs::remove_file(&p);
        fs::write(p, text).unwrap();
    }

    /// Number of grant files currently written.
    pub fn grant_count(&self) -> usize {
        match fs::read_dir(self.grants_dir()) {
            Ok(rd) => rd.filter_map(Result::ok).count(),
            Err(_) => 0,
        }
    }

    pub fn grant_path(&self, sha: &str, rref: &str) -> PathBuf {
        self.grants_dir()
            .join(format!("{sha}-{}.json", sha256_hex(rref)))
    }

    pub fn verdict(&self) -> serde_json::Value {
        serde_json::json!({
            "decision": "push",
            "author": "implementer-a",
            "verifier": "verifier-b",
            "remote_url": URL,
            "ref": REF,
            "sha": self.sha,
            "rationale": "targeted tests green, no secrets",
            "findings": [
                {"id": "F1", "status": "CONFIRMED", "claim": "c", "resolution": "fixed in abc", "refutation_evidence": ""}
            ]
        })
    }

    /// Write `v` as the verdict file (outside the repo) and return its path.
    pub fn write_verdict(&self, v: &serde_json::Value) -> PathBuf {
        let p = self.state.path.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
        p
    }

    pub fn cmd(&self, cwd: &Path) -> Command {
        let mut c = Command::new(common::fde_bin());
        let path = format!(
            "{}:{}",
            self.bin.path.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        c.current_dir(cwd)
            .env("HOME", &self.home.path)
            .env("FDE_TEST_GRANT_HOME", &self.home.path)
            .env("FDE_STATE_DIR", &self.state.path)
            .env("GIT_CONFIG_GLOBAL", self.cfg.path.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("PATH", path);
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        c
    }

    /// `fde push-grant <flags..> URL REF SHA` from the fixture repo.
    pub fn push_grant_args(&self, args: &[&str]) -> Output {
        self.cmd(&self.repo.path)
            .arg("push-grant")
            .args(args)
            .output()
            .expect("spawn fde")
    }

    /// Delegated grant for explicit (url, ref, sha) with verdict file `vp`.
    pub fn delegated(&self, vp: &Path, url: &str, rref: &str, sha: &str) -> Output {
        self.push_grant_args(&[
            "--delegated",
            "--verdict",
            vp.to_str().unwrap(),
            url,
            rref,
            sha,
        ])
    }

    /// Delegated grant for the fixture's own url/ref/sha with a valid verdict.
    pub fn delegated_ok(&self) -> Output {
        let vp = self.write_verdict(&self.verdict());
        self.delegated(&vp, URL, REF, &self.sha.clone())
    }
}

pub fn code(out: &Output) -> Option<i32> {
    out.status.code()
}

pub fn show(out: &Output) -> String {
    common::show(out)
}

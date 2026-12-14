// Shared fixture for push_delegate_review.rs (R5) and push_delegate_config.rs (R6).
// Spec fde-delegate-all; every helper is test-only. unwrap/expect/panic are intended.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub const URL: &str = "https://example.invalid/acme/widgets.git";
pub const REF: &str = "refs/heads/main";

pub struct Fx {
    pub home: tempfile::TempDir,
    pub repo: tempfile::TempDir,
    pub aux: tempfile::TempDir,
    pub state: tempfile::TempDir,
    pub sha: String,
    pub verdict: PathBuf,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// A temp account home, a temp main-worktree repo whose `main` fast-forwards its
/// remote-tracking ref, a verdict file outside the repo, and a temp state dir.
/// `push_toml` is the body written to `<home>/.fde/push.toml` (None = no file).
pub fn fixture(push_toml: Option<&str>) -> Fx {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let aux = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let r = repo.path();
    git(r, &["init", "-q", "-b", "main"]);
    git(r, &["commit", "-q", "--allow-empty", "-m", "c1"]);
    let c1 = git(r, &["rev-parse", "HEAD"]);
    git(r, &["update-ref", "refs/remotes/origin/main", &c1]);
    git(r, &["commit", "-q", "--allow-empty", "-m", "c2"]);
    let sha = git(r, &["rev-parse", "refs/heads/main"]);
    if let Some(body) = push_toml {
        fs::create_dir_all(home.path().join(".fde")).unwrap();
        fs::write(home.path().join(".fde/push.toml"), body).unwrap();
    }
    let verdict = aux.path().join("verdict.json");
    let v = serde_json::json!({
        "decision": "push",
        "author": "author-agent",
        "verifier": "verifier-agent",
        "remote_url": URL,
        "ref": REF,
        "sha": sha,
        "rationale": "reviewed; targeted tests green",
        "findings": [{
            "id": "F1", "status": "REFUTED", "claim": "unreviewed commit",
            "resolution": "", "refutation_evidence": "git log shows it reviewed"
        }]
    });
    fs::write(&verdict, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    Fx {
        home,
        repo,
        aux,
        state,
        sha,
        verdict,
    }
}

pub fn remotes_toml(extra: &str) -> String {
    format!("remotes = [\"{URL}\"]\n{extra}")
}

impl Fx {
    pub fn grants_dir(&self) -> PathBuf {
        self.home.path().join(".fde/push-grants")
    }
    pub fn grant_files(&self) -> Vec<PathBuf> {
        match fs::read_dir(self.grants_dir()) {
            Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }
    pub fn verdict_sha256(&self) -> String {
        let b = fs::read(&self.verdict).unwrap();
        Sha256::digest(&b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect()
    }
    pub fn main_worktree(&self) -> PathBuf {
        fs::canonicalize(self.repo.path()).unwrap()
    }

    /// Install a fake `overwatch` in `<aux>/fakebin`. It logs argv (one per line),
    /// cwd, and whether a grant file already existed; prints `stdout`; exits `code`.
    pub fn fake_overwatch(&self, stdout: &str, code: i32) -> PathBuf {
        let bin = self.aux.path().join("fakebin");
        fs::create_dir_all(&bin).unwrap();
        let log = self.aux.path().join("ow");
        fs::create_dir_all(&log).unwrap();
        let script = format!(
            "#!/bin/sh\n\
             [ \"$1\" = --version ] && exit 0\n\
             for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{log}/argv.log'; done\n\
             pwd -P >> '{log}/cwd.log'\n\
             if [ -n \"$(ls -A '{grants}' 2>/dev/null)\" ]; then echo yes >> '{log}/grant_present.log'; else echo no >> '{log}/grant_present.log'; fi\n\
             printf '%s' '{stdout}'\n\
             exit {code}\n",
            log = log.display(),
            grants = self.grants_dir().display(),
        );
        let p = bin.join("overwatch");
        fs::write(&p, script).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }
    pub fn ow_log(&self, name: &str) -> String {
        fs::read_to_string(self.aux.path().join("ow").join(name)).unwrap_or_default()
    }
    pub fn ow_argv(&self) -> Vec<String> {
        self.ow_log("argv.log")
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Run `fde push-grant --delegated ...` from the main worktree with PATH =
    /// `path_dirs` + system dirs. `url`/`reff`/`sha` are the positional args.
    pub fn push_grant(&self, path_dirs: &[&Path]) -> Output {
        self.push_grant_in(path_dirs, self.repo.path())
    }

    /// Same as `push_grant` but run with `cwd` as the working directory.
    pub fn push_grant_in(&self, path_dirs: &[&Path], cwd: &Path) -> Output {
        let mut path = String::new();
        for d in path_dirs {
            path.push_str(&d.display().to_string());
            path.push(':');
        }
        path.push_str("/usr/bin:/bin");
        Command::new(env!("CARGO_BIN_EXE_fde"))
            .args(["push-grant", "--delegated", "--verdict"])
            .arg(&self.verdict)
            .args([URL, REF, &self.sha])
            .current_dir(cwd)
            .env("HOME", self.home.path())
            .env("FDE_TEST_GRANT_HOME", self.home.path())
            .env("FDE_STATE_DIR", self.state.path())
            .env("PATH", path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("HARNESS_SANDBOX_HOME")
            .output()
            .unwrap()
    }
}

pub fn text(o: &Output) -> String {
    format!(
        "exit={:?} stdout={} stderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

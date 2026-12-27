#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review R82-1 (want 4e7485ea): the reset --hard clobber check lowercases with
//! Rust `to_lowercase`, which disagrees with APFS folding (ß/ss, Σ/ς), so the real reset
//! overwrites an ignored local file. Master decision (fail-closed): any non-ASCII path
//! involved -> deny. Target commits are built with plumbing (temporary index).
//! DOES NOT PROVE: NFC/NFD normalization pairs, subagent payloads.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Fx {
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl Fx {
    /// Primary checkout on `main` with two commits: `c1` then `c2` (HEAD = c2).
    /// Branch `other` points at c1 (so it does NOT contain HEAD) until a test moves it.
    fn new(name: &str) -> Fx {
        let base = neutral_base::neutral_base()
            .join("reset_hard_unicode_r82_1")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let repo = base.join("src/repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("tracked.txt"), "c1\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "c1"]);
        git(&repo, &["branch", "other"]);
        std::fs::write(repo.join("tracked.txt"), "c2\n").unwrap();
        git(&repo, &["commit", "-q", "-am", "c2"]);
        assert!(repo.join(".git").is_dir(), "primary checkout has .git dir");
        Fx { base, home, repo }
    }

    fn bash_in(&self, cwd: &Path, command: &str) -> String {
        let payload = serde_json::json!({
            "session_id": "reset-r82-1",
            "hook_event_name": "PreToolUse",
            "cwd": cwd.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        })
        .to_string();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        git_env::scrub(&mut cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", cwd)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("TMPDIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .current_dir(&self.base);
        let out = bounded::run_bounded(&mut cmd, payload.as_bytes(), bounded::HOOK_DEADLINE);
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn bash(&self, command: &str) -> String {
        self.bash_in(&self.repo.clone(), command)
    }
}

fn verdict(out: &str) -> &'static str {
    if out.trim().is_empty() {
        "allow"
    } else if out.contains("former Ask, denied for autonomous operation") {
        "ask"
    } else if out.contains(r#""permissionDecision":"deny""#) {
        "deny"
    } else if out.contains(r#""permissionDecision":"ask""#) {
        "ask"
    } else {
        "other"
    }
}

/// Run git (optionally with a temporary index) and return trimmed stdout.
fn git_out(dir: &Path, index: Option<&Path>, args: &[&str]) -> String {
    let mut cmd = git_env::pinned(dir);
    cmd.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    if let Some(ix) = index {
        cmd.env("GIT_INDEX_FILE", ix);
    }
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Make branch `other` additionally track `path` (exact case), built with plumbing and a
/// temporary index so the working tree / FS case-folding is never involved. HEAD stays c2.
fn other_tracks(f: &Fx, path: &str) {
    let blob_src = f.base.join("blob.txt");
    std::fs::write(&blob_src, "tracked\n").unwrap();
    let blob = git_out(
        &f.repo,
        None,
        &["hash-object", "-w", blob_src.to_str().unwrap()],
    );
    let idx = f.base.join("tmp-index");
    git_out(&f.repo, Some(&idx), &["read-tree", "other"]);
    let ci = format!("100644,{blob},{path}");
    git_out(
        &f.repo,
        Some(&idx),
        &["update-index", "--add", "--cacheinfo", &ci],
    );
    let tree = git_out(&f.repo, Some(&idx), &["write-tree"]);
    let commit = git_out(
        &f.repo,
        None,
        &["commit-tree", &tree, "-p", "other", "-m", "other adds path"],
    );
    git_out(&f.repo, None, &["update-ref", "refs/heads/other", &commit]);
}

/// Commit a .gitignore on main (HEAD moves), keep HEAD alive on `backup`, then create
/// the local ignored file `local` (relative path, parents created).
fn ignore_and_keep(f: &Fx, ignore: &str, local: &str) {
    std::fs::write(f.repo.join(".gitignore"), format!("{ignore}\n")).unwrap();
    git(&f.repo, &["add", ".gitignore"]);
    git(&f.repo, &["commit", "-q", "-m", "ignore"]);
    git(&f.repo, &["branch", "backup"]);
    let p = f.repo.join(local);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "MY LOCAL SECRET\n").unwrap();
}

fn local_intact(f: &Fx, local: &str) -> bool {
    std::fs::read_to_string(f.repo.join(local)).ok().as_deref() == Some("MY LOCAL SECRET\n")
}

// ---------------------------------------------------------------- DENY (RED at HEAD)

fn deny_case(name: &str, tracked: &str, ignored: &str) {
    let f = Fx::new(name);
    other_tracks(&f, tracked);
    ignore_and_keep(&f, ignored, ignored);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (1) Target `STRASSE.env`, ignored `straße.env` (APFS folds ß to ss).
#[test]
fn upper_ascii_vs_sharp_s_is_deny() {
    deny_case("deny_strasse_upper", "STRASSE.env", "straße.env");
}

/// (2) Reverse of (1).
#[test]
fn sharp_s_vs_upper_ascii_is_deny() {
    deny_case("deny_strasse_sharp", "straße.env", "STRASSE.env");
}

/// (3) Final sigma vs capital sigma.
#[test]
fn final_sigma_vs_capital_sigma_is_deny() {
    deny_case("deny_sigma", "Σ.env", "ς.env");
}

/// (4) Any non-ASCII local ignored path is refused even when the target tracks only
/// ASCII (master decision). Control if it already denies at HEAD.
#[test]
fn non_ascii_ignored_local_is_deny() {
    deny_case("deny_non_ascii_local", "a.txt", "メモ.txt");
}

// ---------------------------------------------------------------- ALLOW control

/// All-ASCII ignored file, target tracks a different name: still allowed.
#[test]
fn all_ascii_distinct_name_is_allow() {
    let f = Fx::new("allow_ascii");
    other_tracks(&f, "Other.env");
    ignore_and_keep(&f, "secret.env", "secret.env");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "allow", "got {out}");
    assert!(local_intact(&f, "secret.env"));
}

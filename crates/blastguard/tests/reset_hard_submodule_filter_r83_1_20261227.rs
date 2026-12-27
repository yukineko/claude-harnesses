#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review R83-1 (want 4e7485ea): with `submodule.recurse=true`, `git reset --hard
//! other` recurses into submodule `sm`; `other` moves the gitlink to a commit that tracks
//! `secret`, overwriting an ignored `sm/secret` (ignored via .git/modules/sm/info/exclude).
//! Master decision (fail-closed): deny whenever HEAD's or the target's tree has a gitlink
//! (mode 160000) or a .gitmodules, or a .gitattributes in either declares `filter=`.
//! DOES NOT PROVE: the data loss itself (only the verdict), clean/smudge filter execution,
//! .gitattributes under a nested path (only root is exercised).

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
            .join("reset_hard_submodule_r83_1")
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
            "session_id": "reset-r83-1",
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

/// Make branch `other` additionally track `path` with `content` (plumbing, temp index).
fn other_tracks_content(f: &Fx, path: &str, content: &str) {
    let blob_src = f.base.join("blob2.txt");
    std::fs::write(&blob_src, content).unwrap();
    let blob = git_out(
        &f.repo,
        None,
        &["hash-object", "-w", blob_src.to_str().unwrap()],
    );
    let idx = f.base.join("tmp-index2");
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
        &["commit-tree", &tree, "-p", "other", "-m", "other adds file"],
    );
    git_out(&f.repo, None, &["update-ref", "refs/heads/other", &commit]);
}

/// Reviewer's fixture: submodule `sm` at s1 in HEAD (main, kept by `backup`), `other` moves
/// the gitlink to s2 which tracks `secret`; local ignored `sm/secret` exists.
fn submodule_fixture(f: &Fx, recurse: bool) {
    let sub = f.base.join("subsrc");
    std::fs::create_dir_all(&sub).unwrap();
    git(&sub, &["init", "-q", "-b", "main"]);
    std::fs::write(sub.join("f"), "1\n").unwrap();
    git(&sub, &["add", "-A"]);
    git(&sub, &["commit", "-q", "-m", "s1"]);
    let s1 = git_out(&sub, None, &["rev-parse", "HEAD"]);
    std::fs::write(sub.join("secret"), "from-upstream\n").unwrap();
    git(&sub, &["add", "-f", "secret"]);
    git(&sub, &["commit", "-q", "-m", "s2"]);
    let s2 = git_out(&sub, None, &["rev-parse", "HEAD"]);
    git(&sub, &["checkout", "-q", &s1]);

    let r = &f.repo;
    let subp = sub.to_str().unwrap();
    git(
        r,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            subp,
            "sm",
        ],
    );
    let sm = r.join("sm");
    git(&sm, &["checkout", "-q", &s1]);
    git(r, &["add", "-A"]);
    git(r, &["commit", "-q", "-m", "add sm at s1"]);
    git(r, &["checkout", "-q", "-B", "other"]);
    git(&sm, &["fetch", "-q", "origin"]);
    git(&sm, &["checkout", "-q", &s2]);
    git(r, &["add", "sm"]);
    git(r, &["commit", "-q", "-m", "sm at s2"]);
    git(r, &["checkout", "-q", "main"]);
    git(&sm, &["checkout", "-q", &s1]);
    git(r, &["branch", "backup"]);
    if recurse {
        git(r, &["config", "submodule.recurse", "true"]);
    }
    let ex = r.join(".git/modules/sm/info/exclude");
    let mut cur = std::fs::read_to_string(&ex).unwrap_or_default();
    cur.push_str("secret\n");
    std::fs::write(&ex, cur).unwrap();
    std::fs::write(sm.join("secret"), "LOCAL-PRECIOUS\n").unwrap();
}

// ---------------------------------------------------------------- DENY (RED at HEAD)

/// (1) The R83-1 fixture with submodule.recurse=true.
#[test]
fn submodule_recurse_true_is_deny() {
    let f = Fx::new("deny_sm_recurse");
    submodule_fixture(&f, true);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (2) Same fixture, submodule.recurse unset: master decision denies any gitlink.
#[test]
fn submodule_recurse_unset_is_deny() {
    let f = Fx::new("deny_sm_plain");
    submodule_fixture(&f, false);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (3) Target tree has a root .gitattributes with a filter= attribute; no submodule.
#[test]
fn target_gitattributes_filter_is_deny() {
    let f = Fx::new("deny_filter");
    other_tracks_content(&f, ".gitattributes", "*.dat filter=lfs\n");
    ignore_and_keep(&f, "secret.env", "secret.env");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

// ---------------------------------------------------------------- ALLOW control

/// No gitlink, no filter attribute: the standard safe case stays allowed.
#[test]
fn plain_repo_without_gitlink_or_filter_is_allow() {
    let f = Fx::new("allow_plain");
    other_tracks(&f, "Other.env");
    ignore_and_keep(&f, "secret.env", "secret.env");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "allow", "got {out}");
    assert!(local_intact(&f, "secret.env"));
}

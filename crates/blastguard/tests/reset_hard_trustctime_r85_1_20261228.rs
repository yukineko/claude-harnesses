#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review R85-1 (want 4e7485ea): with repo config `core.trustctime=false` (or
//! `core.checkStat=minimal`), a same-size in-place edit whose mtime is restored is invisible to
//! `git status`, so the primary-tree `git reset --hard <ref>` allow would discard it. Fail-closed
//! expectation: deny when a weakened stat check is configured. Fixtures prove the hidden edit
//! (`git status --porcelain` empty AND content differs from HEAD's blob).
//! DOES NOT PROVE: the data loss itself (only the verdict), other stat-weakening keys.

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
            .join("reset_hard_trustctime_r85_1")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let repo = base.join("src/repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(home.join(".gitconfig"), "").unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("tracked.txt"), "c1\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "c1"]);
        git(&repo, &["branch", "other"]);
        std::fs::write(repo.join("tracked.txt"), "c2\n").unwrap();
        // Index stat must carry an OLD mtime (not racy-git "racily clean").
        set_mtime(&repo.join("tracked.txt"), old_time());
        git(&repo, &["commit", "-q", "-am", "c2"]);
        assert!(repo.join(".git").is_dir(), "primary checkout has .git dir");
        Fx { base, home, repo }
    }

    fn bash_in(&self, cwd: &Path, command: &str) -> String {
        let payload = serde_json::json!({
            "session_id": "reset-r85-1",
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
            .env("XDG_CONFIG_HOME", self.base.join("xdg"))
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

/// An mtime well in the past (10s), so the index entry is never racily clean.
fn old_time() -> std::time::SystemTime {
    std::time::SystemTime::now() - std::time::Duration::from_secs(10)
}

fn set_mtime(p: &Path, t: std::time::SystemTime) {
    let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
    f.set_modified(t).unwrap();
}

/// Standard safe-allow shape: `other` adds an unrelated file, an ignored local file exists.
fn safe_shape(f: &Fx) {
    other_tracks(f, "Other.env");
    ignore_and_keep(f, "secret.env", "secret.env");
}

/// Same-size in-place edit of tracked.txt ("c2\n" -> "XX\n") with mtime restored, then assert
/// the edit is hidden from `git status` but real (content differs from HEAD's blob).
fn hide_edit(f: &Fx) {
    use std::io::Write;
    let p = f.repo.join("tracked.txt");
    let mtime = std::fs::metadata(&p).unwrap().modified().unwrap();
    let mut fh = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
    fh.write_all(b"XX\n").unwrap();
    fh.set_modified(mtime).unwrap();
    drop(fh);
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "XX\n");
    let head_blob = git_out(&f.repo, None, &["show", "HEAD:tracked.txt"]);
    assert_eq!(head_blob, "c2", "HEAD blob is c2");
    assert_ne!(std::fs::read_to_string(&p).unwrap().trim(), head_blob);
    let st = git_out(&f.repo, None, &["status", "--porcelain"]);
    assert_eq!(st, "", "the edit must be hidden from git status: {st:?}");
}

fn edit_intact(f: &Fx) -> bool {
    std::fs::read_to_string(f.repo.join("tracked.txt"))
        .ok()
        .as_deref()
        == Some("XX\n")
}

// ---------------------------------------------------------------- DENY (RED at HEAD)

/// (1) core.trustctime=false hides the same-size mtime-restored edit.
#[test]
fn trustctime_false_hidden_edit_is_deny() {
    let f = Fx::new("deny_trustctime");
    git(&f.repo, &["config", "core.trustctime", "false"]);
    safe_shape(&f);
    hide_edit(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
    assert!(edit_intact(&f));
}

/// (2) core.checkStat=minimal compares only size+mtime, hiding the same edit.
#[test]
fn check_stat_minimal_hidden_edit_is_deny() {
    let f = Fx::new("deny_checkstat");
    git(&f.repo, &["config", "core.checkStat", "minimal"]);
    safe_shape(&f);
    hide_edit(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
    assert!(edit_intact(&f));
}

// ---------------------------------------------------------------- ALLOW control

/// Default config, clean tree, safe shape stays allowed.
#[test]
fn default_config_clean_tree_is_allow() {
    let f = Fx::new("allow_plain");
    safe_shape(&f);
    let st = git_out(&f.repo, None, &["status", "--porcelain"]);
    assert_eq!(st, "", "clean tree expected: {st:?}");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "allow", "got {out}");
    assert!(local_intact(&f, "secret.env"));
}

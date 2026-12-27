#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review R84 (want 4e7485ea): the primary-tree `git reset --hard <ref>` allow misses
//! (R84-1) a filter declared via `core.attributesFile` / global config with `filter.X.clean`
//! configured, and (R84-2) a tracked case-variant `.GitAttributes` / `.GitModules`.
//! Master decision (fail-closed): deny whenever ANY `filter.*` git config key is visible to
//! the repo (any scope), and match `.gitattributes` / `.gitmodules` ASCII-case-insensitively.
//! The hook child gets a temp HOME (global config = HOME/.gitconfig) and XDG_CONFIG_HOME so
//! the real user config is not read (GIT_CONFIG_* env is itself denied by the hook; the system
//! config cannot be isolated this way).
//! DOES NOT PROVE: the data loss itself (only the verdict), filter execution, nested paths.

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
            .join("reset_hard_filter_config_r84")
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
        git(&repo, &["commit", "-q", "-am", "c2"]);
        assert!(repo.join(".git").is_dir(), "primary checkout has .git dir");
        Fx { base, home, repo }
    }

    fn bash_in(&self, cwd: &Path, command: &str) -> String {
        let payload = serde_json::json!({
            "session_id": "reset-r84",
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

/// Make HEAD (main) track `path` with `content` via plumbing (FS-case independent), then
/// sync index and working tree so the checkout stays clean.
fn head_tracks_content(f: &Fx, path: &str, content: &str) {
    let blob_src = f.base.join("blob3.txt");
    std::fs::write(&blob_src, content).unwrap();
    let blob = git_out(
        &f.repo,
        None,
        &["hash-object", "-w", blob_src.to_str().unwrap()],
    );
    let idx = f.base.join("tmp-index3");
    git_out(&f.repo, Some(&idx), &["read-tree", "HEAD"]);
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
        &["commit-tree", &tree, "-p", "HEAD", "-m", "head adds file"],
    );
    git_out(&f.repo, None, &["update-ref", "refs/heads/main", &commit]);
    git_out(&f.repo, None, &["read-tree", "HEAD"]);
    git_out(&f.repo, None, &["checkout-index", "-f", "-a"]);
}

/// Standard safe-allow shape: `other` adds an unrelated file, an ignored local file exists.
fn safe_shape(f: &Fx) {
    other_tracks(f, "Other.env");
    ignore_and_keep(f, "secret.env", "secret.env");
}

// ---------------------------------------------------------------- DENY (RED at HEAD)

/// (1) Filter declared only via repo-local `core.attributesFile`; no .gitattributes anywhere.
#[test]
fn core_attributes_file_with_filter_config_is_deny() {
    let f = Fx::new("deny_attrfile");
    let attrs = f.base.join("my-attributes");
    std::fs::write(&attrs, "*.dat filter=strip\n").unwrap();
    git(
        &f.repo,
        &["config", "core.attributesFile", attrs.to_str().unwrap()],
    );
    git(&f.repo, &["config", "filter.strip.clean", "tr 0-9 x"]);
    safe_shape(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (2) Only a global-config filter key; no attributes in any tree or file.
#[test]
fn global_filter_config_only_is_deny() {
    let f = Fx::new("deny_global_filter");
    std::fs::write(
        f.home.join(".gitconfig"),
        "[filter \"lfs\"]\n\tsmudge = cat\n",
    )
    .unwrap();
    safe_shape(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (3) HEAD tracks a case-variant `.GitAttributes` with a filter; no filter config.
#[test]
fn head_case_variant_gitattributes_filter_is_deny() {
    let f = Fx::new("deny_case_attrs");
    head_tracks_content(&f, ".GitAttributes", "*.txt filter=strip\n");
    safe_shape(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (4) HEAD tracks a case-variant `.GitModules`.
#[test]
fn head_case_variant_gitmodules_is_deny() {
    let f = Fx::new("deny_case_modules");
    head_tracks_content(&f, ".GitModules", "# none\n");
    safe_shape(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

// ---------------------------------------------------------------- ALLOW control

/// Plain safe repo with an isolated empty global config stays allowed.
#[test]
fn plain_repo_with_empty_global_config_is_allow() {
    let f = Fx::new("allow_plain");
    safe_shape(&f);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "allow", "got {out}");
    assert!(local_intact(&f, "secret.env"));
}

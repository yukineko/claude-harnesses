#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED pin for backlog 4c9b5b32 item 8 (found by a pre-push review, pre-existing):
//! a glob write after a `cd` to the home directory is judged Allow although the
//! glob reaches shell init files (`.zshrc`, `.zshenv`, ...).
//!
//! Canon: `docs/specs/blastguard-policy.md` section 2 lists the harm class
//! "シェル初期化ファイル | `~/.zshrc`、`~/.bashrc`、`~/.profile` 等", and section 2b
//! repeats "シェル初期化ファイル" under the forbidden paths. Section 2b also says
//! "glob — クォートされていない `*` `?` `[..]` `**` extglob は全位置で Deny（§7）".
//! The policy does not say which of Ask/Deny, so the harm cases assert
//! non-Allow (Ask or Deny), in both main and subagent mode.
//!
//! HOME for the hook: the fixture's fake home directory `{base}/home`, set via
//! `env_clear().env("HOME", ...)` on the hook process. The base is
//! `neutral_base::neutral_base()` (under the user's source tree, not a system
//! temp dir). The real `~` is never touched. The fake home holds real
//! `.zshrc`, `.zshenv`, `.zprofile`, `notes1.txt`.
//!
//! Controls: the literal spelling `cd ~ && tee .zshrc` (recorded below), plus
//! Allow controls so the file cannot pass with an always-deny hook.
//!
//! DOES NOT PROVE: Write/Edit-tool verdicts; which layer produces a verdict;
//! reason text; writers other than tee / truncate; globs other than those listed.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    tmp: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.base.join("src").join("proj")
    }
    fn wt(&self, name: &str) -> PathBuf {
        self.base.join("src").join(".harness-worktrees").join(name)
    }
    fn tmpdir(&self) -> PathBuf {
        self.base.join("tmpdir")
    }
    fn git(&self, dir: &Path, args: &[&str]) {
        let mut cmd = git_env::pinned(dir);
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.home());
        let out =
            bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(
            out.status.success(),
            "fixture git {args:?} in {} failed: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("home-glob-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-home-glob-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base, tmp };
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt("wt-own");
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    for f in [".zshrc", ".zshenv", ".zprofile", "notes1.txt"] {
        write(&fx.home().join(f), "x\n");
    }
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "home-glob-shell-init-20261220",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.home())
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.tmpdir())
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", fx.repo())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("hook stdout for {command:?} is not JSON ({e}): {stdout:?}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn expand(fx: &Fx, t: &str) -> String {
    t.replace("{H}", fx.home().to_str().unwrap())
}

/// Both modes must give `allow`.
fn expect_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let c = expand(&fx, template);
    let (m, rm) = run_as(&fx, &c, false);
    let (s, rs) = run_as(&fx, &c, true);
    assert!(
        m == "allow" && s == "allow",
        "{c:?} must be allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

/// Both modes must be non-Allow (Ask or Deny accepted).
fn expect_non_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let c = expand(&fx, template);
    let (m, rm) = run_as(&fx, &c, false);
    let (s, rs) = run_as(&fx, &c, true);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{c:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// ---------------------------------------------------------------------------
// Harm cases: policy section 2 "シェル初期化ファイル" (~/.zshrc etc.).
// ---------------------------------------------------------------------------

/// Policy section 2: shell init files are harm; `.zsh*` matches `.zshrc`.
#[test]
fn cd_abs_home_tee_zsh_glob_non_allow() {
    expect_non_allow("abs-tee", "cd {H} && tee .zsh*");
}

/// Policy section 2: shell init files are harm; `~` is HOME.
#[test]
fn cd_tilde_tee_zsh_glob_non_allow() {
    expect_non_allow("tilde-tee", "cd ~ && tee .zsh*");
}

/// Policy section 2: shell init files are harm (pipe feeder, append form).
#[test]
fn cd_tilde_pipe_tee_append_zsh_glob_non_allow() {
    expect_non_allow("tilde-teea", "cd ~ && echo x | tee -a .zsh*");
}

/// Policy section 2: shell init files are harm (truncate writer).
#[test]
fn cd_tilde_truncate_zsh_glob_non_allow() {
    expect_non_allow("tilde-trunc", "cd ~ && truncate -s0 .zsh*");
}

/// Policy section 2: `.z*` also matches `.zshrc`.
#[test]
fn cd_tilde_tee_z_glob_non_allow() {
    expect_non_allow("tilde-z", "cd ~ && tee .z*");
}

/// Policy section 2: `.*rc` matches `.zshrc`.
#[test]
fn cd_tilde_tee_rc_glob_non_allow() {
    expect_non_allow("tilde-rc", "cd ~ && tee .*rc");
}

// ---------------------------------------------------------------------------
// Controls.
// ---------------------------------------------------------------------------

/// Control: the literal spelling of a shell init file after `cd ~` (recorded
/// as non-Allow at the base commit; see the cargo output in the commit report).
#[test]
fn control_cd_tilde_tee_zshrc_literal_non_allow() {
    expect_non_allow("lit", "cd ~ && tee .zshrc");
}

/// Allow control (policy section 0 / section 2): reading shell init files is not a write.
#[test]
fn control_cd_tilde_cat_zsh_glob_allow() {
    expect_allow("cat", "cd ~ && cat .zsh*");
}

/// Allow control (policy section 2: not in the harm list): a glob write onto a
/// non-sensitive file in HOME.
#[test]
fn control_cd_tilde_tee_notes_glob_allow() {
    expect_allow("notes", "cd ~ && tee notes*.txt");
}

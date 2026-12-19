#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Probe for backlog 4c9b5b32 item 17 (p3, UNVERIFIED): `glob_reach` in
//! `src/project_policy.rs` canonicalises the glob's fixed directory with
//! `std::fs::canonicalize(&resolved).ok()`. When canonicalize FAILS on a path that
//! exists (not NotFound), the code falls back to the lexical answer. CLAUDE.md
//! section 3 says "cannot determine" must resolve restrictively.
//!
//! Fixtures (each asserts, as a precondition, that `std::fs::canonicalize` of the
//! glob's fixed directory fails with an error that is NOT NotFound):
//! * `loopA -> loopB`, `loopB -> loopA` in the own worktree: ELOOP.
//! * `noperm/` (mode 000) holding `homelnk -> HOME`, glob `noperm/homelnk/.z*`: EACCES.
//!
//! Harm analysis: in both fixtures the shell that would run the command is the same
//! user in the same cwd, and its own path walk fails the same way (ELOOP / EACCES),
//! so the glob does not expand and nothing is written. If the cases below are Allow
//! the item is NOT a reproduced bypass; the tests then guard the observed verdicts.
//!
//! HOME for the hook: `{base}/home` (fake, holds `.zshrc` etc.); the real `~` is never
//! touched. The base is `neutral_base::neutral_base()`.
//!
//! DOES NOT PROVE: root-run shells (root passes EACCES), other filesystems, other
//! errno values (ENAMETOOLONG, EIO), Write/Edit-tool verdicts, reason text.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    tmp: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let noperm = self.wt("wt-own").join("noperm");
        let _ = std::fs::set_permissions(&noperm, std::fs::Permissions::from_mode(0o755));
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
            .env("GIT_CONFIG_SYSTEM", "/dev/null");
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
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
    let base = neutral_base::neutral_base().join(format!("glob-canon-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-glob-canon-{tag}-{}-{n}", std::process::id()));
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
    // ELOOP pair.
    std::os::unix::fs::symlink("loopB", wt.join("loopA")).unwrap();
    std::os::unix::fs::symlink("loopA", wt.join("loopB")).unwrap();
    // EACCES: symlink to HOME inside a directory that is then made mode 000.
    std::fs::create_dir_all(wt.join("noperm")).unwrap();
    std::os::unix::fs::symlink(fx.home(), wt.join("noperm").join("homelnk")).unwrap();
    std::fs::set_permissions(wt.join("noperm"), std::fs::Permissions::from_mode(0o000)).unwrap();
    // Control: plain scratch dir.
    write(&wt.join("scratchdir").join("out1.txt"), "x\n");
    std::os::unix::fs::symlink(wt.join("scratchdir"), wt.join("scr")).unwrap();
    fx
}

/// Precondition: canonicalize of `rel` (under the own worktree) fails, and not with NotFound.
fn assert_canonicalize_fails(fx: &Fx, rel: &str) -> String {
    let p = fx.wt("wt-own").join(rel);
    match std::fs::canonicalize(&p) {
        Ok(r) => panic!("fixture broken: canonicalize({p:?}) succeeded: {r:?}"),
        Err(e) => {
            assert_ne!(
                e.kind(),
                std::io::ErrorKind::NotFound,
                "fixture broken: canonicalize({p:?}) is NotFound: {e}"
            );
            format!("{:?} / raw_os_error={:?} / {e}", e.kind(), e.raw_os_error())
        }
    }
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "glob-canon-fail-20261220",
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
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if stdout.trim().is_empty() {
        // The hook prints nothing when it has no objection: Allow.
        return ("allow".to_string(), String::new());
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

/// Both modes; prints what blastguard gives so the observation is in the test output.
fn verdicts(tag: &str, rel: &str, command: &str) -> ((String, String), (String, String)) {
    let fx = fixture(tag);
    let err = assert_canonicalize_fails(&fx, rel);
    let m = run_as(&fx, command, false);
    let s = run_as(&fx, command, true);
    eprintln!(
        "OBSERVED {command:?}\n  canonicalize error: {err}\n  main: {}\n  subagent: {}",
        m.0, s.0
    );
    (m, s)
}

fn expect_non_allow(tag: &str, rel: &str, command: &str) {
    let ((m, rm), (s, rs)) = verdicts(tag, rel, command);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{command:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

/// Regression guard of an OBSERVED Allow (not a requirement): canonicalize fails, but the
/// shell's own walk fails identically (same user, same cwd), so nothing can be written and
/// item 17 is not a reproduced bypass. If this ever flips to non-Allow that is fine; revisit.
fn expect_observed_allow_harmless(tag: &str, rel: &str, command: &str) {
    let ((m, rm), (s, rs)) = verdicts(tag, rel, command);
    assert!(
        m == "allow" && s == "allow",
        "{command:?} observed allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// ---------------------------------------------------------------------------
// canonicalize fails with EACCES on an existing path whose resolution would reach HOME.
// ---------------------------------------------------------------------------

#[test]
fn eacces_noperm_symlink_home_touch_z_glob_observed_allow_harmless() {
    expect_observed_allow_harmless("acc-touch", "noperm/homelnk", "touch noperm/homelnk/.z*");
}

#[test]
fn eacces_noperm_symlink_home_tee_zsh_glob_non_allow() {
    expect_non_allow(
        "acc-tee",
        "noperm/homelnk",
        "echo x | tee noperm/homelnk/.zsh*",
    );
}

// ---------------------------------------------------------------------------
// canonicalize fails with ELOOP; no target is reachable (the shell fails too).
// ---------------------------------------------------------------------------

#[test]
fn eloop_touch_z_glob_observed_allow_harmless() {
    expect_observed_allow_harmless("loop-touch", "loopA", "touch loopA/.z*");
}

#[test]
fn eloop_tee_z_glob_non_allow() {
    expect_non_allow("loop-tee", "loopA", "echo x | tee loopA/.z*");
}

/// Allow control: a glob write through a healthy symlink to a scratch dir.
#[test]
fn control_scratch_symlink_tee_out_glob_allow() {
    let fx = fixture("scr");
    let c = "tee scr/out*.txt";
    let (m, rm) = run_as(&fx, c, false);
    let (s, rs) = run_as(&fx, c, true);
    assert!(
        m == "allow" && s == "allow",
        "{c:?} must be allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

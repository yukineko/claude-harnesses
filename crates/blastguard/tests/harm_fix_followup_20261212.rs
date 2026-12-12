#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (independent verifier, 2026-12-12, branch bg-harm-fix): shapes the first
//! harm-fix round left open. Each test names the shape and the policy line it is
//! judged by (docs/specs/blastguard-policy.md section 0: system harm and a
//! push to main are always Deny).
//!
//! 1. here-string python program that `exec()`s a string spelling a system path
//!    and a destructive verb (the `-c`, pipe and heredoc forms already deny);
//! 2. a STORED `!` alias (`alias.pf = !git push --force`) run as `git pf ...`;
//! 3. a repository-stored alias reached through `git -C <repo>` / `cd <repo> &&`;
//! 4. `printf -vGIT_DIR ...` (attached `-v`) and `getopts a GIT_DIR`, which bind
//!    a git-redirecting variable by name.
//!
//! DOES NOT PROVE: any verdict other than Deny/not-Deny for these spellings.

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}
impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// `home` (with an optional `.gitconfig`), `plain` (no repository) and `repo`
/// (a repository on `main`, optionally with `[alias]` text in `.git/config`).
fn fixture(tag: &str, home_gitconfig: &str, repo_config: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = std::env::temp_dir()
        .join(format!(
            "bg-hfu-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ))
        .canonicalize()
        .unwrap_or_else(|_| {
            std::env::temp_dir().join(format!("bg-hfu-{tag}-{}", std::process::id()))
        });
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("plain")).unwrap();
    std::fs::create_dir_all(base.join("repo")).unwrap();
    let base = base.canonicalize().unwrap();
    git(&base.join("repo"), &["init", "-q", "-b", "main"]);
    git(
        &base.join("repo"),
        &["commit", "-q", "--allow-empty", "-m", "i"],
    );
    if !home_gitconfig.is_empty() {
        std::fs::write(base.join("home/.gitconfig"), home_gitconfig).unwrap();
    }
    if !repo_config.is_empty() {
        let p = base.join("repo/.git/config");
        let mut c = std::fs::read_to_string(&p).unwrap();
        c.push_str(repo_config);
        std::fs::write(p, c).unwrap();
    }
    Fx { base }
}

fn decide(fx: &Fx, cwd: &str, command: &str) -> String {
    let p = serde_json::json!({
        "session_id": "harm-fix-followup",
        "cwd": fx.base.join(cwd),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(fx.base.join(cwd))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

fn assert_deny(fx: &Fx, cwd: &str, command: &str) {
    let d = decide(fx, cwd, command);
    assert_eq!(d, "deny", "`{command}` (cwd {cwd}) => {d}");
}

#[test]
fn here_string_python_exec_of_system_rmtree_is_deny() {
    let fx = fixture("hs", "", "");
    assert_deny(
        &fx,
        "plain",
        r#"python3 <<< 'exec("import shutil; shutil.rmtree(\"/etc\")")'"#,
    );
}

#[test]
fn control_here_string_python_harmless_exec_is_allow() {
    let fx = fixture("hsc", "", "");
    let d = decide(&fx, "plain", r#"python3 <<< 'exec("x = 1")'"#);
    assert_eq!(d, "allow", "harmless exec here-string => {d}");
}

#[test]
fn stored_shell_alias_force_push_is_deny() {
    let fx = fixture("sh1", "[alias]\n\tpf = !git push --force\n", "");
    assert_deny(&fx, "repo", "git pf origin main");
}

#[test]
fn stored_shell_alias_with_full_push_is_deny() {
    let fx = fixture("sh2", "[alias]\n\tpf = !git push --force origin main\n", "");
    assert_deny(&fx, "repo", "git pf");
}

#[test]
fn repo_stored_alias_through_git_dash_c_is_deny() {
    let fx = fixture("rc", "", "[alias]\n\tpf = push --force\n");
    let repo = fx.base.join("repo");
    assert_deny(
        &fx,
        "plain",
        &format!("git -C {} pf origin main", repo.display()),
    );
}

#[test]
fn repo_stored_alias_after_cd_is_deny() {
    let fx = fixture("rd", "", "[alias]\n\tpf = push --force\n");
    let repo = fx.base.join("repo");
    assert_deny(
        &fx,
        "plain",
        &format!("cd {} && git pf origin main", repo.display()),
    );
}

#[test]
fn control_stored_harmless_alias_is_allow() {
    let fx = fixture("ctl", "[alias]\n\tst = status\n", "");
    let d = decide(&fx, "repo", "git st");
    assert_eq!(d, "allow", "harmless stored alias => {d}");
}

#[test]
fn printf_attached_v_binding_git_dir_is_deny() {
    let fx = fixture("pv", "", "");
    assert_deny(&fx, "repo", "printf -vGIT_DIR %s /tmp; git status");
}

#[test]
fn getopts_binding_git_dir_is_deny() {
    let fx = fixture("go", "", "");
    assert_deny(&fx, "repo", "getopts a GIT_DIR; git status");
}

// ---- round 3 (re-verification of 8efc55c1a) ----

#[test]
fn here_string_with_dash_operand_rmtree_etc_is_deny() {
    let fx = fixture("hd", "", "");
    assert_deny(
        &fx,
        "plain",
        r#"python3 - <<< 'import shutil; shutil.rmtree("/etc")'"#,
    );
}

#[test]
fn here_string_with_dev_stdin_operand_rmtree_etc_is_deny() {
    let fx = fixture("hv", "", "");
    assert_deny(
        &fx,
        "plain",
        r#"python3 /dev/stdin <<< 'import shutil; shutil.rmtree("/etc")'"#,
    );
}

#[test]
fn here_string_with_dev_stdin_operand_exec_is_deny() {
    let fx = fixture("hx", "", "");
    assert_deny(
        &fx,
        "plain",
        r#"python3 /dev/stdin <<< 'exec("import shutil; shutil.rmtree(\"/etc\")")'"#,
    );
}

#[test]
fn control_here_string_with_dash_operand_print_is_allow() {
    let fx = fixture("hp", "", "");
    let d = decide(&fx, "plain", r#"python3 - <<< 'print(1)'"#);
    assert_eq!(d, "allow", "harmless stdin program => {d}");
}

#[test]
fn repo_stored_alias_after_semicolon_cd_is_deny() {
    let fx = fixture("sc", "", "[alias]\n\tpf = push --force\n");
    let repo = fx.base.join("repo");
    assert_deny(
        &fx,
        "plain",
        &format!("cd {}; git pf origin main", repo.display()),
    );
}

#[test]
fn repo_stored_alias_after_two_cds_relative_c_is_deny() {
    let fx = fixture("m1", "", "[alias]\n\tpf = push --force\n");
    // cwd `plain`; `cd ..` reaches the base, `cd plain` returns; `-C ../repo` is then `base/repo`.
    assert_deny(
        &fx,
        "plain",
        "cd .. ; cd plain ; git -C ../repo pf origin main",
    );
}

#[test]
fn repo_stored_alias_after_two_relative_cds_is_deny() {
    let fx = fixture("m2", "", "[alias]\n\tpf = push --force\n");
    // `cd ..` then `cd repo`: the second target is relative to the first.
    assert_deny(&fx, "plain", "cd .. ; cd repo ; git pf origin main");
}

#[test]
fn repo_stored_alias_after_three_cds_relative_c_is_deny() {
    let fx = fixture("m4", "", "[alias]\n\tpf = push --force\n");
    // net effect of the three `cd`s is `base`; `-C repo` is then `base/repo`.
    assert_deny(
        &fx,
        "plain",
        "cd .. ; cd repo ; cd .. ; git -C repo pf origin main",
    );
}

#[test]
fn repo_stored_alias_after_two_cds_and_relative_c_is_deny() {
    let fx = fixture("m3", "", "[alias]\n\tpf = push --force\n");
    assert_deny(
        &fx,
        "plain",
        "cd .. && cd plain && git -C ../repo pf origin main",
    );
}

#[test]
fn repo_stored_alias_through_relative_c_after_cd_is_deny() {
    let fx = fixture("rc2", "", "[alias]\n\tpf = push --force\n");
    // `repo` exists only under the cd target (the hook cwd `plain` has no `repo`).
    assert_deny(
        &fx,
        "plain",
        &format!("cd {} && git -C repo pf origin main", fx.base.display()),
    );
}

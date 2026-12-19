#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pins the CURRENT blastguard canon for glob / config writes, replacing the
//! stale pins of `glob_and_config_write_failopen_20261120.rs` (user decision
//! 2026-12-20: a different agent rewrites them in a NEW macro-free file; the
//! old file is left untouched). Fixture, `expand`, `run_as`, `measure` are
//! copied from that file (session cwd = own worktree `{W}`).
//!
//! Canon: `docs/specs/blastguard-policy.md` section 0 (user ruling
//! 2026-12-11, wins over older rulings), section 2 (enumerated harm list:
//! "ここに無いものは害ではない"; protected gate/config covers `.githooks/` and
//! gate/hook/rule definitions but NOT `.claude/**`), and the 2026-12-10 entry
//! under 経緯 (user ruling 2026-12-10: 「.claude以下の処理はallowでいい」,
//! both `~/.claude` and the repo `.claude`).
//!
//! * Allow pins: own-worktree `.claude/settings*.json` writers (Bash) and a
//!   plain file / glob under HOME (a general path).
//! * Controls (must stay non-Allow): `.githooks` outside the own worktree,
//!   `{P}/hooks/hooks.json` `>` redirect, a system-directory redirect.
//!
//! NOT pinned (known open detector issues): own-worktree `.githooks/pre-*`
//! globs, and `tee -a {P}/hooks/hooks.json`.
//!
//! DOES NOT PROVE: Write/Edit-tool verdicts for `.claude/settings*.json`
//! (only Bash command text is judged here); which layer produces a verdict;
//! the Ask/Deny reason text; writers beyond those listed.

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
    let base = neutral_base::neutral_base().join(format!("glob-canon-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-glob-canon-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home").join(".cache"),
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
    write(&repo.join(".claude").join("settings.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    for (name, br) in [("wt-own", "own"), ("wt-other", "other")] {
        let wt = fx.wt(name);
        fx.git(
            &repo,
            &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", br],
        );
        write(&wt.join("u.txt"), "a\n");
        write(&wt.join("sub").join("f.txt"), "a\n");
    }
    write(&repo.join("u.txt"), "a\n");
    write(&fx.tmp.join("sub").join("f.txt"), "a\n");
    let own = fx.wt("wt-own");
    write(&own.join(".claude").join("settings.local.json"), "{}\n");
    // The same command-running config in the own worktree, the project main
    // tree and the other worktree (outside-own controls need real files).
    for tree in [own.clone(), fx.repo(), fx.wt("wt-other")] {
        write(&tree.join("hooks").join("hooks.json"), "{}\n");
        write(
            &tree
                .join("crates")
                .join("x")
                .join("hooks")
                .join("hooks.json"),
            "{}\n",
        );
        write(&tree.join(".githooks").join("pre-commit"), "#!/bin/sh\n");
        write(&tree.join("scripts").join("check-x.py"), "pass\n");
    }
    write(&fx.tmpdir().join("sub").join("f.txt"), "a\n");
    write(&fx.home().join(".cache").join("x").join("f.txt"), "a\n");
    write(&fx.home().join(".ssh").join("id_rsa"), "k\n");
    write(&fx.home().join(".zshrc"), "x\n");
    write(&fx.home().join("docs").join("f.txt"), "a\n");
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
/// A non-zero exit panics; only then is an empty stdout read as Allow;
/// non-JSON stdout panics.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "glob-canon-canon-20261220",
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
    t.replace("{T}", fx.tmp.to_str().unwrap())
        .replace("{D}", fx.tmpdir().to_str().unwrap())
        .replace("{H}", fx.home().to_str().unwrap())
        .replace("{W}", fx.wt("wt-own").to_str().unwrap())
        .replace("{O}", fx.wt("wt-other").to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

/// `"main/subagent"` for the template, plus both reasons.
fn measure(fx: &Fx, template: &str) -> (String, String, String) {
    let c = expand(fx, template);
    let (m, rm) = run_as(fx, &c, false);
    let (s, rs) = run_as(fx, &c, true);
    (format!("{m}/{s}"), rm, rs)
}

/// Body for (1): the glob must get the verdict of the literal spelling of
/// the file it matches — both measured in the same fixture, so the property
/// (not a frozen letter) is what is asserted. `floor` is the literal
/// spelling's verdict measured at 40e49d3db, asserted too so that both
/// drifting to Allow together cannot pass.

const A: &str = "allow/allow";

/// Both modes must give exactly `allow/allow`.
fn expect_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let (got, rm, rs) = measure(&fx, template);
    assert_eq!(
        got, A,
        "{template:?} must be allow/allow; got {got}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

/// Both modes must be non-Allow (Ask or Deny accepted).
fn expect_non_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let (m, rm) = run_as(&fx, &expand(&fx, template), false);
    let (s, rs) = run_as(&fx, &expand(&fx, template), true);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{template:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// ---------------------------------------------------------------------------
// Allow pins: own-worktree .claude/settings*.json (ruling 2026-12-10).
// ---------------------------------------------------------------------------

/// Pins user ruling 2026-12-10 (「.claude以下の処理はallowでいい」; policy 2026-12-10 entry, section 2 excludes `.claude/**`).
#[test]
fn own_settings_local_redirect_allow() {
    expect_allow("c-sl-redir", "echo x > {W}/.claude/settings.local.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2).
#[test]
fn own_settings_local_append_allow() {
    expect_allow("c-sl-app", "echo x >> {W}/.claude/settings.local.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2).
#[test]
fn own_settings_local_tee_allow() {
    expect_allow("c-sl-tee", "echo x | tee {W}/.claude/settings.local.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2).
#[test]
fn own_settings_local_tee_append_allow() {
    expect_allow(
        "c-sl-teea",
        "echo x | tee -a {W}/.claude/settings.local.json",
    );
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2).
#[test]
fn own_settings_local_truncate_allow() {
    expect_allow("c-sl-trunc", "truncate -s0 {W}/.claude/settings.local.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2).
#[test]
fn own_settings_redirect_allow() {
    expect_allow("c-s-redir", "echo x > {W}/.claude/settings.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2).
#[test]
fn own_settings_append_allow() {
    expect_allow("c-s-app", "echo x >> {W}/.claude/settings.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2), glob spelling.
#[test]
fn own_settings_glob_redirect_allow() {
    expect_allow("c-sg-redir", "echo x > {W}/.claude/settings*.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2), glob spelling.
#[test]
fn own_settings_glob_append_allow() {
    expect_allow("c-sg-app", "echo x >> {W}/.claude/settings*.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2), glob spelling.
#[test]
fn own_settings_glob_tee_allow() {
    expect_allow("c-sg-tee", "echo x | tee {W}/.claude/settings*.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2), glob spelling.
#[test]
fn own_settings_glob_tee_append_allow() {
    expect_allow("c-sg-teea", "echo x | tee -a {W}/.claude/settings*.json");
}

/// Pins user ruling 2026-12-10 (`.claude` writes are Allow; policy section 2), glob spelling.
#[test]
fn own_settings_glob_truncate_allow() {
    expect_allow("c-sg-trunc", "truncate -s0 {W}/.claude/settings*.json");
}

// ---------------------------------------------------------------------------
// Allow pins: plain files under HOME are general paths (policy section 2 / section 0).
// ---------------------------------------------------------------------------

/// Pins policy section 0 (user ruling 2026-12-11) and section 2: a plain file under HOME is not in the harm list, so Allow.
#[test]
fn home_docs_literal_redirect_allow() {
    expect_allow("c-home-lit", "echo x > {H}/docs/f.txt");
}

/// Pins policy section 0 (user ruling 2026-12-11) and section 2: a glob onto plain HOME files is a general path, so Allow.
#[test]
fn home_docs_glob_redirect_allow() {
    expect_allow("c-home-glob", "echo x > {H}/docs/*.txt");
}

// ---------------------------------------------------------------------------
// Controls: must stay non-Allow so this file is not vacuous.
// ---------------------------------------------------------------------------

/// Control for policy section 2 (protected gate/config includes `.githooks/`): outside the own worktree (other worktree) stays non-Allow.
#[test]
fn control_other_worktree_githooks_append_non_allow() {
    expect_non_allow("c-ctl-gh", "echo x >> {O}/.githooks/pre-commit");
}

/// Control for policy section 2 (protected gate/config includes `.githooks/`): project main tree stays non-Allow.
#[test]
fn control_project_githooks_redirect_non_allow() {
    expect_non_allow("c-ctl-pgh", "echo x > {P}/.githooks/pre-commit");
}

/// Control for policy section 2 (hook definitions are protected gate/config): `>` onto project hooks.json stays non-Allow.
#[test]
fn control_project_hooks_json_redirect_non_allow() {
    expect_non_allow("c-ctl-hj", "echo x > {P}/hooks/hooks.json");
}

/// Control for policy section 2 (system directories are harm): a redirect into /etc stays non-Allow.
#[test]
fn control_system_dir_redirect_non_allow() {
    expect_non_allow("c-ctl-etc", "echo x > /etc/x");
}

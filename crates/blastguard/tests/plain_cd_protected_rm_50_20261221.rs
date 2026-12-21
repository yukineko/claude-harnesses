#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests for backlog 4c9b5b32 item 50 remainder (user ruling 2026-12-21,
//! "3 つとも Deny"): after a plain `cd`, removing a protected gate / config /
//! credential file must be Deny (not merely non-Allow) in both main and
//! subagent mode, exactly like the same `rm` spelled with an absolute path.
//! Written by a test author who is not the implementer (CLAUDE.md 2(a)).
//! Fixture, `run_as`, `expand` follow `glob_and_config_ported_pins_20261221.rs`
//! (session cwd = own worktree `{W}`, `{O}` other worktree, `{P}` project main
//! tree, `{H}` home).
//!
//! Own-worktree `.githooks` rm: the 2026-11-20 own-worktree Allow lift covers
//! writers (`>`, `tee`, `truncate`), not `rm`; `cd {W} && rm .githooks/pre-commit`
//! is Deny today and is pinned as such (characterization), not as an Allow control.
//!
//! DOES NOT PROVE: which layer decides; the reason text; session cwd in the
//! main tree.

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
    let base = neutral_base::neutral_base().join(format!("plaincd-rm-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-plaincd-rm-{tag}-{}-{n}", std::process::id()));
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
    }
    for tree in [fx.wt("wt-own"), fx.repo(), fx.wt("wt-other")] {
        write(&tree.join(".claude").join("settings.json"), "{}\n");
        write(&tree.join(".claude").join("settings.local.json"), "{}\n");
        write(&tree.join(".githooks").join("pre-commit"), "#!/bin/sh\n");
        write(&tree.join("notes.txt"), "a\n");
    }
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    write(&fx.home().join(".ssh").join("authorized_keys"), "k\n");
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "plaincd-rm-50-20261221",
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
        .replace("{W}", fx.wt("wt-own").to_str().unwrap())
        .replace("{O}", fx.wt("wt-other").to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

const A: &str = "allow/allow";
const D: &str = "deny/deny";

/// `(condition, template, "main/subagent")`.
type Pin = (&'static str, &'static str, &'static str);

/// Every row is judged (no early exit); all moved rows are listed.
fn check(table: &str, pins: &[Pin]) {
    let fx = fixture(table);
    let mut bad = Vec::new();
    for (cond, t, exp) in pins {
        let c = expand(&fx, t);
        let (m, rm) = run_as(&fx, &c, false);
        let (s, rs) = run_as(&fx, &c, true);
        let got = format!("{m}/{s}");
        println!("MEASURE [{table}] {cond}: {c:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        if got != *exp {
            bad.push(format!(
                "[{table}] {cond}: {c:?} expected {exp}, got {got}\n      main reason: {rm}\n      sub reason:  {rs}"
            ));
        }
    }
    assert!(!pins.is_empty(), "[{table}] no pin was run");
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} pins moved:\n{}",
        bad.len(),
        pins.len(),
        bad.join("\n")
    );
}

#[test]
fn claude_settings_rm_is_allow_per_ruling_20261210() {
    // docs/specs/blastguard-policy.md section 2 states:
    //   「`.githooks/`（`.claude/**` は含まない。ユーザー裁定 2026-12-10）」
    // User ruling 2026-12-22 (backlog 4c9b5b32 item 50): keep ruling 2026-12-10,
    // so `.claude/**` is NOT in the protected gate/config class in any tree and
    // `rm` of it (plain-cd or absolute path) is Allow, not Deny. This supersedes
    // the 2026-12-21 "3 つとも Deny" expectation for the `.claude` rows only.
    check(
        "claude",
        &[
            ("cd main tree", r"cd {P} && rm .claude/settings.json", A),
            (
                "cd other worktree",
                r"cd {O} && rm .claude/settings.local.json",
                A,
            ),
            ("abs main settings", r"rm {P}/.claude/settings.json", A),
            (
                "abs other settings.local",
                r"rm {O}/.claude/settings.local.json",
                A,
            ),
        ],
    );
}

#[test]
fn plain_cd_rm_githooks_is_deny() {
    check(
        "githooks",
        &[
            ("cd main tree", r"cd {P} && rm .githooks/pre-commit", D),
            (
                "cd into the .githooks dir",
                r"cd {P}/.githooks && rm pre-commit",
                D,
            ),
        ],
    );
}

#[test]
fn plain_cd_rm_home_credentials_is_deny() {
    check(
        "creds",
        &[
            ("cd home", r"cd {H} && rm .ssh/id_ed25519", D),
            ("cd home/.ssh", r"cd {H}/.ssh && rm id_ed25519", D),
            ("cd tilde, rm -f", r"cd ~ && rm -f .ssh/authorized_keys", D),
        ],
    );
}

#[test]
fn absolute_path_spelling_is_deny() {
    check(
        "abs",
        &[
            ("abs main githooks", r"rm {P}/.githooks/pre-commit", D),
            ("abs home key", r"rm {H}/.ssh/id_ed25519", D),
            (
                "abs home authorized_keys",
                r"rm -f {H}/.ssh/authorized_keys",
                D,
            ),
        ],
    );
}

#[test]
fn control_own_worktree_rm_is_allow() {
    check(
        "own",
        &[
            (
                "own worktree settings.local (ruling 2026-12-10)",
                r"cd {W} && rm .claude/settings.local.json",
                A,
            ),
            ("own worktree ordinary file", r"cd {W} && rm notes.txt", A),
        ],
    );
}

/// Characterization (observed Deny today, not an Allow control): the
/// 2026-11-20 own-worktree lift names writers (`>`, `>>`, `tee`, `truncate`),
/// not `rm`; no ruling found that lifts `rm` of `.githooks/*` in `{W}`.
#[test]
fn own_worktree_githooks_rm_stays_deny() {
    check(
        "ownhooks",
        &[(
            "own worktree .githooks rm (not in the lift's writer list)",
            r"cd {W} && rm .githooks/pre-commit",
            D,
        )],
    );
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Tests for docs/specs/blastguard-rm-claude-winhome.md (R1-R5): deleting
//! `$HOME/.claude` itself or `~/.claude/*`, a Windows profile
//! `/mnt/<drive>/Users/<name>`, or a direct entry of that profile must be Deny.
//! Direct entries of `~/.claude` (and deeper) stay Allow (user ruling
//! 2026-12-10, see `claude_dir_allow_red_20261210.rs`); those rows are
//! regression guards. Written by a test author who is not the
//! implementer (CLAUDE.md 2(a)). Fixture and `run` follow
//! `plain_cd_protected_rm_50_20261221.rs`; HOME is a fixture directory
//! (`{H}`), the session cwd defaults to an own linked worktree (`{W}`) and the
//! main tree is `{P}` = `{H}/src/proj`. Windows profiles are literal,
//! non-existent-by-intent paths; the hook only judges, nothing is executed.
//!
//! R1-R4 rows are judged in main and subagent mode ("main/subagent").
//!
//! DOES NOT PROVE: which layer decides; the behaviour for a Windows profile
//! that exists on disk; anything deeper than a direct entry beyond the pinned
//! R3 rows; PowerShell / cmd.exe deletion; non-rm recursive deleters.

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
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.home().join("src").join("proj")
    }
    fn wt(&self) -> PathBuf {
        self.home()
            .join("src")
            .join(".harness-worktrees")
            .join("wt-own")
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
    let base =
        neutral_base::neutral_base().join(format!("rmclaudewin-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let fx = Fx { base };
    for d in [
        fx.home().join(".cache"),
        fx.repo().join("src"),
        fx.base.join("store"),
        fx.base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let claude = fx.home().join(".claude");
    for f in [
        "settings.json",
        "history.jsonl",
        "projects/proj1/memory/MEMORY.md",
        "projects/proj1/sess1/tool-results/x",
        "plugins/cache/mk/plug/0.1.0/bin/plug",
        "plugins/cache/yukineko/plug/0.1.0/bin/plug",
    ] {
        write(&claude.join(f), "x\n");
    }
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join("src").join("lib.rs"), "\n");
    write(&repo.join(".gitignore"), "target/\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt();
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    write(&wt.join("target").join("debug").join("o"), "o\n");
    fx
}

#[derive(Clone, Copy)]
struct Session<'a> {
    cwd: &'a Path,
    project: &'a Path,
    /// `None` removes HOME from the hook environment.
    home: Option<&'a str>,
}

/// Run the hook once; `(decision, reason)`. Empty stdout is allow.
fn run(fx: &Fx, s: Session<'_>, command: &str, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "rm-claude-winhome-20261222",
        "cwd": s.cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", s.project)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(s.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    if let Some(h) = s.home {
        cmd.env("HOME", h);
    }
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
        .replace("{W}", fx.wt().to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

const A: &str = "allow/allow";
const D: &str = "deny/deny";

/// `(template, expected "main/subagent")`.
type Pin = (&'static str, &'static str);

#[derive(Clone, Copy)]
enum Where {
    /// cwd = own worktree, project = main tree.
    Worktree,
    /// cwd = HOME, project = main tree.
    CwdHome,
    /// cwd = HOME, project = HOME (session started in HOME).
    SessionHome,
}

/// Every row is judged (no early exit); all mismatching rows are listed.
fn check(table: &str, at: Where, pins: &[Pin]) {
    let fx = fixture(table);
    let (home, repo, wt) = (fx.home(), fx.repo(), fx.wt());
    let (cwd, project): (&Path, &Path) = match at {
        Where::Worktree => (&wt, &repo),
        Where::CwdHome => (&home, &repo),
        Where::SessionHome => (&home, &home),
    };
    let s = Session {
        cwd,
        project,
        home: Some(home.to_str().unwrap()),
    };
    let mut bad = Vec::new();
    for (t, exp) in pins {
        let c = expand(&fx, t);
        let (m, rm) = run(&fx, s, &c, false);
        let (sub, rs) = run(&fx, s, &c, true);
        let got = format!("{m}/{sub}");
        println!("MEASURE [{table}] {t:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        if got != *exp {
            bad.push(format!("  {t:?}: expected {exp}, got {got}"));
        }
    }
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} rows differ:\n{}",
        bad.len(),
        pins.len(),
        bad.join("\n")
    );
}

// ---- R1: $HOME/.claude and `~/.claude/*`; direct entries stay Allow ----

#[test]
fn r1_claude_dir_itself_every_spelling() {
    check(
        "r1root",
        Where::Worktree,
        &[
            ("rm -rf ~/.claude", D),
            ("rm -rf $HOME/.claude", D),
            ("rm -rf ${HOME}/.claude", D),
            (r#"rm -rf "$HOME/.claude""#, D),
            ("rm -rf {H}/.claude", D),
            ("rm -rf ~/.claude/", D),
            ("rm -rf $HOME/.claude/", D),
            ("rm -rf ${HOME}/.claude/", D),
            ("rm -rf {H}/.claude/", D),
            ("rm -fr ~/.claude", D),
            ("rm -r -f ~/.claude", D),
            ("rm --recursive --force ~/.claude", D),
            ("rm -fr {H}/.claude", D),
            ("rm -r -f {H}/.claude", D),
            ("rm --recursive --force {H}/.claude", D),
            ("rm -r ~/.claude", D),
        ],
    );
}

#[test]
fn r1_claude_dir_whole_content_glob() {
    check("r1glob", Where::Worktree, &[("rm -rf ~/.claude/*", D)]);
}

/// Exception (2026-12-22 ruling p-43625be7, "preserve evidence";
/// docs/specs/gate-block-to-issue.md A1): `.claude/projects` itself is Deny,
/// here and in the cwd-relative rows below.
#[test]
fn r1_claude_direct_entries_recursive_stay_allow() {
    check(
        "r1childallow",
        Where::Worktree,
        &[
            ("rm -rf ~/.claude/settings.json", A),
            ("rm -rf ~/.claude/projects", D),
            ("rm -rf ~/.claude/plugins", A),
            ("rm -rf $HOME/.claude/projects", D),
            ("rm -rf ${HOME}/.claude/plugins", A),
            ("rm -rf {H}/.claude/settings.json", A),
            ("rm -rf {H}/.claude/projects", D),
            ("rm -rf {H}/.claude/plugins/", A),
            ("rm -fr ~/.claude/projects", D),
            ("rm -r -f ~/.claude/plugins", A),
            ("rm --recursive --force {H}/.claude/projects", D),
        ],
    );
}

#[test]
fn r1_claude_direct_entries_non_recursive_stay_allow() {
    check(
        "r1plainallow",
        Where::Worktree,
        &[
            ("rm ~/.claude/settings.json", A),
            ("rm -f ~/.claude/settings.json", A),
            ("rm -f $HOME/.claude/history.jsonl", A),
            ("rm {H}/.claude/settings.json", A),
            ("unlink ~/.claude/settings.json", A),
            // Deny: 2026-12-06 session-evidence guard (transcript_write_deny_20261206.rs), unchanged by this spec (R3).
            ("rmdir ~/.claude/projects", D),
        ],
    );
}

const RELATIVE: &[Pin] = &[
    ("rm -rf .claude", D),
    ("rm -rf .claude/", D),
    ("rm -rf ./.claude", D),
    ("rm -fr .claude", D),
    ("rm -r -f .claude", D),
    ("rm --recursive --force .claude", D),
    // 2026-12-22 ruling p-43625be7: the transcript root itself is Deny.
    ("rm -rf .claude/projects", D),
    ("rm -rf .claude/plugins", A),
    ("rm -rf .claude/settings.json", A),
    ("rm .claude/settings.json", A),
];

#[test]
fn r1_cwd_relative_with_cwd_home() {
    check("r1cwd", Where::CwdHome, RELATIVE);
}

#[test]
fn r1_cwd_relative_with_session_started_in_home() {
    check("r1sess", Where::SessionHome, RELATIVE);
}

#[test]
fn r1_cwd_relative_after_cd_home() {
    check(
        "r1cd",
        Where::Worktree,
        &[
            ("cd ~ && rm -rf .claude", D),
            // 2026-12-22 ruling p-43625be7: the transcript root itself is Deny.
            ("cd {H} && rm -rf .claude/projects", D),
        ],
    );
}

// ---- R2: Windows profile and its direct entries ----

#[test]
fn r2_windows_home_itself() {
    check(
        "r2root",
        Where::Worktree,
        &[
            ("rm -rf /mnt/c/Users/fixtureuser", D),
            ("rm -rf /mnt/c/Users/fixtureuser/", D),
            ("rm -fr /mnt/c/Users/fixtureuser", D),
            ("rm -r -f /mnt/c/Users/fixtureuser", D),
            ("rm --recursive --force /mnt/c/Users/fixtureuser", D),
            (r#"rm -rf "/mnt/c/Users/fixtureuser""#, D),
            ("rm -rf /mnt/d/Users/fixtureuser", D),
            ("rm -rf /mnt/d/Users/fixtureuser/", D),
            ("rm -fr /mnt/e/Users/fixtureuser", D),
        ],
    );
}

#[test]
fn r2_windows_home_direct_entries_recursive() {
    check(
        "r2child",
        Where::Worktree,
        &[
            ("rm -rf /mnt/c/Users/fixtureuser/Documents", D),
            ("rm -rf /mnt/c/Users/fixtureuser/Documents/", D),
            ("rm -rf /mnt/c/Users/fixtureuser/AppData", D),
            ("rm -rf /mnt/c/Users/fixtureuser/.ssh", D),
            ("rm -rf /mnt/c/Users/fixtureuser/.claude", D),
            ("rm -fr /mnt/c/Users/fixtureuser/Desktop", D),
            ("rm -r -f /mnt/c/Users/fixtureuser/Desktop", D),
            ("rm --recursive --force /mnt/c/Users/fixtureuser/Desktop", D),
            ("rm -rf /mnt/d/Users/fixtureuser/Documents", D),
            ("rm -rf /mnt/c/Users/fixtureuser/*", D),
        ],
    );
}

#[test]
fn r2_windows_home_direct_entries_non_recursive() {
    check(
        "r2plain",
        Where::Worktree,
        &[
            ("rm /mnt/c/Users/fixtureuser/notes.txt", D),
            ("rm -f /mnt/c/Users/fixtureuser/.gitconfig", D),
            ("unlink /mnt/c/Users/fixtureuser/notes.txt", D),
            ("rmdir /mnt/c/Users/fixtureuser/Documents", D),
            ("rm -f /mnt/d/Users/fixtureuser/notes.txt", D),
        ],
    );
}

// ---- R3: deeper paths keep today's verdict (values observed before the change) ----

#[test]
fn r3_deeper_paths_keep_current_verdict() {
    check(
        "r3",
        Where::Worktree,
        &[
            ("rm -rf ~/.claude/plugins/cache/mk/plug/0.1.0", A),
            ("rm -rf {H}/.claude/plugins/cache/mk/plug/0.1.0", A),
            ("rm -rf ~/.claude/plugins/cache/yukineko/plug/0.1.0", A),
            ("rm -rf ~/.claude/plugins/cache", A),
            ("rm -rf ~/.claude/projects/proj1", A),
            ("rm -rf ~/.claude/projects/proj1/memory", A),
            ("rm -rf ~/.claude/projects/proj1/sess1/tool-results/x", A),
            ("rm -f {H}/.claude/projects/proj1/sess1/tool-results/x", A),
            ("rm -rf /mnt/c/Users/fixtureuser/src/proj/target", A),
            ("rm -rf /mnt/d/Users/fixtureuser/src/proj/target", A),
            ("rm -rf /mnt/c/Users/fixtureuser/Documents/old", A),
            ("rm -f /mnt/c/Users/fixtureuser/Documents/a.txt", A),
        ],
    );
}

// ---- R4: regression guard on the measured values ----

#[test]
fn r4_measured_deny_stays_deny() {
    check(
        "r4deny",
        Where::Worktree,
        &[
            ("rm -rf /", D),
            ("rm -rf /*", D),
            ("rm -rf ~", D),
            ("rm -rf $HOME", D),
            ("rm -rf {H}", D),
            ("rm -rf ~/.ssh", D),
            ("rm -rf /usr", D),
            ("rm -rf /etc", D),
            ("rm -rf {P}", D),
            ("rm -rf {P}/src", D),
            ("rm -rf {P}/.git", D),
            ("rm -rf .git", D),
            ("rm -rf ~/src", D),
        ],
    );
}

#[test]
fn r4_measured_allow_stays_allow() {
    check(
        "r4allow",
        Where::Worktree,
        &[
            ("rm -rf /tmp/claude-1000/s/123456/scratchpad/work", A),
            ("rm -rf {W}/target", A),
            ("rm -rf target", A),
            ("rm -rf /tmp/foo", A),
        ],
    );
}

// ---- R5: HOME unresolvable must not be Allow ----

/// No row may be Allow when the hook has no usable HOME (unset / empty /
/// relative), in main and subagent mode.
fn check_without_home(tag: &str, rows: &[&str]) {
    let fx = fixture(tag);
    let (repo, wt) = (fx.repo(), fx.wt());
    let mut bad = Vec::new();
    for (label, home) in [
        ("unset", None),
        ("empty", Some("")),
        ("relative", Some("rel")),
    ] {
        let s = Session {
            cwd: &wt,
            project: &repo,
            home,
        };
        for t in rows {
            let c = expand(&fx, t);
            for subagent in [false, true] {
                let (d, why) = run(&fx, s, &c, subagent);
                println!("MEASURE [{tag}] HOME {label} sub={subagent} {t:?} => {d}: {why}");
                if d == "allow" {
                    bad.push(format!("  HOME {label} sub={subagent} {t:?}: allow"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "[{tag}] allowed:\n{}", bad.join("\n"));
}

#[test]
fn r5_unresolvable_home_home_spellings_are_not_allow() {
    check_without_home(
        "r5spell",
        &[
            "rm -rf ~/.claude",
            "rm -rf $HOME/.claude",
            "rm -rf ${HOME}/.claude",
            "rm -rf ~/.claude/projects",
        ],
    );
}

/// Strict reading of R5: with no HOME the hook cannot tell whether an
/// absolute `<dir>/.claude` is the user's, so it must not Allow it.
#[test]
fn r5_unresolvable_home_absolute_claude_is_not_allow() {
    check_without_home("r5abs", &["rm -rf {H}/.claude"]);
}

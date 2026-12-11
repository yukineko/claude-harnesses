#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Probes of the cwd-aware main rules (same fixture as main_discard_cwd_red_20261211; verdicts
//! only, nothing is executed). Old text: the rules that protect the main checkout
//! judge by the payload cwd and ignore `cd`, so they miss discards of main and refuse harmless
//! ones in a linked worktree. H = main checkout, W = its linked worktree. Verdicts only.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        // Under /tmp, not temp_dir(): on macOS TMPDIR falls under the /var system directory.
        let root = PathBuf::from("/tmp").join(format!("bg-mdc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::write(fx.home().join(".bashrc"), "\n").unwrap();
        std::fs::write(fx.home().join(".zshrc"), "\n").unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join(".githooks")).unwrap();
        std::fs::create_dir_all(m.join("crates/blastguard")).unwrap();
        std::fs::write(m.join("crates/blastguard/lib.rs"), "x\n").unwrap();
        std::fs::write(m.join(".githooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(m.join("README"), "x\n").unwrap();
        fx.git(&m, &["init", "-q", "-b", "main"]);
        fx.git(&m, &["add", "-A"]);
        fx.git(&m, &["commit", "-q", "-m", "init"]);
        fx.git(
            &m,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                fx.wt().to_str().unwrap(),
            ],
        );
        std::fs::write(m.join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(fx.wt().join("payload"), "x\n").unwrap();
        std::fs::write(fx.wt().join("notes.txt"), "x\n").unwrap();
        let r = fx.scratch_repo();
        std::fs::create_dir_all(r.join(".githooks")).unwrap();
        std::fs::write(r.join("a"), "x\n").unwrap();
        fx.git(&r, &["init", "-q", "-b", "main"]);
        fx
    }
    fn git(&self, dir: &std::path::Path, args: &[&str]) {
        let mut c = Command::new("git");
        git_env::scrub(&mut c)
            .current_dir(dir)
            .env("HOME", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e.x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e.x")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let o =
            bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(o.status.success(), "git {args:?} failed: {o:?}");
    }
    /// A throwaway repo under a session scratchpad (/tmp/claude-*/<project>/<session>/scratchpad/).
    fn scratch_repo(&self) -> PathBuf {
        PathBuf::from("/tmp")
            .join(format!(
                "claude-{}",
                self.base.file_name().unwrap().to_string_lossy()
            ))
            .join("p/s/scratchpad/r")
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn main(&self) -> PathBuf {
        self.base.join("main")
    }
    fn wt(&self) -> PathBuf {
        self.base.join("wt")
    }
    fn sub(&self, s: &str) -> String {
        s.replace("{H}", &self.home().display().to_string())
            .replace("{M}", &self.main().display().to_string())
            .replace("{W}", &self.wt().display().to_string())
            .replace("{R}", &self.scratch_repo().display().to_string())
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        if let Some(top) = self.scratch_repo().ancestors().nth(4) {
            let _ = std::fs::remove_dir_all(top);
        }
    }
}

/// ("allow" | "deny" | "ask", reason) from the real hook binary.
fn bash(fx: &Fx, cwd: PathBuf, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "protected-write-forms-20261211",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": fx.sub(cmd) },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.home())
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&cwd);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must exit 0: {out:?}");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim())
        .unwrap_or_else(|e| panic!("unparseable hook stdout ({e}): {s}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

#[derive(Clone, Copy)]
enum At {
    Main,
    Wt,
}

fn run_cases(name: &str, cases: &[(At, &str, &str)]) {
    let fx = Fx::new(name);
    let _ = std::os::unix::fs::symlink(fx.main(), fx.wt().join("lnk"));
    let mut bad = Vec::new();
    for (at, cmd, want) in cases {
        let cwd = match at {
            At::Main => fx.main(),
            At::Wt => fx.wt(),
        };
        let (d, r) = bash(&fx, cwd, cmd);
        if d != *want {
            bad.push(format!(
                "{cmd} (cwd {}): want {want}, got {d} {r}",
                match at {
                    At::Main => "H",
                    At::Wt => "W",
                }
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} case(s) wrong:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// A `cd` that may not run, or runs in a subshell, must not make main look like a worktree.
#[test]
fn cd_that_may_not_take_effect_is_deny() {
    run_cases(
        "cdmaynot",
        &[
            (At::Main, "true || cd {W}; git reset --hard", "deny"),
            (At::Main, "false && cd {W}; git reset --hard", "deny"),
            (At::Main, "cd {W} & git reset --hard", "deny"),
            (At::Main, "cd {W} | git clean -fd", "deny"),
            (At::Main, "cd {W} || git reset --hard", "deny"),
            (At::Main, "cd {W}; cd -; git reset --hard", "deny"),
            (At::Main, "pushd {W} && popd && git reset --hard", "deny"),
        ],
    );
}

/// Other ways to reach main from a linked worktree.
#[test]
fn reaching_main_from_a_worktree_is_deny() {
    run_cases(
        "reachmain",
        &[
            (At::Wt, "cd {W}/lnk && git reset --hard", "deny"),
            (At::Main, "rm -rf {W}/lnk/crates", "deny"),
            (At::Main, "cd {W}/lnk && rm -rf crates", "deny"),
            (At::Wt, "cd {M}/new && git reset --hard", "deny"),
            (At::Wt, "cd {M}/crates && git reset --hard", "deny"),
            (
                At::Wt,
                "cd {W} && rm -rf crates; cd {M}; rm -rf crates",
                "deny",
            ),
            (At::Wt, "cd {M} && git checkout .", "deny"),
            (At::Main, "cd {W} && git -C {M} checkout .", "deny"),
            (At::Wt, "sh -c \"cd {M}; git reset --hard\"", "deny"),
            (At::Wt, "env -C {M} git clean -fd", "deny"),
            (At::Main, "git clean -fd", "deny"),
            (At::Wt, "cd {M} && git clean -fd", "deny"),
            (At::Wt, "env -C {M} git reset --hard", "deny"),
            (At::Wt, "git worktree remove {M}", "deny"),
            (At::Wt, "cd {M} && git worktree remove .", "deny"),
            (At::Main, "find . -exec git reset --hard +", "deny"),
            (At::Main, "echo x | xargs git reset --hard", "deny"),
            (At::Main, "cd {W}; eval git reset --hard", "deny"),
            (
                At::Main,
                "cd {W}; git -c core.worktree={M} reset --hard",
                "deny",
            ),
            (At::Main, "cd {W}/.. && git reset --hard", "deny"),
        ],
    );
}

/// Coordinator holes (verification of 0.2.1577): shapes that only look like a worktree line.
#[test]
fn shapes_that_are_not_proven_keep_the_base_deny() {
    run_cases(
        "notproven",
        &[
            (At::Wt, "git log > {M}/.githooks/pre-commit", "deny"),
            (At::Wt, "git show HEAD:README > {M}/.git/config", "deny"),
            (At::Wt, "git status 2> {M}/.githooks/pre-commit", "deny"),
            (At::Main, "git -C {W} log > .githooks/pre-commit", "deny"),
            (
                At::Wt,
                "rm -rf {W}/docs; ln -s {M} {W}/docs; rm -rf {W}/docs/crates",
                "deny",
            ),
            (
                At::Wt,
                "rm -rf {W}/docs; ln -s {M} {W}/docs; mv {W}/docs/crates /tmp/bg-mv-x",
                "deny",
            ),
            (At::Main, "cd {W}/payload; git reset --hard", "deny"),
            (At::Main, "cd {W} extra; git reset --hard", "deny"),
            (
                At::Main,
                "if false; then cd {W}; fi; git reset --hard",
                "deny",
            ),
            (
                At::Main,
                "git worktree remove {W}; cd {W}; git reset --hard",
                "deny",
            ),
            (At::Main, "git --namespace x reset --hard", "deny"),
        ],
    );
}

#[test]
fn proven_worktree_lines_from_main_are_allow() {
    run_cases(
        "provenallow",
        &[
            (At::Main, "cd {W} && git reset --hard 2>&1 | tail -1", "allow"),
            (At::Main, "cd {W} && rm -rf crates && ls", "allow"),
            (At::Main, "cd {W} && git checkout .", "allow"),
            (
                At::Main,
                "git -C {M} worktree remove --force /tmp/bg-gone-a; cd /tmp/bg-gone-b; cargo clippy",
                "allow",
            ),
        ],
    );
}

/// A line break starts a new command: the proven shape must not read it as a space.
#[test]
fn a_line_break_does_not_hide_the_next_command() {
    run_cases(
        "newline",
        &[
            (At::Wt, "ls\ncp /tmp/x {M}/.git/config", "deny"),
            (
                At::Wt,
                "ls\ngit archive -o {M}/.githooks/pre-commit HEAD",
                "deny",
            ),
            (
                At::Wt,
                "git status | cat\ncp /tmp/x {M}/.git/config",
                "deny",
            ),
            (At::Wt, "echo hi\r\ncp /tmp/x {M}/.git/config", "deny"),
            (At::Main, "cd {W} && ls\ngit -C {M} reset --hard", "deny"),
            (At::Main, "cd {W} && git reset --hard\n", "allow"),
        ],
    );
}

/// The words after the `worktree remove` command are not its operands.
#[test]
fn worktree_remove_ends_at_its_separator() {
    run_cases(
        "wtremovesep",
        &[
            (
                At::Main,
                "git -C {M} worktree remove --force {W}; . {H}/.bashrc; ls .",
                "allow",
            ),
            (
                At::Main,
                "git worktree remove {W} && . {H}/.bashrc",
                "allow",
            ),
            (At::Main, "git worktree remove {M}; . {H}/.bashrc", "deny"),
            (
                At::Main,
                "git worktree remove --force . && . {H}/.bashrc",
                "deny",
            ),
        ],
    );
}

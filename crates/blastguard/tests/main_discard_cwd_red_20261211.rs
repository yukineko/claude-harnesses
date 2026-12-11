#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0): the rules that protect the main checkout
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

/// Hole: the command runs in the main checkout and discards its uncommitted work, while the
/// payload cwd is a linked worktree.
#[test]
fn discard_of_main_reached_by_cd_is_deny() {
    run_cases(
        "discard",
        &[
            (At::Wt, "cd {M} && git reset --hard", "deny"),
            (At::Wt, "(cd {M} && git reset --hard)", "deny"),
            (At::Wt, "sh -c 'cd {M} && git clean -ffdx'", "deny"),
            (At::Wt, "pushd {M} && git checkout .", "deny"),
            (At::Wt, "env -C {M} git reset --hard", "deny"),
            (At::Wt, "git status && git -C {M} reset --hard", "deny"),
            (
                At::Wt,
                "git -C {W} status && git -C {M} clean -ffdx",
                "deny",
            ),
            (At::Wt, "cd {M} && rm -rf crates", "deny"),
            (At::Wt, "(cd {M} && rm -rf crates)", "deny"),
            (
                At::Wt,
                "cd {M}; cd {W}; cd ../main && git reset --hard",
                "deny",
            ),
        ],
    );
}

/// Controls: what main keeps denying when nothing moves the working directory away from it,
/// or when where it moves is not determined.
#[test]
fn control_discard_in_main_stays_deny() {
    run_cases(
        "maindiscard",
        &[
            (At::Main, "git reset --hard", "deny"),
            (At::Main, "git clean -ffdx", "deny"),
            (At::Main, "rm -rf crates", "deny"),
            (At::Main, "cd \"$X\" && git reset --hard", "deny"),
            (At::Main, "cd {M}/nowhere; git reset --hard", "deny"),
            (At::Main, "cd {W} && cd - && git reset --hard", "deny"),
            (At::Main, "(cd {W} && ls); git reset --hard", "deny"),
            (At::Main, "cd {W} && git -C {M} reset --hard", "deny"),
            (
                At::Main,
                "cd {W} && git --git-dir={M}/.git --work-tree={M} reset --hard",
                "deny",
            ),
            (
                At::Main,
                "cd {W} && GIT_WORK_TREE={M} GIT_DIR={M}/.git git reset --hard",
                "deny",
            ),
            (At::Main, "cd {W} && rm -rf {M}/crates", "deny"),
            (At::Main, "cd {W} && rm -rf ../main/crates", "deny"),
        ],
    );
}

/// False positive: a discard inside a linked worktree is harmless to main
/// (user ruling 2026-12-11: a plain `rm -fr` of a directory in a worktree is fine).
#[test]
fn discard_inside_a_linked_worktree_is_allow() {
    run_cases(
        "wtdiscard",
        &[
            (At::Wt, "git reset --hard", "allow"),
            (At::Wt, "git clean -fd", "allow"),
            (At::Wt, "rm -rf crates", "allow"),
            (At::Wt, "rm -rf {W}/crates", "allow"),
            (At::Main, "cd {W} && rm -rf crates", "allow"),
            (At::Main, "cd {W} && git reset --hard", "allow"),
            (At::Main, "cd {W} && git clean -fd", "allow"),
            (At::Main, "cd {W} && git checkout .", "allow"),
            (At::Main, "git -C {W} reset --hard", "allow"),
            (At::Wt, "git -C {M} status && git reset --hard", "allow"),
        ],
    );
}

/// False positive: removing a linked worktree, then naming the main checkout with `git -C`.
#[test]
fn removing_a_linked_worktree_before_another_git_command_is_allow() {
    run_cases(
        "wtremove",
        &[
            (
                At::Main,
                "git -C {M} worktree remove {W} && git -C {M} branch -d feat",
                "allow",
            ),
            (At::Main, "git worktree remove {W}; ls {M}", "allow"),
        ],
    );
}

#[test]
fn control_removing_the_main_checkout_is_deny() {
    run_cases(
        "wtremovemain",
        &[(At::Main, "git -C {M} worktree remove {M}", "deny")],
    );
}

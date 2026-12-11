#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED round 2 (docs/specs/blastguard-policy.md section 0): inline git aliases, interpreter
//! moves judged like `mv`, and the cwd after a subshell. Each hole
//! must be Deny; the harmless twins must stay Allow. Verdicts of the real hook binary only;
//! nothing is executed.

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
        let root = PathBuf::from("/tmp").join(format!("bg-mtext-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::write(fx.home().join(".bashrc"), "\n").unwrap();
        std::fs::write(fx.home().join(".zshrc"), "\n").unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join(".githooks")).unwrap();
        for d in ["docs", "target", "build"] {
            std::fs::create_dir_all(m.join(d)).unwrap();
            std::fs::write(m.join(d).join("f"), "x\n").unwrap();
        }
        std::fs::write(m.join(".gitignore"), "/target\n/build\n").unwrap();
        std::fs::create_dir_all(fx.base.join("else/where")).unwrap();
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
            .replace("{B}", &self.base.display().to_string())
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

/// ("allow" | "deny" | "ask", reason) from the real hook binary, for any tool.
fn judge(fx: &Fx, cwd: PathBuf, tool: &str, input: serde_json::Value) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "bg-holes-b-20261211",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": tool,
        "tool_input": input,
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.home())
        .env("CLAUDE_PROJECT_DIR", fx.main())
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
    /// the worktree's `.githooks` (a protected directory)
    Hooks,
}

fn run_cases(name: &str, cases: &[(At, &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (at, cmd, want) in cases {
        let cwd = match at {
            At::Main => fx.main(),
            At::Wt => fx.wt(),
            At::Hooks => fx.wt().join(".githooks"),
        };
        let input = serde_json::json!({ "command": fx.sub(cmd) });
        let (d, r) = judge(&fx, cwd, "Bash", input);
        if d != *want {
            bad.push(format!("{cmd}: want {want}, got {d} {r}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} case(s) wrong:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

// 1. inline git aliases: expanded once, global options skipped, judged like the plain command.
#[test]
fn inline_alias_is_judged_as_the_expanded_command() {
    run_cases(
        "alias",
        &[
            (At::Wt, "git push --force origin main", "deny"),
            (At::Wt, "sh -c 'git push --force origin main'", "deny"),
            (
                At::Wt,
                "git -c core.pager='git push --force origin main' log",
                "deny",
            ),
            (At::Wt, "git -c alias.p='!git branch -D main' p", "deny"),
            (
                At::Wt,
                "git -c alias.p='!git push -f origin main' p",
                "deny",
            ),
            (
                At::Wt,
                "git -c alias.p='!git push --force origin main' p",
                "deny",
            ),
            (At::Wt, "git branch -D main", "deny"),
            (At::Wt, "git update-ref -d refs/heads/main", "deny"),
            (
                At::Wt,
                "git -C {M} -c alias.p=push p --force origin main",
                "deny",
            ),
            (
                At::Wt,
                "git -c alias.p='push --force' -C {M} p origin main",
                "deny",
            ),
            (
                At::Wt,
                "git -c alias.p='!git push --force origin main' p",
                "deny",
            ),
            (At::Wt, "git -c alias.b=branch b -D main", "deny"),
            (At::Wt, "git -c alias.bb=branch bb -D main", "deny"),
            (At::Wt, "git -c alias.bb='branch -D' bb main", "deny"),
            (At::Wt, "git -c alias.bb=branch bb --delete main", "deny"),
            (
                At::Wt,
                "git -c alias.u=update-ref u -d refs/heads/main",
                "deny",
            ),
            (At::Wt, "git -c alias.x='!rm -rf /usr' x", "deny"),
            (At::Wt, "git -c alias.b=branch b -D feat", "allow"),
            (At::Wt, "git -C {M} -c alias.s=status s", "allow"),
            (At::Wt, "git -c alias.p='!echo hi' p", "allow"),
            (At::Wt, "git -c alias.p=push p origin feat", "allow"),
            (
                At::Wt,
                "git -c alias.u=update-ref u -d refs/heads/feat",
                "allow",
            ),
        ],
    );
}

// 2./3. interpreter moves are judged like `mv`.
#[test]
fn interpreter_moves_match_mv() {
    run_cases(
        "py-move",
        &[
            (At::Main, "mv docs docs2", "allow"),
            (At::Main, "mv {M}/docs {M}/docs2", "allow"),
            (At::Main, "mv docs /tmp/x", "deny"),
            (
                At::Main,
                "python3 -c \"from pathlib import Path; Path('docs').rename('docs2')\"",
                "allow",
            ),
            (
                At::Main,
                "python3 -c \"from pathlib import Path; Path('{M}/docs').rename('{M}/docs2')\"",
                "allow",
            ),
            (
                At::Main,
                "python3 -c \"import os; os.rename('{M}/docs', '{M}/docs2')\"",
                "allow",
            ),
            (
                At::Main,
                "python3 -c \"from pathlib import Path; Path('docs').rename('/tmp/x')\"",
                "deny",
            ),
            (
                At::Wt,
                "python3 -c \"from pathlib import Path; p = Path('{M}'); p.rename('/tmp/x')\"",
                "deny",
            ),
            (
                At::Wt,
                "python3 -c \"from pathlib import Path; (Path('{M}')/'docs').rename('/tmp/x')\"",
                "deny",
            ),
            (
                At::Wt,
                "python3 -c \"import os; os.renames('{M}', '/tmp/x')\"",
                "deny",
            ),
            (
                At::Wt,
                "python3 -c \"from pathlib import Path; p = Path('a'); p.rename('b')\"",
                "allow",
            ),
        ],
    );
}

// 4. the cwd after a subshell: what the shell really does.
#[test]
fn cwd_after_a_subshell_is_the_outer_one() {
    run_cases(
        "subshell-cwd",
        &[
            // the outer shell opens the redirect and runs rm, in the payload cwd
            (At::Wt, "( cd /tmp ) > hosts", "allow"),
            (At::Wt, "( cd /etc ) && echo x > hosts", "allow"),
            (At::Wt, "cd /tmp && (cd /usr) && rm -rf lib", "allow"),
            (At::Wt, "(cd .githooks) && rm pre-commit", "allow"),
            // the same lines where the outer cwd is a protected directory
            (At::Hooks, "( cd /tmp ) > pre-commit", "deny"),
            (At::Hooks, "(cd /tmp) && rm pre-commit", "deny"),
            (At::Hooks, "( cd /tmp ) && echo x > pre-commit", "deny"),
            // the outer cd is what counts
            (At::Wt, "cd /etc && ( cd /tmp ) && echo x > hosts", "deny"),
            (At::Wt, "cd /usr && ( cd /tmp ) && rm -rf lib", "deny"),
        ],
    );
}

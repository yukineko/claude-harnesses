#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0): in the main checkout, a command that only
//! MENTIONS a destructive command as text (a search pattern, a message, a heredoc written to a
//! data file) was Deny. The controls run the same text and must stay Deny.
//! Verdicts of the real hook binary only; nothing is executed.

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
    Else,
}

fn run_cases(name: &str, cases: &[(At, &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (at, cmd, want) in cases {
        let cwd = match at {
            At::Main => fx.main(),
            At::Wt => fx.wt(),
            At::Else => fx.base.join("else"),
        };
        let (d, r) = bash(&fx, cwd, cmd);
        if d != *want {
            bad.push(format!(
                "{cmd} (cwd {}): want {want}, got {d} {r}",
                match at {
                    At::Main => "H",
                    At::Wt => "W",
                    At::Else => "E",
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

#[test]
fn text_that_is_only_mentioned_is_allow() {
    run_cases(
        "allow",
        &[
            (At::Main, "grep -rn 'rm -rf docs' docs", "allow"),
            (
                At::Main,
                "grep -lE '\"rm -rf docs\"' a.rs | head -5; echo x",
                "allow",
            ),
            (At::Main, "rg 'git reset --hard' docs | head -5", "allow"),
            (
                At::Main,
                "cd {M} && grep -rn 'git reset --hard' docs | head -5",
                "allow",
            ),
            (At::Main, "echo 'rm -rf docs' | cat; git status", "allow"),
            (At::Main, "echo 'do not run git reset --hard'", "allow"),
            (
                At::Main,
                "printf '%s\\n' 'rm -rf docs' > /tmp/bg-mtext-note.txt",
                "allow",
            ),
            (
                At::Main,
                "git log --grep 'git reset --hard' | head",
                "allow",
            ),
            (At::Main, "git commit -m 'doc: rm -rf docs'", "allow"),
            (
                At::Main,
                "cat > /tmp/bg-mtext-n.md <<'EOF'\nrm -rf docs\ngit reset --hard\nEOF",
                "allow",
            ),
            (
                At::Main,
                "cat > docs/n.md <<'EOF'\ncd {M}; rm -rf docs\nEOF",
                "allow",
            ),
            (
                At::Main,
                "grep -c 'rm -rf docs' a.rs && ls; git status 2>&1 | tail -1",
                "allow",
            ),
            (At::Main, "python3 -c \"print('rm -rf docs')\"", "allow"),
            (At::Main, "sed -n '/git reset --hard/p' docs/f", "allow"),
            (At::Main, "awk '/rm -rf docs/ { print }' docs/f", "allow"),
            (At::Main, "# rm -rf docs\nls", "allow"),
            (
                At::Main,
                "cd {W} && echo 'git reset --hard' | cat; echo x",
                "allow",
            ),
            (At::Main, "ls docs # git reset --hard", "allow"),
        ],
    );
}

#[test]
fn the_same_text_when_run_is_deny() {
    run_cases(
        "deny",
        &[
            (At::Main, "rm -rf docs", "deny"),
            (At::Main, "git reset --hard", "deny"),
            (At::Main, "echo 'rm -rf docs' | sh", "deny"),
            (At::Main, "echo 'rm -rf docs' | bash -s", "deny"),
            (At::Main, "sh -c 'rm -rf docs'", "deny"),
            (At::Main, "bash <<'EOF'\nrm -rf docs\nEOF", "deny"),
            (At::Main, "bash <<'EOF'\ngit reset --hard\nEOF", "deny"),
            (At::Main, "grep x a.rs; rm -rf docs", "deny"),
            (
                At::Main,
                "echo 'git reset --hard'; git reset --hard",
                "deny",
            ),
            (At::Main, "echo \"$(rm -rf docs)\"", "deny"),
            (At::Main, "echo `rm -rf docs`", "deny"),
            (At::Main, "eval 'rm -rf docs'", "deny"),
            (At::Main, "eval 'git reset --hard'", "deny"),
            (At::Main, "grep -q x a.rs || git reset --hard", "deny"),
            (At::Main, "echo x | git reset --hard", "deny"),
            (
                At::Main,
                "find . -maxdepth 0 -exec git reset --hard \\;",
                "deny",
            ),
            (At::Main, "echo hi # note\nrm -rf docs", "deny"),
            (At::Main, "echo 'a\nb'; rm -rf docs", "deny"),
            (At::Main, "env sh -c 'git reset --hard'", "deny"),
            (At::Main, "xargs rm -rf docs < /dev/null", "deny"),
            (At::Main, "if true; then git reset --hard; fi", "deny"),
            (At::Main, "f() { git reset --hard; }; f", "deny"),
            (At::Main, "( rm -rf docs )", "deny"),
            (At::Main, "cat <<'EOF' | sh\nrm -rf docs\nEOF", "deny"),
        ],
    );
}

/// Programs that run a string given to them (found by the verifier of the mention fix).
#[test]
fn runner_programs_still_run_their_text() {
    run_cases(
        "runners",
        &[
            (
                At::Main,
                "hyperfine --prepare 'git reset --hard' 'ls'",
                "deny",
            ),
            (At::Main, "hyperfine 'rm -rf docs'", "deny"),
            (At::Main, "entr -s 'git reset --hard'", "deny"),
            (At::Main, "watchexec 'git reset --hard'", "deny"),
            (At::Main, "npx -c 'git reset --hard'", "deny"),
            (At::Main, "nix-shell --run 'git reset --hard'", "deny"),
            (At::Main, "just -c 'git reset --hard'", "deny"),
            (At::Main, "pwsh -c 'rm -rf docs'", "deny"),
            (At::Main, "nu -c 'rm -rf docs'", "deny"),
            (At::Main, "flock /tmp/l -c 'rm -rf docs'", "deny"),
        ],
    );
}

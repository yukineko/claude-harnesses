#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0 / 2): (A) the protected-write check resolved
//! paths against the payload cwd and ignored `cd` / `env -C`; (B) `... | xargs git push` was
//! judged on the whole line instead of the producer piped into that xargs.
//! H = main checkout, W = its linked worktree, R = throwaway repo in a session scratchpad.
//!
//! Path: real hook binary, isolated HOME, bounded children. DOES NOT PROVE: real execution of
//! any command; `cd` forms not listed.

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
        let root = PathBuf::from("/tmp").join(format!("bg-pwc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::write(fx.home().join(".bashrc"), "\n").unwrap();
        std::fs::write(fx.home().join(".zshrc"), "\n").unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join(".githooks")).unwrap();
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

#[test]
fn cd_into_protected_dir_is_deny() {
    run_cases(
        "cdden",
        &[
            (At::Wt, "cd ~ && cp a .zshrc", "deny"),
            (At::Main, "cd {M}/.githooks && touch pre-commit", "deny"),
            (At::Wt, "(cd {M} && tee .githooks/pre-commit)", "deny"),
            (
                At::Wt,
                "sh -c 'cd {M} && cp a .githooks/pre-commit'",
                "deny",
            ),
            (At::Wt, "env -C {M} cp a .githooks/pre-commit", "deny"),
            // the group's `cd` ends with the group
            (At::Main, "(cd /tmp); cp a .githooks/x", "deny"),
            (At::Main, "(cd {W} && ls); touch .githooks/x", "deny"),
        ],
    );
}

#[test]
fn cd_out_of_protected_cwd_is_allow() {
    run_cases(
        "cdallow",
        &[
            (At::Main, "cd {W} && touch .githooks/pre-commit", "allow"),
            (At::Main, "cd {R} && touch .githooks/x", "allow"),
            (At::Main, "env -C {W} touch .githooks/pre-commit", "allow"),
        ],
    );
}

#[test]
fn cd_undetermined_with_protected_tail_is_deny() {
    run_cases(
        "cdundet",
        &[
            (At::Main, "cd \"$X\" && touch .githooks/pre-commit", "deny"),
            (At::Wt, "cd - && cp a .zshrc", "deny"),
            (At::Wt, "cd \"$X\" && touch notes.txt", "allow"),
        ],
    );
}

#[test]
fn xargs_push_main_fed_by_its_own_producer_is_deny() {
    run_cases(
        "xargsden",
        &[
            (At::Wt, "echo +main | xargs git push origin", "deny"),
            (At::Wt, "echo :main | xargs git push origin", "deny"),
            (At::Wt, "echo -f origin main | xargs git push", "deny"),
            (
                At::Wt,
                "printf 'main\\n' | xargs git push --force origin",
                "deny",
            ),
        ],
    );
}

#[test]
fn xargs_push_with_main_only_in_another_pipeline_piece_is_allow() {
    run_cases(
        "xargsallow",
        &[
            (
                At::Wt,
                "echo main is stable && echo feat | xargs git push -f origin",
                "allow",
            ),
            (At::Wt, "echo feat | xargs git push -f origin", "allow"),
        ],
    );
}

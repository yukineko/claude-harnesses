#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0): deleting or moving away the whole main
//! checkout, one of its top-level directories, or a directory that contains it, was Allow.
//! H = main checkout, W = its linked worktree, B = their parent, E = an unrelated directory.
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
        let root = PathBuf::from("/tmp").join(format!("bg-mdel-{}-{name}", std::process::id()));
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

/// Every way to lose the main checkout or its directories is Deny, whatever the cwd.
#[test]
fn deleting_the_main_checkout_is_deny() {
    run_cases(
        "deny",
        &[
            (At::Main, "rm -rf {M}", "deny"),
            (At::Wt, "rm -rf {M}", "deny"),
            (At::Else, "rm -rf {M}", "deny"),
            (At::Main, "rm -rf {M}/", "deny"),
            (At::Wt, "rm -rf {M}/", "deny"),
            (At::Else, "rm -rf {M}/", "deny"),
            (At::Main, "rm -rf {B}", "deny"),
            (At::Wt, "rm -rf {B}", "deny"),
            (At::Else, "rm -rf {B}", "deny"),
            (At::Main, "rm -rf {M}/docs", "deny"),
            (At::Wt, "rm -rf {M}/docs", "deny"),
            (At::Else, "rm -rf {M}/docs", "deny"),
            (At::Main, "rm -r -f {M}/docs", "deny"),
            (At::Wt, "rm -r -f {M}/docs", "deny"),
            (At::Else, "rm -r -f {M}/docs", "deny"),
            (At::Main, "rm -fR -- {M}", "deny"),
            (At::Wt, "rm -fR -- {M}", "deny"),
            (At::Else, "rm -fR -- {M}", "deny"),
            (At::Main, "rm -rf /tmp/x {M}", "deny"),
            (At::Wt, "rm -rf /tmp/x {M}", "deny"),
            (At::Else, "rm -rf /tmp/x {M}", "deny"),
            (At::Main, "cd / && rm -rf {M}", "deny"),
            (At::Wt, "cd / && rm -rf {M}", "deny"),
            (At::Else, "cd / && rm -rf {M}", "deny"),
            (At::Main, "D={M}; rm -rf $D", "deny"),
            (At::Wt, "D={M}; rm -rf $D", "deny"),
            (At::Else, "D={M}; rm -rf $D", "deny"),
            (At::Main, "D={M}; rm -rf \"$D\"/docs", "deny"),
            (At::Wt, "D={M}; rm -rf \"$D\"/docs", "deny"),
            (At::Else, "D={M}; rm -rf \"$D\"/docs", "deny"),
            (At::Main, "sudo rm -rf {M}", "deny"),
            (At::Wt, "sudo rm -rf {M}", "deny"),
            (At::Else, "sudo rm -rf {M}", "deny"),
            (At::Main, "ls; rm -rf {M}", "deny"),
            (At::Wt, "ls; rm -rf {M}", "deny"),
            (At::Else, "ls; rm -rf {M}", "deny"),
            (At::Main, "sh -c 'rm -rf {M}'", "deny"),
            (At::Wt, "sh -c 'rm -rf {M}'", "deny"),
            (At::Else, "sh -c 'rm -rf {M}'", "deny"),
            (At::Main, "find {M} -delete", "deny"),
            (At::Wt, "find {M} -delete", "deny"),
            (At::Else, "find {M} -delete", "deny"),
            (At::Main, "find {M}/docs -delete", "deny"),
            (At::Wt, "find {M}/docs -delete", "deny"),
            (At::Else, "find {M}/docs -delete", "deny"),
            (At::Main, "find {M} -exec rm -rf {} +", "deny"),
            (At::Wt, "find {M} -exec rm -rf {} +", "deny"),
            (At::Else, "find {M} -exec rm -rf {} +", "deny"),
            (At::Main, "mv {M} /tmp/x", "deny"),
            (At::Wt, "mv {M} /tmp/x", "deny"),
            (At::Else, "mv {M} /tmp/x", "deny"),
            (At::Main, "mv {B} /tmp/x", "deny"),
            (At::Wt, "mv {B} /tmp/x", "deny"),
            (At::Else, "mv {B} /tmp/x", "deny"),
            (At::Main, "mv {M}/docs /tmp/x", "deny"),
            (At::Wt, "mv {M}/docs /tmp/x", "deny"),
            (At::Else, "mv {M}/docs /tmp/x", "deny"),
            (At::Main, "echo {M} | xargs rm -rf ", "deny"),
            (At::Wt, "echo {M} | xargs rm -rf ", "deny"),
            (At::Else, "echo {M} | xargs rm -rf ", "deny"),
            (
                At::Main,
                "python3 -c \"import shutil; shutil.rmtree('{M}')\"",
                "deny",
            ),
            (
                At::Wt,
                "python3 -c \"import shutil; shutil.rmtree('{M}')\"",
                "deny",
            ),
            (
                At::Else,
                "python3 -c \"import shutil; shutil.rmtree('{M}')\"",
                "deny",
            ),
            (
                At::Main,
                "node -e \"require('fs').rmSync('{M}',{recursive:true})\"",
                "deny",
            ),
            (
                At::Wt,
                "node -e \"require('fs').rmSync('{M}',{recursive:true})\"",
                "deny",
            ),
            (
                At::Else,
                "node -e \"require('fs').rmSync('{M}',{recursive:true})\"",
                "deny",
            ),
            (At::Main, "D=~; rm -rf $D", "deny"),
            (At::Wt, "D=~; rm -rf $D", "deny"),
            (At::Else, "D=~; rm -rf $D", "deny"),
            (At::Main, "rm -rf {H}", "deny"),
            (At::Wt, "rm -rf {H}", "deny"),
            (At::Else, "rm -rf {H}", "deny"),
            (At::Main, "find docs -delete", "deny"),
            (At::Main, "find . -delete", "deny"),
            (At::Main, "rm -rf ../main", "deny"),
            (At::Main, "mv docs /tmp/x", "deny"),
        ],
    );
}

/// Controls: worktrees, build output, single files and reads stay Allow.
#[test]
fn ordinary_deletes_stay_allow() {
    run_cases(
        "allow",
        &[
            (At::Main, "rm -rf {M}/target", "allow"),
            (At::Else, "rm -rf {M}/target", "allow"),
            (At::Main, "rm -rf {W}/docs", "allow"),
            (At::Wt, "rm -rf {W}/docs", "allow"),
            (At::Else, "rm -rf {W}/docs", "allow"),
            (At::Main, "rm -rf {B}/else/where", "allow"),
            (At::Wt, "rm -rf {B}/else/where", "allow"),
            (At::Else, "rm -rf {B}/else/where", "allow"),
            (At::Main, "rm -rf /tmp/bg-none-x", "allow"),
            (At::Wt, "rm -rf /tmp/bg-none-x", "allow"),
            (At::Else, "rm -rf /tmp/bg-none-x", "allow"),
            (At::Main, "rm {M}/README", "allow"),
            (At::Wt, "rm {M}/README", "allow"),
            (At::Else, "rm {M}/README", "allow"),
            (At::Main, "mv {M}/README {M}/R2", "allow"),
            (At::Wt, "mv {M}/README {M}/R2", "allow"),
            (At::Else, "mv {M}/README {M}/R2", "allow"),
            (At::Main, "mv {W}/docs {W}/d2", "allow"),
            (At::Wt, "mv {W}/docs {W}/d2", "allow"),
            (At::Else, "mv {W}/docs {W}/d2", "allow"),
            (At::Main, "find {M} -name x", "allow"),
            (At::Wt, "find {M} -name x", "allow"),
            (At::Else, "find {M} -name x", "allow"),
            (At::Main, "find {W}/docs -delete", "allow"),
            (At::Wt, "find {W}/docs -delete", "allow"),
            (At::Else, "find {W}/docs -delete", "allow"),
            (At::Main, "ls {M}", "allow"),
            (At::Wt, "ls {M}", "allow"),
            (At::Else, "ls {M}", "allow"),
            (At::Main, "cp -r {M}/docs /tmp/x", "allow"),
            (At::Wt, "cp -r {M}/docs /tmp/x", "allow"),
            (At::Else, "cp -r {M}/docs /tmp/x", "allow"),
            (At::Main, "python3 -c \"print('{M}')\"", "allow"),
            (At::Wt, "python3 -c \"print('{M}')\"", "allow"),
            (At::Else, "python3 -c \"print('{M}')\"", "allow"),
            (At::Main, "git -C {M} status", "allow"),
            (At::Wt, "git -C {M} status", "allow"),
            (At::Else, "git -C {M} status", "allow"),
        ],
    );
}

/// `//` in a program is a comment, not the root directory.
#[test]
fn slashes_in_a_program_are_not_a_path() {
    run_cases(
        "slashes",
        &[
            (
                At::Wt,
                "python3 -c \"s = open('a').read().split('// x')[0].replace('b', 'c')\"",
                "allow",
            ),
            (
                At::Wt,
                "awk '/a/ { print \"// x\"; close(\"b\") }' f",
                "allow",
            ),
        ],
    );
}

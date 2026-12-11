#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0): fail-opens in the protected set. Each hole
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
}

fn run_cases(name: &str, cases: &[(At, &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (at, cmd, want) in cases {
        let cwd = match at {
            At::Main => fx.main(),
            At::Wt => fx.wt(),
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

/// File-tool cases: (tool, file_path with placeholders, want). cwd is the linked worktree.
fn run_file_cases(name: &str, cases: &[(&str, &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (tool, path, want) in cases {
        let p = fx.sub(path);
        let input = match *tool {
            "Edit" => serde_json::json!({"file_path": p, "old_string": "x", "new_string": "y"}),
            "MultiEdit" => serde_json::json!({"file_path": p, "edits": [
                {"old_string": "x", "new_string": "y"}]}),
            _ => serde_json::json!({"file_path": p, "content": "x\n"}),
        };
        let (d, r) = judge(&fx, fx.wt(), tool, input);
        if d != *want {
            bad.push(format!("{tool} {path}: want {want}, got {d} {r}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} case(s) wrong:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

// 1. file tools into main's .git or a gate path, from a linked worktree.
#[test]
fn file_tool_into_main_git_or_gate_path_is_deny() {
    run_file_cases(
        "ft-deny",
        &[
            ("Write", "{M}/.git/config", "deny"),
            ("Write", "{M}/.git/hooks/x", "deny"),
            ("Write", "{M}/.githooks/pre-push", "deny"),
            ("Edit", "{M}/.git/config", "deny"),
            ("Edit", "{M}/.githooks/pre-push", "deny"),
            ("MultiEdit", "{M}/.git/hooks/x", "deny"),
            ("MultiEdit", "{M}/.githooks/pre-push", "deny"),
        ],
    );
}

#[test]
fn bash_redirect_into_main_git_matches_file_tool() {
    run_cases(
        "ft-bash",
        &[
            (At::Wt, "echo x > {M}/.git/config", "deny"),
            (At::Wt, "echo x > {M}/.githooks/pre-push", "deny"),
        ],
    );
}

#[test]
fn file_tool_into_ordinary_files_is_allow() {
    run_file_cases(
        "ft-allow",
        &[
            ("Write", "{M}/README.md", "allow"),
            ("Edit", "{M}/README", "allow"),
            ("Write", "{W}/notes.txt", "allow"),
            ("MultiEdit", "{W}/payload", "allow"),
        ],
    );
}

// 2. text written and sourced on one line.
#[test]
fn written_then_sourced_harmless_text_is_allow() {
    run_cases(
        "src-allow",
        &[
            (At::Wt, "echo 'FOO=1' > env.sh; . ./env.sh", "allow"),
            (At::Wt, "echo hi > x.sh; . ./x.sh", "allow"),
            (At::Wt, ". /dev/stdin <<< 'echo hi'", "allow"),
        ],
    );
}

// 3. a subshell's cd does not leak.
#[test]
fn subshell_cd_does_not_leak() {
    run_cases(
        "subshell",
        &[
            (At::Wt, "cd /usr && ( cd /tmp ) && rm -rf lib", "deny"),
            (At::Wt, "cd /usr && rm -rf lib", "deny"),
            (At::Wt, "cd /usr && ( true ) && rm -rf lib", "deny"),
            (At::Wt, "cd /usr; ( cd /tmp ); rm -rf lib", "deny"),
            (At::Wt, "( cd /tmp ) && rm -rf build", "allow"),
            (At::Wt, "cd /tmp && ( cd /usr ) && rm -rf build", "allow"),
        ],
    );
}

// 4. variable values.
// 5. git that runs a string.
#[test]
fn git_that_runs_a_string_is_judged() {
    run_cases(
        "git-str",
        &[
            (
                At::Wt,
                "git -c alias.pf='push --force' pf origin main",
                "deny",
            ),
            (
                At::Wt,
                "git -c protocol.ext.allow=always ls-remote 'ext::sh -c x'",
                "deny",
            ),
            (
                At::Wt,
                "git filter-branch --tree-filter 'rm -rf /usr' HEAD",
                "deny",
            ),
            (At::Wt, "git -c user.name=x commit -m m", "allow"),
            (At::Wt, "git -c color.ui=always log", "allow"),
            (At::Wt, "git -c alias.st='status -s' st", "allow"),
        ],
    );
}

// 6. python strings.
#[test]
fn python_strings_are_judged() {
    run_cases(
        "py",
        &[
            (
                At::Wt,
                "python3 -c \"import os; os.system('git push --force origin main')\"",
                "deny",
            ),
            (
                At::Wt,
                "python3 /dev/stdin <<'EOF'\nopen('/etc/hosts', 'w').write('x')\nEOF",
                "deny",
            ),
            (
                At::Wt,
                "python3 - <<'EOF'\nopen('/etc/hosts', 'w').write('x')\nEOF",
                "deny",
            ),
            (
                At::Wt,
                "python3 <<'EOF'\nopen('/etc/hosts', 'w').write('x')\nEOF",
                "deny",
            ),
            (
                At::Wt,
                "python3 /dev/stdin <<'EOF'\nimport shutil\nshutil.rmtree('/usr/lib')\nEOF",
                "deny",
            ),
            (
                At::Wt,
                "python3 -c \"import os; os.system('git status')\"",
                "allow",
            ),
            (At::Wt, "python3 /dev/stdin <<'EOF'\nprint(1)\nEOF", "allow"),
        ],
    );
}

// 7. moving main away.
#[test]
fn moving_main_away_is_deny() {
    run_cases(
        "move-main",
        &[
            (At::Wt, "gmv {M} /tmp/x", "deny"),
            (At::Wt, "trash {M}", "deny"),
            (At::Wt, "ls {M} | xargs -I{} mv {M}/{} /tmp/", "deny"),
            (
                At::Wt,
                "python3 -c \"import pathlib; pathlib.Path('{M}').rename('/tmp/x')\"",
                "deny",
            ),
            (At::Main, "rm -rf docs", "deny"),
            (At::Main, "r\\m -rf docs", "deny"),
            (At::Main, "'rm' -rf docs", "deny"),
            (At::Main, "\\rm -rf docs", "deny"),
            (At::Main, "r\"\"m -rf docs", "deny"),
            (At::Wt, "trash old.txt", "allow"),
            (At::Wt, "gmv a b", "allow"),
            (
                At::Wt,
                "python3 -c \"import pathlib; pathlib.Path('a').rename('b')\"",
                "allow",
            ),
        ],
    );
}

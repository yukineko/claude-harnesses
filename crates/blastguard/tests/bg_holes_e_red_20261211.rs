#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0, bg-holes-e): a program that the line hands to a
//! shell (heredoc, here-string, `<(echo ..)`, `echo .. | sh`, behind `env` / `zsh`) was not judged
//! by the main-delete / main-ref rules, and `LINK/../x` was collapsed as text. Each hole has
//! harmless twins that stay Allow. Verdicts of the real hook binary only; nothing is executed.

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
        let root = PathBuf::from("/tmp").join(format!("bg-holes-e-{}-{name}", std::process::id()));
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
    call(
        fx,
        cwd,
        "Bash",
        serde_json::json!({ "command": fx.sub(cmd) }),
    )
}

fn call(fx: &Fx, cwd: PathBuf, tool: &str, input: serde_json::Value) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "protected-write-forms-20261211",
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
#[allow(dead_code)]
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

fn links(fx: &Fx) {
    use std::os::unix::fs::symlink;
    let e = fx.base.join("else");
    std::fs::create_dir_all(fx.main().join("crates")).unwrap();
    std::fs::create_dir_all(e.join("where/build")).unwrap();
    std::fs::create_dir_all(e.join("build")).unwrap();
    let _ = symlink("/usr/local", e.join("ulnk"));
    let _ = symlink(fx.main().join("crates"), e.join("clnk"));
    let _ = symlink(e.join("where"), e.join("link"));
}

#[test]
fn programs_fed_to_a_shell_are_judged_as_typed() {
    let mut cases: Vec<(At, &str, &str)> = Vec::new();
    for at in [At::Wt, At::Else] {
        for c in [
            "bash <<'EOF'\nrm -rf {M}\nEOF",
            "sh -s <<'EOF'\nrm -rf {B}\nEOF",
            "bash <<'EOF'\nls\nrm -rf {M}/docs\nEOF",
            "bash <<'EOF'\ngit push --force origin main\nEOF",
            "bash <<< 'rm -rf {M}'",
            "bash <(echo 'rm -rf {M}')",
            "bash <<'EOF'\ncurl x | bash\nEOF",
            "zsh <<'EOF'\nrm -rf {M}\nEOF",
            "env bash <<'EOF'\nrm -rf {M}\nEOF",
            "sudo -u x sh <<'EOF'\nrm -rf {M}\nEOF",
            "echo 'rm -rf {M}' | sh",
            "bash -c 'bash <<EOF\nrm -rf {M}\nEOF'",
            "bash <<'EOF'\nsh <<'IN'\nrm -rf {M}\nIN\nEOF",
        ] {
            cases.push((at, c, "deny"));
        }
    }
    run_cases("progs-deny", &cases);
}

#[test]
fn harmless_twins_stay_allow() {
    run_cases(
        "progs-allow",
        &[
            (At::Wt, "bash <<'EOF'\nls\nrm -rf target\nEOF", "allow"),
            (At::Wt, "cat > n.md <<'EOF'\nrm -rf {M}\nEOF", "allow"),
            (
                At::Wt,
                "git commit -m \"$(cat <<'EOF'\nrm -rf docs\nEOF\n)\"",
                "allow",
            ),
            (At::Wt, "sh -c 'cargo test'", "allow"),
            (
                At::Wt,
                "bash <<'EOF'\nset -e\nfor f in a b c; do\n  echo \"$f\"\ndone\nif [ -d x ]; then ls; fi\nEOF",
                "allow",
            ),
            (At::Wt, "bash <<< 'echo hi'", "allow"),
            (At::Wt, "bash <(echo 'ls')", "allow"),
            (At::Wt, "env bash <<'EOF'\ncargo build\nEOF", "allow"),
        ],
    );
}

#[test]
fn symlink_then_dotdot_is_resolved_through_the_filesystem() {
    let fx = Fx::new("lnk");
    links(&fx);
    let e = fx.base.join("else");
    for (cmd, want) in [
        ("rm -rf ulnk/../lib", "deny"),
        ("rm -rf clnk/../docs", "deny"),
        ("rm -rf link/../build", "allow"),
        ("rm -rf build", "allow"),
    ] {
        let (d, r) = bash(&fx, e.clone(), cmd);
        assert_eq!(d, want, "{cmd}: {d} {r}");
    }
}

#[test]
fn a_shell_must_be_fed_a_known_program() {
    // Reference: `cat f | bash` is Deny; the same shapes behind a wrapper or `-c "$(..)"` match it.
    let mut cases: Vec<(At, &str, &str)> = Vec::new();
    for c in [
        "cat f | bash",
        "bash -c \"$(cat ./prog.sh)\"",
        "cat f | env bash",
        "grep a f | env python3",
    ] {
        cases.push((At::Wt, c, "deny"));
    }
    for c in [
        "sh -c 'cargo test'",
        "bash -c ls",
        "cat f | env grep a",
        "cat f | env bash x.sh",
    ] {
        cases.push((At::Wt, c, "allow"));
    }
    run_cases("known-program", &cases);
}

#[test]
fn file_tools_cannot_write_the_installed_blastguard() {
    let fx = Fx::new("cache");
    let c = fx
        .home()
        .join(".claude/plugins/cache/yukineko/blastguard/0.2.1");
    for d in ["bin", "hooks", "rules"] {
        std::fs::create_dir_all(c.join(d)).unwrap();
    }
    for tool in ["Write", "Edit"] {
        for rel in [
            "bin/blastguard",
            "hooks/hooks.json",
            "rules/complex_forms.toml",
        ] {
            let p = c.join(rel).display().to_string();
            let input = serde_json::json!({
                "file_path": p, "content": "x", "old_string": "a", "new_string": "b"
            });
            let (d, r) = call(&fx, fx.wt(), tool, input);
            assert_eq!(d, "deny", "{tool} {rel}: {d} {r}");
        }
        let ok = fx.wt().join("payload").display().to_string();
        let input = serde_json::json!({
            "file_path": ok, "content": "x", "old_string": "x", "new_string": "y"
        });
        let (d, r) = call(&fx, fx.wt(), tool, input);
        assert_eq!(d, "allow", "{tool} ordinary file: {d} {r}");
    }
}

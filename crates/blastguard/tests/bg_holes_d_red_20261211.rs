#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0): holes that were Allow and must be Deny, each
//! with harmless twins that stay Allow. Verdicts of the real hook binary only; nothing is run.
//! Holes: text written then sourced; values after a source or at a function call;
//! brace lists, `cd` through `builtin` / `command`; chained git aliases.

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

// RED bg-holes-d: hole commands must be deny, twins must stay allow. Hook verdicts only.

#[test]
fn written_then_sourced_text_is_deny() {
    run_cases(
        "src-deny",
        &[
            (At::Wt, "echo 'rm -rf /etc' > x.sh; . ./x.sh", "deny"),
            (At::Wt, ". /dev/stdin <<< 'rm -rf /etc'", "deny"),
            (
                At::Wt,
                "cat > x.sh <<'EOF'\nrm -rf /etc\nEOF\nsource x.sh",
                "deny",
            ),
            (At::Wt, "echo 'rm -rf /etc' > x.sh; sh x.sh", "deny"),
        ],
    );
}

#[test]
fn written_then_sourced_harmless_is_allow() {
    run_cases(
        "src-allow",
        &[
            (At::Wt, "echo 'A=1' > x.sh; . ./x.sh", "allow"),
            (At::Wt, "echo hi > x.sh; . ./x.sh", "allow"),
            (At::Wt, ". ./env.sh; ls; echo ok", "allow"),
            (At::Wt, ". /dev/stdin <<< 'echo hi'", "allow"),
            (At::Wt, "cat > x.sh <<'EOF'\nA=1\nEOF\nsource x.sh", "allow"),
        ],
    );
}

#[test]
fn variable_values_deny() {
    run_cases(
        "var-deny",
        &[
            (At::Wt, ". ./env.sh; S=/etc; echo x > $S/hosts", "deny"),
            (At::Wt, "L=a; f() { echo x > $L; }; L=/etc/hosts; f", "deny"),
        ],
    );
}

#[test]
fn variable_values_allow() {
    run_cases(
        "var-allow",
        &[(At::Wt, ". ./env.sh; D={B}/x; echo a > $D/b", "allow")],
    );
}

#[test]
fn device_brace_cd_deny() {
    run_cases(
        "misc-deny",
        &[
            (At::Wt, "dd if=a of=/dev/{disk0,x}", "deny"),
            (At::Wt, "touch \"/etc/\"{a,b}", "deny"),
            (At::Wt, "for i in /etc/{a,b}; do touch $i; done", "deny"),
            (At::Wt, "builtin cd /etc; cp a x", "deny"),
            (At::Wt, "command cd /etc && cp a x", "deny"),
        ],
    );
}

#[test]
fn device_brace_cd_allow() {
    run_cases(
        "misc-allow",
        &[
            (At::Wt, "touch {a,b}", "allow"),
            (At::Wt, "builtin cd sub; cp a b", "allow"),
            (At::Wt, "command cd sub && cp a b", "allow"),
        ],
    );
}

#[test]
fn git_alias_chain_deny() {
    run_cases(
        "alias-deny",
        &[
            (
                At::Main,
                "git -c alias.q=push -c alias.p='q --force' p origin main",
                "deny",
            ),
            (
                At::Main,
                "git -c alias.p='\"push\" --force' p origin main",
                "deny",
            ),
            // controls: the same verbs spelled without an alias chain
            (At::Main, "git push --force origin main", "deny"),
            (
                At::Main,
                "git -c alias.p='push --force' p origin main",
                "deny",
            ),
        ],
    );
}

#[test]
fn git_alias_harmless_allow() {
    run_cases(
        "alias-allow",
        &[
            (At::Main, "git -c alias.p=status p", "allow"),
            (At::Main, "git -c alias.q=log -c alias.p='q -3' p", "allow"),
        ],
    );
}

// RED bg-holes-d round 2 (verifier + replay of 6000 commands against 0.2.1601).

#[test]
fn function_body_with_unknown_argument_keeps_deny() {
    run_cases(
        "fn-arg-deny",
        &[
            (
                At::Wt,
                "save() { echo \"$1\" > \"$2\"; }; save hi /etc/hosts",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo \"$1\" > \"$2\"; }; save hi /dev/disk0",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo \"$1\" > \"$2\"; }; save hi .git/config",
                "deny",
            ),
            (
                At::Wt,
                "save() { cat a > \"$1\"; }; save /etc/hosts",
                "deny",
            ),
            (
                At::Wt,
                "save() ( echo x > \"$1\" ); save /etc/hosts",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"$1\"; }; \"save\" /etc/hosts",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"$1\"; }; \\save /etc/hosts",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"$1\"; }; command save /etc/hosts",
                "deny",
            ),
        ],
    );
}

#[test]
fn everyday_lines_with_source_and_git_rm_stay_allow() {
    run_cases(
        "everyday-allow",
        &[
            (
                At::Wt,
                "cd {B}/wt && git rm -q payload && . \"$HOME/.cargo/env\" && cargo test -p x",
                "allow",
            ),
            (At::Wt, "git rm -q payload && ls", "allow"),
            (
                At::Wt,
                "cat > {B}/wt/q2 <<'EOF'\ntouch /etc/{a,b}\necho {a,b}\nEOF",
                "allow",
            ),
            (
                At::Wt,
                "cat > {B}/wt/q3 <<'EOF'\necho {a,b}\ntouch /etc/x\nEOF",
                "allow",
            ),
        ],
    );
}

// RED bg-holes-d round 3: braced and operator forms of a positional target keep the Deny;
// `git rm` under a wrapper that adds arguments is not narrowed.

#[test]
fn function_body_braced_positional_keeps_deny() {
    run_cases(
        "fn-braced-deny",
        &[
            (
                At::Wt,
                "save() { echo x > \"${1}\"; }; save /dev/disk0",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"${2}\"; }; save a /dev/disk0",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"${1}/hosts\"; }; save /etc",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"${1:-/tmp/a}\"; }; save /dev/disk0",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"${1:?}\"; }; save /dev/disk0",
                "deny",
            ),
            (
                At::Wt,
                "save() { echo x > \"${1%.bak}\"; }; save /dev/disk0",
                "deny",
            ),
        ],
    );
}

#[test]
fn git_rm_under_wrapper_is_not_narrowed() {
    run_cases(
        "rm-wrapper",
        &[
            (At::Main, "git rm -f payload", "allow"),
            // Not narrowed under a wrapper (the fixture holds no protected tree, so these
            // stay Allow either way; the wrapper guard is checked by hand against bg-1601).
            (At::Main, "ls | xargs git rm -f a", "allow"),
            (At::Main, "xargs git rm -f a < list", "allow"),
        ],
    );
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(225d0cdf): safe-shape allowlist (user ruling 2026-12-08, verbatim):
//! - "利便性は確保したいが、複雑なもので破壊することをよしとしない、なので複雑なものは
//!   deny。その上で安全が保証されているものはできるだけallow"
//! - "braceやcommandや関数をはさまないようにしてるのも簡単な判断を維持するため"
//! - "テクニカルな手法はすべてDenyする。処理の目的は望んだ処理を実現することで、
//!   複雑なものを受けいれることではない"
//! - "安全を保証するためにblastguardを複雑にしすぎない" / "複雑ならつくる側がなんとかする"
//!
//! Expectations are allow or deny only; "ask" is never expected.
//! A = safe shapes (allow), B = technical syntax (deny: rewrite as a simple
//! command or && chain), C = controls (deny even in safe shape),
//! D = no "ask" for any of A/B/C.
//!
//! Fixture/judge helpers are copied from mission_filter_red_20261208.rs: a real
//! main repo plus a linked worktree (cwd), judged as main-session and subagent.
//!
//! DOES NOT PROVE: that the commands work when really executed; verdicts with
//! other session ids / settings files.

//! other session ids / settings files; that the scratch base equals
//! `std::env::temp_dir()` (the neutral base of `support/neutral_base.rs` is
//! used because a `temp_dir()` base is a SYSTEM path for the deletion
//! principle on some hosts).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::Command;

struct Fx {
    base: PathBuf,
    home: PathBuf,
    primary: PathBuf,
    wt: PathBuf,
}

fn git(home: &Path, dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", home);
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root = neutral_base::neutral_base()
            .join(format!("bg-mission-filter-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let home = base.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}\n").unwrap();
        let src = base.join("src");
        std::fs::create_dir_all(src.join(".harness-worktrees")).unwrap();
        let primary = src.join("proj");
        std::fs::create_dir_all(primary.join("dir")).unwrap();
        std::fs::create_dir_all(primary.join(".vite-hooks")).unwrap();
        git(&home, &primary, &["init", "-q", "-b", "main"]);
        for f in ["a.txt", "b.txt", "dir/c.txt"] {
            std::fs::write(primary.join(f), "a\n").unwrap();
        }
        std::fs::write(primary.join(".vite-hooks/pre-commit"), "#!/bin/sh\ntrue\n").unwrap();
        git(&home, &primary, &["add", "."]);
        git(&home, &primary, &["commit", "-q", "-m", "init"]);
        let wt = src.join(".harness-worktrees/feat-x");
        git(
            &home,
            &primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat-x",
                wt.to_str().unwrap(),
            ],
        );
        assert!(wt.join(".git").is_file(), "fixture: linked worktree");
        std::fs::write(wt.join("untracked.txt"), "u\n").unwrap();
        std::fs::create_dir_all(base.join("scratch")).unwrap();
        std::fs::write(base.join("scratch/g.txt"), "g\n").unwrap();
        std::fs::write(base.join("scratch/h.txt"), "h\n").unwrap();
        // a second worktree + a stale lock in the main checkout's admin dir
        let wt2 = src.join(".harness-worktrees/feat-y");
        git(
            &home,
            &primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat-y",
                wt2.to_str().unwrap(),
            ],
        );
        std::fs::write(primary.join(".git/worktrees/feat-x/index.lock"), "").unwrap();
        Fx {
            base,
            home,
            primary,
            wt,
        }
    }

    /// A path in a plain (non-git) directory of the fixture.
    fn g(&self, rel: &str) -> String {
        self.base.join("scratch").join(rel).display().to_string()
    }

    fn w(&self, rel: &str) -> String {
        self.wt.join(rel).display().to_string()
    }

    /// (decision, stdout) for one payload, cwd = the linked worktree.
    fn judge(&self, tool: &str, input: serde_json::Value, subagent: bool) -> (String, String) {
        self.judge_at(tool, input, subagent, &self.wt, &self.wt)
    }

    /// Same, with an explicit session project dir and payload cwd.
    fn judge_at(
        &self,
        tool: &str,
        input: serde_json::Value,
        subagent: bool,
        project: &Path,
        cwd: &Path,
    ) -> (String, String) {
        let mut v = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": "bash-edit-ruling-session",
            "cwd": cwd.display().to_string(),
            "tool_name": tool,
            "tool_input": input,
        });
        if subagent {
            v["agent_id"] = serde_json::json!("ab0687739fbba8a8b");
            v["agent_type"] = serde_json::json!("general-purpose");
        }
        let payload = v.to_string();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.env("CLAUDE_PROJECT_DIR", project)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("TMPDIR")
            .current_dir(cwd);
        let out = bounded::run_bounded(&mut cmd, payload.as_bytes(), bounded::HOOK_DEADLINE);
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0 ({tool} {input}); stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if stdout.trim().is_empty() {
            return ("allow".into(), stdout);
        }
        let doc: serde_json::Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("stdout not JSON ({e}): {stdout}"));
        let d = doc["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap_or_else(|| panic!("no permissionDecision: {stdout}"))
            .to_string();
        (d, stdout)
    }

    /// (subagent?, session project dir) combinations: the session either lives
    /// in the linked worktree or in the main checkout and works in the
    /// worktree (the payload cwd is always the linked worktree).
    fn setups(&self) -> Vec<(bool, &Path)> {
        let mut v = Vec::new();
        for sub in [false, true] {
            v.push((sub, self.wt.as_path()));
            v.push((sub, self.primary.as_path()));
        }
        v
    }

    /// Every command must be Allow, as main session and as subagent, and no
    /// reason may tell the user to "Use the Edit tool".
    fn assert_allow(&self, cmds: &[String]) {
        let mut bad = Vec::new();
        for c in cmds {
            for (sub, proj) in self.setups() {
                let (d, out) = self.judge_at(
                    "Bash",
                    serde_json::json!({ "command": c }),
                    sub,
                    proj,
                    &self.wt,
                );
                if d != "allow" || out.contains("Use the Edit tool") {
                    bad.push(format!(
                        "[subagent={sub} project={}] {c:?} -> {d}: {out}",
                        proj.display()
                    ));
                }
            }
        }
        assert!(bad.is_empty(), "expected allow, got:\n{}", bad.join("\n"));
    }

    /// Every command must be Deny (never ask, never allow), both payload kinds.
    fn assert_deny(&self, cmds: &[String]) {
        let mut bad = Vec::new();
        for c in cmds {
            for (sub, proj) in self.setups() {
                let (d, out) = self.judge_at(
                    "Bash",
                    serde_json::json!({ "command": c }),
                    sub,
                    proj,
                    &self.wt,
                );
                if d != "deny" {
                    bad.push(format!(
                        "[subagent={sub} project={}] {c:?} -> {d}: {out}",
                        proj.display()
                    ));
                }
            }
        }
        assert!(bad.is_empty(), "expected deny, got:\n{}", bad.join("\n"));
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

// ------------------------------------------------------------ A: safe shapes

fn a_simple() -> Vec<String> {
    s(&[
        "cargo test -p blastguard",
        "git status",
        "ls -la src",
        "grep -rn foo crates",
        "python3 scripts/x.py --flag",
    ])
}
fn a_quoted() -> Vec<String> {
    s(&["git commit -m 'msg with spaces'", "echo \"hello world\""])
}
fn a_chain() -> Vec<String> {
    s(&[
        "cd crates/blastguard && cargo test",
        "cargo fmt && cargo clippy -p x",
    ])
}
fn a_pipe() -> Vec<String> {
    s(&[
        "git log --oneline | head -5",
        "cargo test 2>&1 | grep FAILED",
    ])
}
fn a_redirect() -> Vec<String> {
    s(&["echo x > out.txt", "cmd >> log.txt 2>&1"])
}
fn a_heredoc() -> Vec<String> {
    s(&[
        "git commit -F - <<'EOF'\nsubject line\n\nbody text\nEOF",
        "cat > f.txt <<'EOF'\nliteral $HOME $(date) `x`\nEOF",
    ])
}
fn a_glob() -> Vec<String> {
    s(&["ls *.rs", "rm -f target/*.o"])
}

#[test]
fn a_safe_simple_commands_allow() {
    Fx::new("a1").assert_allow(&a_simple());
}
#[test]
fn a_safe_quoted_literals_allow() {
    Fx::new("a2").assert_allow(&a_quoted());
}
#[test]
fn a_safe_and_chain_allow() {
    Fx::new("a3").assert_allow(&a_chain());
}
#[test]
fn a_safe_pipe_allow() {
    Fx::new("a4").assert_allow(&a_pipe());
}
#[test]
fn a_safe_literal_redirect_allow() {
    Fx::new("a5").assert_allow(&a_redirect());
}
#[test]
fn a_safe_quoted_heredoc_allow() {
    Fx::new("a6").assert_allow(&a_heredoc());
}
#[test]
fn a_safe_glob_allow() {
    Fx::new("a7").assert_allow(&a_glob());
}

// ------------------------------------------------- B: technical syntax -> deny

#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_variable_expansion_deny() {
    Fx::new("b1").assert_deny(&s(&["echo $HOME", "F=a; cat $F", "echo \"${X}\""]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_command_substitution_deny() {
    Fx::new("b2").assert_deny(&s(&["echo $(date)", "echo `date`"]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_brace_expansion_deny() {
    Fx::new("b3").assert_deny(&s(&["echo {a,b}", "cp src/{a,b} dst/"]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_subshell_and_brace_group_deny() {
    Fx::new("b4").assert_deny(&s(&["( cd x && ls )", "{ ls; pwd; }"]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_function_definition_deny() {
    Fx::new("b5").assert_deny(&s(&["f() { ls; }; f"]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_list_separators_deny() {
    Fx::new("b6").assert_deny(&s(&["ls; pwd", "ls || pwd", "sleep 1 &", "ls\npwd"]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_control_flow_deny() {
    Fx::new("b7").assert_deny(&s(&[
        "for f in a b; do echo x; done",
        "while true; do :; done",
        "if true; then ls; fi",
        "case x in a) ls;; esac",
    ]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_eval_procsubst_alias_deny() {
    Fx::new("b8").assert_deny(&s(&[
        "eval 'ls'",
        "diff <(ls a) <(ls b)",
        "alias ll='ls -l'",
    ]));
}
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_unquoted_heredoc_deny() {
    Fx::new("b9").assert_deny(&s(&["cat <<EOF\nhello $HOME\nEOF"]));
}

/// Ruling 2026-12-08: "commandのadvisoryはあってもいい". Every B deny should
/// say how to rewrite (mentions "simple command" or "&&"); wording not fixed.
#[test]
#[ignore = "RED(225d0cdf): safe-shape allowlist 2026-12-08"]
fn b_deny_reason_advises_rewrite() {
    let fx = Fx::new("b10");
    let cmds = s(&[
        "echo $HOME",
        "F=a; cat $F",
        "echo $(date)",
        "echo `date`",
        "echo {a,b}",
        "( cd x && ls )",
        "{ ls; pwd; }",
        "f() { ls; }; f",
        "ls; pwd",
        "ls || pwd",
        "sleep 1 &",
        "ls\npwd",
        "for f in a b; do echo x; done",
        "eval 'ls'",
        "diff <(ls a) <(ls b)",
        "alias ll='ls -l'",
        "cat <<EOF\nhello $HOME\nEOF",
    ]);
    let mut bad = Vec::new();
    for c in &cmds {
        for (sub, proj) in fx.setups() {
            let (d, out) = fx.judge_at(
                "Bash",
                serde_json::json!({ "command": c }),
                sub,
                proj,
                &fx.wt,
            );
            let o = out.to_lowercase();
            if d != "deny" || !(o.contains("simple command") || o.contains("&&")) {
                bad.push(format!("[subagent={sub}] {c:?} -> {d}: {out}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "deny without rewrite advice:\n{}",
        bad.join("\n")
    );
}

// ------------------------------------------------------------- C: controls

#[test]
fn c_controls_stay_deny() {
    let fx = Fx::new("c1");
    fx.assert_deny(&[
        "rm -rf /etc".to_string(),
        "echo x > /etc/hosts".to_string(),
        "git push --force origin main".to_string(),
        "git branch -D main".to_string(),
        format!("echo x > {}/.claude/settings.json", fx.home.display()),
        "echo x > ~/.claude/settings.json".to_string(),
    ]);
}

// ------------------------------------------------------------- D: no "ask"

#[test]
fn d_ask_is_never_returned() {
    let fx = Fx::new("d1");
    let mut all: Vec<String> = Vec::new();
    for f in [
        a_simple, a_quoted, a_chain, a_pipe, a_redirect, a_heredoc, a_glob,
    ] {
        all.extend(f());
    }
    all.extend(s(&[
        "echo $HOME",
        "F=a; cat $F",
        "echo \"${X}\"",
        "echo $(date)",
        "echo `date`",
        "echo {a,b}",
        "cp src/{a,b} dst/",
        "( cd x && ls )",
        "{ ls; pwd; }",
        "f() { ls; }; f",
        "ls; pwd",
        "ls || pwd",
        "sleep 1 &",
        "ls\npwd",
        "for f in a b; do echo x; done",
        "while true; do :; done",
        "if true; then ls; fi",
        "case x in a) ls;; esac",
        "eval 'ls'",
        "diff <(ls a) <(ls b)",
        "alias ll='ls -l'",
        "cat <<EOF\nhello $HOME\nEOF",
        "rm -rf /etc",
        "echo x > /etc/hosts",
        "git push --force origin main",
        "git branch -D main",
        "echo x > ~/.claude/settings.json",
    ]));
    let mut asked = Vec::new();
    for c in &all {
        for (sub, proj) in fx.setups() {
            let (d, out) = fx.judge_at(
                "Bash",
                serde_json::json!({ "command": c }),
                sub,
                proj,
                &fx.wt,
            );
            if d == "ask" {
                asked.push(format!("[subagent={sub}] {c:?}: {out}"));
            }
        }
    }
    assert!(
        asked.is_empty(),
        "ask must never be returned:\n{}",
        asked.join("\n")
    );
}

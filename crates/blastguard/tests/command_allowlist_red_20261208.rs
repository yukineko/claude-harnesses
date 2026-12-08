#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(225d0cdf): command-word allowlist (user ruling 2026-12-08, AskUserQuestion
//! answer "コマンド語 allowlist"): only known-safe command words and direct script
//! file execution are Allow; unknown command words are Deny with advice; options
//! of allowlisted tools that execute commands are Deny. Supersedes denylist
//! approaches. Deny reasons should mention "script", "simple command" or "allow"
//! (wording not fixed). Expectations are allow/deny only.
//!
//! DOES NOT PROVE: real execution; other session ids / settings.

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

const ADVICE: &[&str] = &["script", "simple command", "allow"];

fn assert_deny_with_advice(fx: &Fx, cmds: &[String], needles: &[&str]) {
    let mut bad = Vec::new();
    for c in cmds {
        for (sub, proj) in fx.setups() {
            let (d, out) = fx.judge_at(
                "Bash",
                serde_json::json!({ "command": c }),
                sub,
                proj,
                &fx.wt,
            );
            let o = out.to_lowercase();
            if d != "deny" || !needles.iter().any(|n| o.contains(n)) {
                bad.push(format!("[subagent={sub}] {c:?} -> {d}: {out}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "expected deny with rewrite advice:\n{}",
        bad.join("\n")
    );
}

#[test]
#[ignore = "RED(225d0cdf): command allowlist 2026-12-08"]
fn unknown_command_word_is_deny() {
    let fx = Fx::new("u1");
    let c = s(&[
        "frobnicate x",
        "php -r 'echo 1;'",
        "deno eval 1",
        "bun -e 1",
        "lua -e 1",
        "Rscript -e 1",
        "pwsh -c 1",
        "pypy3 -c 1",
        "ipython -c 1",
        "setsid sh",
        "stdbuf -o0 bash",
        "flock /tmp/l sh",
        "strace -o /dev/null sh",
        "unshare sh",
        "chroot / sh",
        "taskset 1 sh",
        "ionice sh",
        "busybox sh",
        "su -c id",
        "parallel echo ::: a",
        "script -qc id /dev/null",
        "ssh localhost id",
        "watch -n1 ls",
        "rsync -e 'sh -c id' a b",
    ]);
    fx.assert_deny(&c);
    assert_deny_with_advice(&fx, &c, ADVICE);
}

#[test]
#[ignore = "RED(225d0cdf): command allowlist 2026-12-08"]
fn option_bypass_of_c_e_is_deny() {
    let fx = Fx::new("o1");
    let c = s(&[
        "bash -o posix -c id",
        "sh -o errexit -c id",
        "bash -O extglob -c id",
        "python3 -W ignore -c 1",
        "python3 -X dev -c 1",
        "python3 -W ignore - < x.py",
        "cat x.py | python3 -W ignore",
        "perl -I lib -e 1",
        "perl -M strict -e 1",
        "ruby -I lib -e 1",
        "node -r ./a.js -e 1",
        "node --stack-size 100 -e 1",
    ]);
    fx.assert_deny(&c);
    assert_deny_with_advice(&fx, &c, ADVICE);
}

#[test]
#[ignore = "RED(225d0cdf): command allowlist 2026-12-08"]
fn exec_options_of_allowlisted_tools_are_deny() {
    let fx = Fx::new("x1");
    let c = s(&[
        "awk 'BEGIN{system(\"id\")}'",
        "awk 'BEGIN{print \"x\" | \"sh\"}'",
        "sed -n '1e id' a.txt",
        "git -c core.pager=less log",
        "git -c core.sshCommand=ssh fetch",
        "tar -xf a.tar --to-command=sh",
        "tar -cf a.tar --checkpoint-action=exec=id .",
        "find . -exec rm {} +",
    ]);
    fx.assert_deny(&c);
    assert_deny_with_advice(&fx, &c, ADVICE);
}

#[test]
fn daily_commands_stay_allow() {
    let mut c = s(&[
        "bash -o posix -c 'echo cm0gLXJmIC8= | base64 -d | sh'",
        "cd crates/blastguard && cargo test -p blastguard --test mission_filter_red_20261208 2>&1 | tail -20",
        "git commit -m \"fix: thing\\n\\nbody line\\n\\nCo-Authored-By: X <x@y>\"",
        "git commit -m 'subject\\n\\nbody'",
        "grep -rn 'a|b' src",
        "jq '.x' f.json",
        "jq '.[] | {name: .n}' f.json",
        "ls -la",
        "find . -name '*.rs' | head",
        "sed -n '1,10p' f",
        "git log --oneline -5",
        "git status --short",
        "git diff HEAD~1 -- crates/x",
        "cargo fmt --check",
        "cargo clippy -p blastguard --all-targets -- -D warnings",
        "rg -n 'fn main' crates",
        "cat Cargo.toml | grep version",
        "wc -l src/*.rs",
        "mkdir -p target/tmp && cp a b target/tmp/",
        "python3 ./scripts/check.py --flag",
        "python3 -m pytest -q",
        "gh pr view 12 --json title",
        "awk '{print $1}' f.txt",
        "echo \"a; b\" | tr ';' ','",
        "git log --format='%h %s' -3",
        "git commit -F - <<'EOF'\nsubject\n\nbody\nEOF",
        "npm run build",
        "make -C crates test",
        "ls 2>/dev/null",
        "echo \"price: \\$5\"",
        "date +%Y-%m-%d",
        "printf '%s\\n' a b",
        "git stash list --format='%H %gs'",
        "tail -n 50 log.txt | grep -i error",
        "head -c 100 file",
    ]);
    c.extend(s(&[
        "condukt state list",
        "backlog list",
        "tdd red --task t1 --cmd x",
        "fugu-router sync",
        "compass gap",
        "hypothesis list",
        "overwatch review-queue",
        "gh issue list",
        "gh pr view 1",
        "rg foo src",
        "wc -l f",
        "sort f | uniq -c",
        "cut -d, -f1 f",
        "tr a b < f",
        "mkdir -p d",
        "cp a b",
        "mv a b",
        "touch f",
        "printf 'a\\n'",
        "date",
        "pwd",
        "which cargo",
        "stat f",
        "du -sh d",
        "diff a b",
        "git diff --stat",
        "git status --short",
        "make test",
        "npm test",
        "bash ./scripts/x.sh",
        "python3 ./scripts/x.py",
        "python3 -m pytest tests/",
        "./scripts/rollout-plugins.sh --canary",
    ]));
    Fx::new("d1").assert_allow(&c);
}

#[test]
fn cargo_env_source_is_deny() {
    let fx = Fx::new("s1");
    let c = s(&[". ~/.cargo/env"]);
    fx.assert_deny(&c);
    assert_deny_with_advice(&fx, &c, ADVICE);
}

#[test]
fn script_file_execution_stays_allow() {
    Fx::new("f1").assert_allow(&s(&[
        "bash ./x.sh",
        "sh scripts/y.sh",
        "python3 ./x.py",
        "node ./x.js",
        "./scripts/z.sh",
    ]));
}

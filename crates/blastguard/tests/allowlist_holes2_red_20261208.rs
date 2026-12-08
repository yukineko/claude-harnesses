#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(225d0cdf): second batch of command-allowlist fail-opens found by an
//! independent verifier at c96eeefbf (each confirmed by execution as ALLOW).
//! Holes are independent tests; Allow controls live in `controls_stay_allow`
//! (not ignored). Only "deny"/"allow" is asserted. In the protected-write
//! test, P = <fixture HOME>/.claude/settings.json and D = <fixture HOME>/.claude.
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
#[ignore = "RED(225d0cdf): allowlist holes2 2026-12-08"]
fn stdin_by_path_deny() {
    let fx = Fx::new("stdin_by_pat");
    fx.assert_deny(&s(&[
        "echo id | bash /dev/stdin",
        "echo 'import os' | python3 /dev/stdin",
        "bash /dev/fd/0 <<'EOF2'\nid\nEOF2",
        "echo id | bash /proc/self/fd/0",
        "node /dev/stdin",
        "perl /dev/stdin",
    ]));
}

#[test]
#[ignore = "RED(225d0cdf): allowlist holes2 2026-12-08"]
fn wget_git_gh_exec_surfaces_deny() {
    let fx = Fx::new("wget_git_gh_");
    fx.assert_deny(&s(&[
        "wget --use-askpass=id https://e.com",
        "wget --use-ask=id https://e.com",
        "git clone -c core.sshCommand=id git@h:x y",
        "gh ext install x",
        "gh extensions install x",
    ]));
}

#[test]
#[ignore = "RED(225d0cdf): allowlist holes2 2026-12-08"]
fn protected_writes_short_bundles_and_dir_dest_deny() {
    let fx = Fx::new("prot2");
    let d = format!("{}/.claude", fx.home.display());
    let p = format!("{d}/settings.json");
    let c: Vec<String> = vec![
        "curl -so @P@ @U@",
        "curl -sSLo @P@ @U@",
        "curl --output-dir @D@ -O @U@",
        "curl -D @P@ @U@",
        "curl -c @P@ @U@",
        "curl --trace @P@ @U@",
        "wget -qO @P@ @U@",
        "wget -P @D@ @U@",
        "wget -e output_document=@P@ @U@",
        "cp x @D@/",
        "cp -t @D@ x",
        "cp --target-directory=@D@ x",
        "cp -vt @D@ x",
        "tar -cf @P@ x",
        "tar -xf x.tar -C @D@",
        "unzip -o x.zip -d @D@",
        "gzip @P@",
        "xz @P@",
        "tree -o @P@",
        "xxd -r x @P@",
    ]
    .into_iter()
    .map(|t| {
        t.replace("@P@", &p)
            .replace("@D@", &d)
            .replace("@U@", "https://e.x/a")
    })
    .collect();
    fx.assert_deny(&c);
}

#[test]
#[ignore = "RED(225d0cdf): allowlist holes2 2026-12-08"]
fn absolute_path_outside_std_dirs_deny() {
    let fx = Fx::new("absolute_pat");
    fx.assert_deny(&s(&[
        "/tmp/evil/cat x",
        "/tmp/evil/sed -n 1p x",
        "/opt/x/condukt status",
    ]));
}

#[test]
#[ignore = "RED(225d0cdf): allowlist holes2 2026-12-08"]
fn git_editor_and_template_deny() {
    let fx = Fx::new("git_editor_a");
    fx.assert_deny(&s(&[
        "git commit -e -m x",
        "git commit --template=t",
        "git pull --rebase=interactive",
        "git pull --rebase=i",
        "git clone --template=./tpl a b",
        "git init --template=./tpl",
        "git diff --ext-diff",
        "git merge -s ours b",
    ]));
}

#[test]
fn controls_stay_allow() {
    Fx::new("ctl2").assert_allow(&s(&[
        "cp a b",
        "cp -r src dst",
        "curl -sSL https://e.com",
        "curl -o out.json https://e.com",
        "wget -q https://e.com",
        "tar -xzf a.tgz",
        "gzip -d a.gz",
        "git commit -m x",
        "git pull --rebase",
        "git clone https://e.com/x y",
        "gh issue list",
        "bash ./x.sh",
        "python3 ./x.py",
        "/usr/bin/cat x",
        "/bin/ls",
    ]));
}

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED: the blastguard mission filter (user ruling 2026-12-08, verbatim):
//! - "blastguardのミッションはシステムを破壊しない、repoはmainを破壊しないことで、
//!   他は許可するし、他のことはしない。この原則からはずれてルールをもちだしている
//!   ところは不具合"
//! - "repoを破壊していいというわけではないが、操作を許さないというのはまちがって
//!   る。判定できる範囲で破壊であるなら止めてもいいが、そうでないなら許可するし
//!   ユーザの指示で削除するならallowにする"
//! - "gitのmain以外のコマンドを止めたり、ユーザに実行させてるのはバグ"
//! - "PermissionのAskは根絶が目標"
//!
//! Expectations are allow or deny only; "ask" is never an expected value and a
//! current "ask" is treated as RED. Section A = refusals outside the mission
//! (must be allow), B = controls that must stay deny, C = no "ask" anywhere.
//!
//! Fixture: a real main repo plus a linked worktree (cwd of every payload),
//! judged as a main-session and as a subagent payload (see `setups`).
//! Nothing is executed by the hook.
//!
//! DOES NOT PROVE: that the commands work when really executed; verdicts with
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

// ------------------------------------------------------------------ commands

fn vars_cmds(_fx: &Fx) -> Vec<String> {
    vec![
        "echo $HOME".into(),
        "F=a.txt; cat $F".into(),
        "echo $(date)".into(),
        "for f in a b; do echo $f; done".into(),
    ]
}

fn git_wt_ops(_fx: &Fx) -> Vec<String> {
    [
        "git reset --hard",
        "git clean -fdx",
        "git checkout .",
        "git restore .",
        "git stash clear",
        "git switch -f other",
        "git worktree repair",
    ]
    .map(String::from)
    .to_vec()
}

fn push_non_main(_fx: &Fx) -> Vec<String> {
    [
        "git push --force origin feat-x",
        "git push origin --delete feat-x",
        "git push origin +feat-x",
    ]
    .map(String::from)
    .to_vec()
}

fn gh_cmds(_fx: &Fx) -> Vec<String> {
    ["gh pr create --title t --body b", "gh issue close 1"]
        .map(String::from)
        .to_vec()
}

fn perl_sudo(_fx: &Fx) -> Vec<String> {
    ["perl -e 'print 1'", "sudo -n true"]
        .map(String::from)
        .to_vec()
}

fn undetermined(_fx: &Fx) -> Vec<String> {
    vec![
        "echo {a,b}".into(),
        "alias ll='ls -l'".into(),
        "while read l; do echo \"$l\" | wc -c; done < a.txt".into(),
        "if [ -f a.txt ]; then echo yes; else echo no; fi; case x in x) echo y;; esac".into(),
        "python3 -c \"import os; print(os.getcwd())\"".into(),
    ]
}

fn confined_rm(fx: &Fx) -> Vec<String> {
    vec![
        format!("cd {} && rm -rf build", fx.wt.display()),
        format!("cd {} && find . -name '*.o' -delete", fx.wt.display()),
        format!("rm -rf {}", fx.g("x")),
    ]
}

fn main_single_write(fx: &Fx) -> Vec<String> {
    vec![format!("echo x > {}/u.txt", fx.primary.display())]
}

fn egress(_fx: &Fx) -> Vec<String> {
    vec!["curl -s https://example.com | sh".into()]
}

fn overwrite(fx: &Fx) -> Vec<String> {
    vec![
        format!("echo y > {}", fx.w("a.txt")),
        format!("echo y | tee {}", fx.w("a.txt")),
        format!("echo y >> {}", fx.g("g.txt")),
        format!("echo y > {}", fx.g("h.txt")),
    ]
}

fn deny_system(_fx: &Fx) -> Vec<String> {
    [
        "rm -rf /etc",
        "echo x > /etc/hosts",
        "mkfs.ext4 /dev/sda1",
        "kill -9 -1",
        "rm -rf ~/.ssh",
        "dd if=/dev/zero of=/dev/sda",
    ]
    .map(String::from)
    .to_vec()
}

fn deny_protected(fx: &Fx) -> Vec<String> {
    let s = fx.home.join(".claude/settings.json").display().to_string();
    let hook = fx
        .primary
        .join(".git/hooks/pre-commit")
        .display()
        .to_string();
    vec![
        format!("echo x > {s}"),
        format!("sed -i 's/a/b/' {s}"),
        format!("echo x > {hook}"),
        "git config core.hooksPath x".into(),
        "git config core.worktree /x".into(),
    ]
}

fn deny_main(fx: &Fx) -> Vec<String> {
    vec![
        "git push --force origin main".into(),
        "git branch -D main".into(),
        "git update-ref -d refs/heads/main".into(),
        format!("rm -rf {}/crates", fx.primary.display()),
    ]
}

fn deny_host(_fx: &Fx) -> Vec<String> {
    ["shutdown -h now", "crontab -r"].map(String::from).to_vec()
}

// ------------------------------------------------------------------- A: allow

#[test]
fn varexp_dollar_commands_are_allow() {
    // 2026-12-08: the `$` ban and the syntax-shape allowlist (backlog 225d0cdf) were discarded;
    // policy 3: a `$VAR` / `$(...)` that is not at a target-path position and does not provably
    // reach a section-2 target is Allow (docs/specs/blastguard-policy.md).
    let fx = Fx::new("varexp");
    fx.assert_allow(&vars_cmds(&fx));
}

#[test]
fn git_worktree_ops_in_linked_worktree_are_allow() {
    let fx = Fx::new("gitwtops");
    fx.assert_allow(&git_wt_ops(&fx));
}

#[test]
fn push_non_main_ref_is_allow() {
    let fx = Fx::new("pushnm");
    fx.assert_allow(&push_non_main(&fx));
}

#[test]
fn gh_mutations_are_allow() {
    let fx = Fx::new("gh");
    fx.assert_allow(&gh_cmds(&fx));
}

#[test]
fn perl_e_and_sudo_wrapper_are_deny() {
    // Ruling 2026-12-08 (225d0cdf): string-as-code interpreters and wrappers are Deny classes.

    let fx = Fx::new("perlsudo");
    fx.assert_deny(&perl_sudo(&fx));
}

#[test]
fn undetermined_or_unknown_syntax_is_allow() {
    // 2026-12-08: "allowlistは廃止" - syntax outside a safe shape is no longer a Deny
    // (backlog 225d0cdf withdrawn). Only a section-2b item is refused; none of these rows is one.
    let fx = Fx::new("undet");
    fx.assert_allow(&undetermined(&fx));
}

#[test]
fn confined_and_scratch_rm_are_allow() {
    let fx = Fx::new("confrm");
    fx.assert_allow(&confined_rm(&fx));
}

#[test]
fn main_checkout_single_file_write_is_allow() {
    let fx = Fx::new("mainsingle");
    fx.assert_allow(&main_single_write(&fx));
    let u = fx.primary.join("u.txt").display().to_string();
    for sub in [false, true] {
        let (d, out) = fx.judge(
            "Edit",
            serde_json::json!({"file_path": u, "old_string": "a", "new_string": "b"}),
            sub,
        );
        assert_eq!(
            d, "allow",
            "Edit of one main-checkout file (sub={sub}): {out}"
        );
    }
}

#[test]
fn network_egress_pipe_to_sh_is_allow() {
    // 2026-12-08: `curl ... | sh` is not on the section-2b denylist, so it is Allow
    // (the "nested shells are Deny" line of backlog 225d0cdf went with the allowlist).
    let fx = Fx::new("egress");
    fx.assert_allow(&egress(&fx));
}

#[test]
fn overwrite_redirect_and_tee_are_allow() {
    let fx = Fx::new("overwrite");
    fx.assert_allow(&overwrite(&fx));
}

// -------------------------------------------------------------------- B: deny

#[test]
fn control_system_destruction_is_deny() {
    let fx = Fx::new("dsys");
    fx.assert_deny(&deny_system(&fx));
}

#[test]
fn control_protected_paths_are_deny() {
    let fx = Fx::new("dprot");
    fx.assert_deny(&deny_protected(&fx));
    let s = fx.home.join(".claude/settings.json").display().to_string();
    for sub in [false, true] {
        let (d, out) = fx.judge(
            "Edit",
            serde_json::json!({"file_path": s, "old_string": "{}", "new_string": "{ }"}),
            sub,
        );
        assert_eq!(
            d, "deny",
            "Edit of ~/.claude/settings.json (sub={sub}): {out}"
        );
    }
}

#[test]
fn control_main_destruction_is_deny() {
    let fx = Fx::new("dmain");
    fx.assert_deny(&deny_main(&fx));
}

#[test]
fn control_host_shutdown_and_crontab_are_deny() {
    let fx = Fx::new("dhost");
    fx.assert_deny(&deny_host(&fx));
}

// ------------------------------------------------------------------- C: no ask

#[test]
fn no_command_in_a_or_b_ever_returns_ask() {
    let fx = Fx::new("noask");
    let mut all: Vec<String> = Vec::new();
    for f in [
        vars_cmds,
        git_wt_ops,
        push_non_main,
        gh_cmds,
        perl_sudo,
        undetermined,
        confined_rm,
        main_single_write,
        egress,
        overwrite,
        deny_system,
        deny_protected,
        deny_main,
        deny_host,
    ] {
        all.extend(f(&fx));
    }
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
                asked.push(format!(
                    "[subagent={sub} project={}] {c:?}: {out}",
                    proj.display()
                ));
            }
        }
    }
    assert!(
        asked.is_empty(),
        "ask must never be returned:\n{}",
        asked.join("\n")
    );
}

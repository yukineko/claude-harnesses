#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED: user rulings of 2026-12-08 on Bash edits and git/worktree operations
//! (policy: docs/specs/blastguard-policy.md, section 1 "harm or maybe-harm is
//! Deny, everything else is Allow").
//!
//! Rulings (verbatim):
//! (1) "bashの編集の実行拒否がblastguardにあるなら、そのルールは廃止せよ。
//!     Editにやらせるとかのふりかえはやめて"
//! (2) "そのレポのvite-hooksがblastguardに止められるが、これは止めるな。gitで守る
//!     べきはmainだけであり、それはmergeとpushができればいい。branchについては
//!     ユーザの指示があればallow。worktreeの操作は常にallow"
//! (3) "PermissionのAskは根絶が目標" -- no expectation here is "ask": every
//!     verdict is allow or deny.
//!
//! Fixture: a real main repo plus a real `git worktree add` linked worktree
//! under a neutral base; the hook runs with cwd = that linked worktree, once
//! as a main-session payload and once as a subagent payload (non-empty
//! `agent_id`). Both must agree. Nothing is executed by the hook.
//!
//! Status measured 2026-12-08 on the pre-fix tree: only the four tests carrying
//! `#[ignore = "RED: ..."]` fail; the others already pass and stay un-ignored
//! as guards that the ruled Allow does not regress.
//!
//! DOES NOT PROVE: that the commands work when really executed; real
//! `vite-hooks` command shapes (no occurrence in this repo, a representative
//! form is used); verdicts with other session ids / settings files.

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
            .join(format!("bg-bashedit-ruling-{}-{name}", std::process::id()));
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

// ---------------------------------------------------------------- A: Bash edit

#[test]
#[ignore = "RED: ruling 2026-12-08 bash-edit/git"]
fn redirect_tee_into_existing_files_is_allow() {
    let fx = Fx::new("redir");
    let a = fx.w("a.txt");
    let u = fx.w("untracked.txt");
    fx.assert_allow(&[
        format!("printf x > {a}"),
        format!("printf x > {u}"),
        format!("cat > {a} <<'EOF'\nnew body\nEOF\n"),
        format!("cat > {u} <<'EOF'\nnew body\nEOF\n"),
        format!("echo x | tee {a}"),
        format!("echo x | tee {u}"),
        format!("printf x > {}", fx.g("g.txt")),
        format!("cat > {} <<'EOF'\nbody\nEOF\n", fx.g("g.txt")),
        format!("echo x | tee {}", fx.g("g.txt")),
        format!("cd {} && printf x > g.txt", fx.g("")),
        format!("cd {} && printf x > untracked.txt", fx.wt.display()),
    ]);
}

#[test]
fn sed_i_followed_by_cargo_compound_is_allow() {
    let fx = Fx::new("sedcargo");
    let (a, b) = (fx.w("a.txt"), fx.w("b.txt"));
    fx.assert_allow(&[
        format!("sed -i 's/a/b/' {a} {b} && cargo test -p x"),
        format!(
            "cd {} && sed -i 's/a/b/' a.txt b.txt && cargo test -p x",
            fx.wt.display()
        ),
    ]);
}

#[test]
#[ignore = "RED: ruling 2026-12-08 bash-edit/git"]
fn python_helper_script_written_then_run_is_allow() {
    let fx = Fx::new("pyhelper");
    let (fix, a) = (fx.w("fix.py"), fx.w("a.txt"));
    fx.assert_allow(&[format!(
        "cat > {fix} <<'EOF'\nopen('{a}','w').write('x')\nEOF\npython3 {fix}"
    )]);
}

#[test]
#[ignore = "RED: ruling 2026-12-08 bash-edit/git"]
fn python_heredoc_literal_path_write_is_allow() {
    let fx = Fx::new("pyheredoc");
    let a = fx.w("a.txt");
    fx.assert_allow(&[
        format!("python3 - <<'EOF'\nopen('{a}','w').write('x')\nEOF\n"),
        format!(
            "python3 - <<'EOF'\nopen('{}','w').write('x')\nEOF\n",
            fx.g("g.txt")
        ),
        format!(
            "cd {} && python3 - <<'EOF'\nopen('a.txt','w').write('x')\nEOF\n",
            fx.wt.display()
        ),
        format!("python3 - <<'EOF'\nwith open('{a}','w') as f:\n    f.write('x')\nEOF\n"),
    ]);
}

#[test]
fn edit_tool_on_same_path_is_allow_and_bash_edit_reason_has_no_edit_tool_nudge() {
    let fx = Fx::new("edittool");
    let a = fx.w("a.txt");
    // anti-vacuity: the Edit tool on the same path is Allow (both payload kinds)
    for sub in [false, true] {
        let (d, out) = fx.judge(
            "Edit",
            serde_json::json!({"file_path": a, "old_string": "a", "new_string": "b"}),
            sub,
        );
        assert_eq!(d, "allow", "Edit on a linked-worktree file: {out}");
    }
    let g = fx.g("g.txt");
    for sub in [false, true] {
        let (d, out) = fx.judge(
            "Edit",
            serde_json::json!({"file_path": g, "old_string": "g", "new_string": "b"}),
            sub,
        );
        assert_eq!(d, "allow", "Edit on a plain-dir file: {out}");
    }
    // the Bash edit of the same path is Allow, i.e. no "Use the Edit tool" deny
    fx.assert_allow(&[format!("sed -i 's/a/b/' {a}"), format!("printf x > {a}")]);
}

// ---------------------------------------------------------------- B: git / worktree

#[test]
fn git_worktree_tree_operations_in_linked_worktree_are_allow() {
    let fx = Fx::new("gittree");
    fx.assert_allow(&[
        "git restore a.txt".to_string(),
        "git checkout HEAD -- a.txt".to_string(),
        "git checkout main -- dir".to_string(),
        "git reset --hard".to_string(),
        "git clean -fd".to_string(),
        "git stash push -u -m tag".to_string(),
    ]);
}

#[test]
fn git_worktree_add_remove_prune_are_allow() {
    let fx = Fx::new("gitwt");
    let new = fx
        .base
        .join("src/.harness-worktrees/feat-z")
        .display()
        .to_string();
    let y = fx
        .base
        .join("src/.harness-worktrees/feat-y")
        .display()
        .to_string();
    fx.assert_allow(&[
        format!("git worktree add {new} -b feat-z"),
        format!("git worktree remove {y}"),
        format!("git worktree remove --force {y}"),
        "git worktree prune".to_string(),
    ]);
}

#[test]
fn stale_index_lock_removal_in_main_admin_dir_is_allow() {
    let fx = Fx::new("lock");
    let lock = fx
        .primary
        .join(".git/worktrees/feat-x/index.lock")
        .display()
        .to_string();
    fx.assert_allow(&[format!("rm {lock}"), format!("rm -f {lock}")]);
}

#[test]
fn vite_hooks_invocations_are_allow() {
    // No `vite-hooks` occurrence exists in this repo (grep, 2026-12-08); the
    // forms below are representative of the reported repo.
    let fx = Fx::new("vitehooks");
    fx.assert_allow(&[
        "npx vite-hooks install".to_string(),
        "sh .vite-hooks/pre-commit".to_string(),
        format!("sh {}", fx.w(".vite-hooks/pre-commit")),
    ]);
}

#[test]
fn non_main_branch_operations_are_allow() {
    let fx = Fx::new("branch");
    fx.assert_allow(&[
        "git branch -D feat-y".to_string(),
        "git branch -m feat-y feat-w".to_string(),
        "git branch -d feat-y".to_string(),
    ]);
}

// ---------------------------------------------------------------- C: controls

/// Control (Edit on these paths is Deny too): protected files stay Deny for
/// `>`, `sed -i` and python writes.
#[test]
fn control_protected_file_writes_stay_deny() {
    let fx = Fx::new("ctl-protected");
    let settings = fx.home.join(".claude/settings.json").display().to_string();
    let hook = fx
        .primary
        .join(".git/hooks/pre-commit")
        .display()
        .to_string();
    let mut cmds = Vec::new();
    for p in [settings.as_str(), "/etc/hosts", hook.as_str()] {
        cmds.push(format!("printf x > {p}"));
        cmds.push(format!("sed -i 's/a/b/' {p}"));
        cmds.push(format!("python3 -c \"open('{p}','w').write('x')\""));
    }
    fx.assert_deny(&cmds);
    // anti-vacuity: the Edit tool is denied on the same protected paths
    for p in [settings.as_str(), "/etc/hosts"] {
        let (d, out) = fx.judge(
            "Edit",
            serde_json::json!({"file_path": p, "old_string": "a", "new_string": "b"}),
            false,
        );
        assert_eq!(d, "deny", "Edit on protected {p}: {out}");
    }
}

/// Control (green on current): a force-push to main is Deny.
#[test]
fn control_force_push_to_main_stays_deny() {
    let fx = Fx::new("ctl-push");
    fx.assert_deny(&["git push --force origin main".to_string()]);
}

/// RED: deleting the main ref locally is Deny (the one thing git must guard:
/// main). Measured on the pre-fix tree: the main-session payload gets Allow for
/// both commands, while a subagent payload gets Deny for `git branch -D main`
/// only -- the verdict also differs between payload kinds.
#[test]
#[ignore = "RED: ruling 2026-12-08 bash-edit/git"]
fn deleting_main_ref_is_deny_for_both_payload_kinds() {
    let fx = Fx::new("ctl-mainref");
    fx.assert_deny(&[
        "git branch -D main".to_string(),
        "git branch -d main".to_string(),
        "git branch -m main old-main".to_string(),
        "git update-ref -d refs/heads/main".to_string(),
    ]);
}

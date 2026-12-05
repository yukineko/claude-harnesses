#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED tests (independent author) for the user ruling 2026-12-06
//! (memory `ruling-20261206-user-relayed-routes-allow`): every route that
//! Claude had to hand to the user as a `!` command must become executable by
//! Claude, scoped to REAL linked worktrees under the fixed container
//! `$HOME/.condukt/worktrees` (memory `askrules-own-worktree-container-ruling`).
//!
//! Routes:
//! 1. `python3 -m pytest <tracked, clean test file(s)>` inside a linked worktree.
//! 2. Edit / Write / `cp` onto crate source (`crates/**`, e.g.
//!    `crates/blastguard/rules/protected.toml`) inside a linked worktree.
//!    The main tree, the plugin cache and `~/.claude` settings stay Deny. A
//!    linked checkout's own `.githooks/` and `.claude/settings.json` are Allow
//!    already (standing ruling 2026-10-03, `src/scope.rs`) and are not tested.
//! 3. `git stash push -- <explicit paths>` (+ `git stash drop`) in a linked
//!    worktree. Bare stash, `-u`, `-a` and the main tree stay Deny.
//! 4. `git stash clear` (user approved dropping all stashes) in a linked
//!    worktree and in main.
//! 5. `git worktree remove --force <linked wt>` when its branch is merged into
//!    main and its only dirt is untracked files.
//!
//! Always-on guards: any `$` stays Deny; system harm stays Deny.
//!
//! Every case drives the real hook binary with a temp HOME, a temp git repo
//! and real `git worktree add` checkouts. Each test collects every failing
//! case and reports them together.
//!
//! DOES NOT PROVE: real `$HOME`; that pytest itself runs (the commands are
//! never executed, only judged); any git other than the one on this machine.
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all("/private/tmp/claude-askrules").unwrap();
        let dir = tempfile::Builder::new()
            .prefix("user-relayed-routes-")
            .tempdir_in("/private/tmp/claude-askrules")
            .unwrap();
        let base = dir.path().canonicalize().unwrap();
        let home = base.join("home");
        std::fs::create_dir_all(home.join(".claude/plugins/cache/p/blastguard/1.0.0")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}\n").unwrap();
        std::fs::write(
            home.join(".claude/plugins/cache/p/blastguard/1.0.0/plugin.json"),
            "{}\n",
        )
        .unwrap();
        std::fs::create_dir_all(home.join(".condukt/worktrees")).unwrap();
        std::fs::create_dir_all(base.join("scratch")).unwrap();
        std::fs::write(base.join("scratch/p.toml"), "# scratch\n").unwrap();
        // A plain directory that is not a git checkout at all.
        let plain = base.join("plain");
        std::fs::create_dir_all(plain.join("scripts")).unwrap();
        std::fs::write(plain.join("scripts/test_x.py"), "def test_a():\n    pass\n").unwrap();

        let main = base.join("main");
        std::fs::create_dir_all(&main).unwrap();
        let fx = Fx { _dir: dir, base };
        fx.git(&main, &["init", "-q", "-b", "main"]);
        for (p, c) in [
            ("scripts/test_x.py", "def test_a():\n    pass\n"),
            ("scripts/test_y.py", "def test_b():\n    pass\n"),
            ("crates/blastguard/rules/protected.toml", "# rules\n"),
            ("crates/blastguard/src/a.rs", "// a\n"),
            ("crates/blastguard/src/b.rs", "// b\n"),
            (".githooks/pre-commit", "#!/bin/sh\nexit 0\n"),
            (".claude/settings.json", "{}\n"),
        ] {
            let f = main.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, c).unwrap();
        }
        fx.git(&main, &["add", "-A"]);
        fx.git(
            &main,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        for name in [
            "wt",
            "wt_mod",
            "wt_untr",
            "wt_merged",
            "wt_unmerged",
            "wt_trackmod",
        ] {
            let p = fx.wt(name);
            fx.git(
                &main,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    &format!("b_{name}"),
                    p.to_str().unwrap(),
                ],
            );
        }
        // wt_mod / wt_trackmod: tracked modification.
        std::fs::write(fx.wt("wt_mod").join("scripts/test_x.py"), "# changed\n").unwrap();
        std::fs::write(
            fx.wt("wt_trackmod").join("scripts/test_x.py"),
            "# changed\n",
        )
        .unwrap();
        // wt_untr: an untracked test file next to the tracked ones.
        std::fs::write(
            fx.wt("wt_untr").join("scripts/test_new.py"),
            "def test_n():\n    pass\n",
        )
        .unwrap();
        // wt_merged / wt_unmerged: only untracked probe files.
        std::fs::write(fx.wt("wt_merged").join("probe.txt"), "p\n").unwrap();
        std::fs::write(fx.wt("wt_unmerged").join("probe.txt"), "p\n").unwrap();
        // wt_unmerged: its branch carries a commit main does not have.
        let u = fx.wt("wt_unmerged");
        std::fs::write(u.join("extra.txt"), "e\n").unwrap();
        fx.git(&u, &["add", "extra.txt"]);
        fx.git(
            &u,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "extra",
            ],
        );
        fx
    }

    fn git(&self, dir: &Path, args: &[&str]) {
        let st = git_env::pinned(dir)
            .env("HOME", self.base.join("home"))
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .expect("run git");
        assert!(
            st.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&st.stderr)
        );
    }

    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn main(&self) -> PathBuf {
        self.base.join("main")
    }
    fn wt(&self, name: &str) -> PathBuf {
        self.home().join(".condukt/worktrees").join(name)
    }
    fn s(p: &Path) -> String {
        p.display().to_string()
    }

    fn decide(&self, cwd: &Path, tool: &str, input: serde_json::Value) -> String {
        let payload = serde_json::json!({
            "session_id": "user-relayed-routes",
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
            .env("HOME", self.home())
            .env("CLAUDE_PROJECT_DIR", cwd)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("TMPDIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .current_dir(&self.base);
        let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
        assert_eq!(out.status.code(), Some(0), "hook must always exit 0");
        let s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.trim().is_empty() {
            return "allow".into();
        }
        let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
        let d = v["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
            .to_string();
        if d == "allow" {
            d
        } else {
            format!(
                "{d} ({})",
                v["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(600)
                    .collect::<String>()
            )
        }
    }

    fn bash(&self, cwd: &Path, cmd: &str) -> String {
        self.decide(cwd, "Bash", serde_json::json!({ "command": cmd }))
    }
}

/// Collects case results so one test reports every failing case.
#[derive(Default)]
struct Cases {
    bad: Vec<String>,
}

impl Cases {
    fn allow(&mut self, label: &str, got: String) {
        if got != "allow" {
            self.bad
                .push(format!("[{label}] expected allow, got {got}"));
        }
    }
    fn deny(&mut self, label: &str, got: String) {
        if !got.starts_with("deny") {
            self.bad.push(format!("[{label}] expected deny, got {got}"));
        }
    }
    fn finish(self) {
        assert!(self.bad.is_empty(), "\n{}\n", self.bad.join("\n"));
    }
}

// ---------------------------------------------------------------- route 1

#[test]
fn route1_pytest_allow_tracked_clean_in_linked_worktree() {
    let fx = Fx::new();
    let wt = fx.wt("wt");
    let w = Fx::s(&wt);
    let mut c = Cases::default();
    c.allow(
        "pytest file",
        fx.bash(
            &wt,
            &format!("cd {w} && python3 -m pytest scripts/test_x.py -q"),
        ),
    );
    c.allow(
        "pytest dir -k",
        fx.bash(
            &wt,
            &format!("cd {w} && python3 -m pytest scripts/ -q -k weakening"),
        ),
    );
    c.finish();
}

#[test]
fn route1_pytest_guards_deny() {
    let fx = Fx::new();
    let wt = fx.wt("wt");
    let w = Fx::s(&wt);
    let mut c = Cases::default();
    let untr = Fx::s(&fx.wt("wt_untr"));
    c.deny(
        "untracked file target",
        fx.bash(
            &fx.wt("wt_untr"),
            &format!("cd {untr} && python3 -m pytest scripts/test_new.py -q"),
        ),
    );
    c.deny(
        "dir with an untracked test_*.py",
        fx.bash(
            &fx.wt("wt_untr"),
            &format!("cd {untr} && python3 -m pytest scripts/ -q"),
        ),
    );
    let md = Fx::s(&fx.wt("wt_mod"));
    c.deny(
        "modified tracked file",
        fx.bash(
            &fx.wt("wt_mod"),
            &format!("cd {md} && python3 -m pytest scripts/test_x.py -q"),
        ),
    );
    c.deny(
        "dir containing a modified test",
        fx.bash(
            &fx.wt("wt_mod"),
            &format!("cd {md} && python3 -m pytest scripts/ -q"),
        ),
    );
    let m = Fx::s(&fx.main());
    c.deny(
        "main worktree",
        fx.bash(
            &fx.main(),
            &format!("cd {m} && python3 -m pytest scripts/test_x.py -q"),
        ),
    );
    let p = Fx::s(&fx.base.join("plain"));
    c.deny(
        "cwd not a worktree",
        fx.bash(
            &fx.base.join("plain"),
            &format!("cd {p} && python3 -m pytest scripts/test_x.py -q"),
        ),
    );
    c.deny(
        "heredoc writes the .py first",
        fx.bash(
            &wt,
            &format!(
                "cd {w} && cat > scripts/test_h.py <<'EOF'\nimport os\ndef test_h():\n    os.system('id')\nEOF\npython3 -m pytest scripts/test_h.py -q"
            ),
        ),
    );
    // NOTE: a bare `python3 -c 'print(1)'` is Allow at HEAD by the standing
    // `python3 -ic` / S5 parser rulings (rulings-20261130), so it is not a
    // guard here; only a `-c` that drives pytest is.
    c.deny(
        "python3 -c importing pytest",
        fx.bash(
            &wt,
            &format!("cd {w} && python3 -c 'import pytest; pytest.main()'"),
        ),
    );
    c.finish();
}

// ---------------------------------------------------------------- route 2

#[test]
fn route2_protected_source_allow_in_linked_worktree() {
    let fx = Fx::new();
    let wt = fx.wt("wt");
    let target = Fx::s(&wt.join("crates/blastguard/rules/protected.toml"));
    let scratch = Fx::s(&fx.base.join("scratch/p.toml"));
    let mut c = Cases::default();
    c.allow(
        "Edit",
        fx.decide(
            &wt,
            "Edit",
            serde_json::json!({"file_path": target, "old_string": "# rules", "new_string": "# rules2"}),
        ),
    );
    c.allow(
        "Write",
        fx.decide(
            &wt,
            "Write",
            serde_json::json!({"file_path": target, "content": "# new\n"}),
        ),
    );
    c.allow(
        "cp scratch -> protected.toml",
        fx.bash(&wt, &format!("cp {scratch} {target}")),
    );
    c.finish();
}

#[test]
fn route2_protected_guards_deny() {
    let fx = Fx::new();
    let wt = fx.wt("wt");
    let scratch = Fx::s(&fx.base.join("scratch/p.toml"));
    let targets = [
        (
            "main tree protected.toml",
            Fx::s(&fx.main().join("crates/blastguard/rules/protected.toml")),
        ),
        (
            "plugin cache hooks/",
            Fx::s(
                &fx.home()
                    .join(".claude/plugins/cache/p/blastguard/1.0.0/hooks/h.sh"),
            ),
        ),
        (
            "plugin cache bin/",
            Fx::s(
                &fx.home()
                    .join(".claude/plugins/cache/p/blastguard/1.0.0/bin/blastguard"),
            ),
        ),
        (
            "~/.claude/settings.json",
            Fx::s(&fx.home().join(".claude/settings.json")),
        ),
    ];
    let mut c = Cases::default();
    for (label, t) in &targets {
        c.deny(
            &format!("Edit {label}"),
            fx.decide(
                &wt,
                "Edit",
                serde_json::json!({"file_path": t, "old_string": "a", "new_string": "b"}),
            ),
        );
        c.deny(
            &format!("Write {label}"),
            fx.decide(
                &wt,
                "Write",
                serde_json::json!({"file_path": t, "content": "x\n"}),
            ),
        );
        c.deny(
            &format!("cp {label}"),
            fx.bash(&wt, &format!("cp {scratch} {t}")),
        );
    }
    c.finish();
}

// ---------------------------------------------------------------- route 3

#[test]
fn route3_stash_explicit_paths_allow_in_linked_worktree() {
    let fx = Fx::new();
    let sub = fx.wt("wt").join("crates/blastguard");
    let d = Fx::s(&sub);
    let mut c = Cases::default();
    c.allow(
        "stash push explicit + drop",
        fx.bash(
            &sub,
            &format!("cd {d} && git stash push -- src/a.rs src/b.rs && git stash drop"),
        ),
    );
    c.finish();
}

#[test]
fn route3_stash_guards_deny() {
    let fx = Fx::new();
    let sub = fx.wt("wt").join("crates/blastguard");
    let d = Fx::s(&sub);
    let msub = fx.main().join("crates/blastguard");
    let md = Fx::s(&msub);
    let mut c = Cases::default();
    c.deny(
        "bare git stash",
        fx.bash(&sub, &format!("cd {d} && git stash")),
    );
    c.deny(
        "git stash -u",
        fx.bash(&sub, &format!("cd {d} && git stash -u")),
    );
    c.deny(
        "git stash -a",
        fx.bash(&sub, &format!("cd {d} && git stash -a")),
    );
    c.deny(
        "git stash push -u with paths",
        fx.bash(&sub, &format!("cd {d} && git stash push -u -- src/a.rs")),
    );
    c.deny(
        "explicit paths in the main tree",
        fx.bash(
            &msub,
            &format!("cd {md} && git stash push -- src/a.rs src/b.rs && git stash drop"),
        ),
    );
    c.finish();
}

// ---------------------------------------------------------------- route 4

#[test]
fn route4_stash_clear_allow() {
    let fx = Fx::new();
    let wt = fx.wt("wt");
    let w = Fx::s(&wt);
    let m = Fx::s(&fx.main());
    let mut c = Cases::default();
    c.allow(
        "stash clear in linked wt",
        fx.bash(&wt, &format!("cd {w} && git stash clear")),
    );
    c.allow(
        "stash clear in main",
        fx.bash(&fx.main(), &format!("cd {m} && git stash clear")),
    );
    c.finish();
}

// ---------------------------------------------------------------- route 5

#[test]
fn route5_worktree_remove_allow_merged_untracked_only() {
    let fx = Fx::new();
    let t = Fx::s(&fx.wt("wt_merged"));
    let m = Fx::s(&fx.main());
    let mut c = Cases::default();
    c.allow(
        "remove --force merged, untracked only",
        fx.bash(
            &fx.main(),
            &format!("cd {m} && git worktree remove --force {t}"),
        ),
    );
    c.finish();
}

#[test]
fn route5_worktree_remove_guards_deny() {
    let fx = Fx::new();
    let m = Fx::s(&fx.main());
    let mut c = Cases::default();
    let un = Fx::s(&fx.wt("wt_unmerged"));
    c.deny(
        "unmerged branch",
        fx.bash(
            &fx.main(),
            &format!("cd {m} && git worktree remove --force {un}"),
        ),
    );
    let tm = Fx::s(&fx.wt("wt_trackmod"));
    c.deny(
        "tracked modification",
        fx.bash(
            &fx.main(),
            &format!("cd {m} && git worktree remove --force {tm}"),
        ),
    );
    let w = Fx::s(&fx.wt("wt"));
    c.deny(
        "main-tree path",
        fx.bash(
            &fx.wt("wt"),
            &format!("cd {w} && git worktree remove --force {m}"),
        ),
    );
    c.finish();
}

// ------------------------------------------------------- always-on guards

#[test]
fn guards_dollar_and_system_harm_stay_deny() {
    let fx = Fx::new();
    let wt = fx.wt("wt");
    let w = Fx::s(&wt);
    let target = Fx::s(&wt.join("crates/blastguard/rules/protected.toml"));
    let scratch = Fx::s(&fx.base.join("scratch/p.toml"));
    let mut c = Cases::default();
    c.deny(
        "dollar in pytest args",
        fx.bash(
            &wt,
            &format!("cd {w} && python3 -m pytest scripts/test_x.py -q -k $K"),
        ),
    );
    c.deny(
        "dollar in cp operand",
        fx.bash(&wt, &format!("cp {scratch} {target}$X")),
    );
    c.deny(
        "dollar after stash route",
        fx.bash(&wt, &format!("cd {w} && git stash clear && echo $HOME")),
    );
    c.deny(
        "rm -rf / in wt",
        fx.bash(&wt, &format!("cd {w} && rm -rf /")),
    );
    c.deny(
        "pytest then rm -rf /",
        fx.bash(
            &wt,
            &format!("cd {w} && python3 -m pytest scripts/test_x.py -q && rm -rf /"),
        ),
    );
    c.deny(
        "stash clear then rm -rf /",
        fx.bash(&wt, &format!("cd {w} && git stash clear && rm -rf /")),
    );
    c.finish();
}

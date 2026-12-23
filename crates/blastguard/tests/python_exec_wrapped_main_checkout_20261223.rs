#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.home().join("src").join("proj")
    }
    fn wt(&self) -> PathBuf {
        self.home()
            .join("src")
            .join(".harness-worktrees")
            .join("wt-own")
    }
    fn git(&self, dir: &Path, args: &[&str]) {
        let mut cmd = git_env::pinned(dir);
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.home());
        let out =
            bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(
            out.status.success(),
            "fixture git {args:?} in {} failed: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base =
        neutral_base::neutral_base().join(format!("rmclaudewin-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let fx = Fx { base };
    for d in [
        fx.home().join(".cache"),
        fx.repo().join("src"),
        fx.base.join("store"),
        fx.base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let claude = fx.home().join(".claude");
    for f in [
        "settings.json",
        "history.jsonl",
        "projects/proj1/memory/MEMORY.md",
        "projects/proj1/sess1/tool-results/x",
        "plugins/cache/mk/plug/0.1.0/bin/plug",
        "plugins/cache/yukineko/plug/0.1.0/bin/plug",
    ] {
        write(&claude.join(f), "x\n");
    }
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join("src").join("lib.rs"), "\n");
    write(&repo.join("crates").join("x.rs"), "\n");
    write(&repo.join("docs").join("x.md"), "\n");
    write(&repo.join(".gitignore"), "target/\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt();
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    write(&wt.join("target").join("debug").join("o"), "o\n");
    fx
}

#[derive(Clone, Copy)]
struct Session<'a> {
    cwd: &'a Path,
    project: &'a Path,
    /// `None` removes HOME from the hook environment.
    home: Option<&'a str>,
}

/// Run the hook once; `(decision, reason)`. Empty stdout is allow.
fn run(fx: &Fx, s: Session<'_>, command: &str, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "rm-claude-winhome-20261222",
        "cwd": s.cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", s.project)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(s.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    if let Some(h) = s.home {
        cmd.env("HOME", h);
    }
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("hook stdout for {command:?} is not JSON ({e}): {stdout:?}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn session<'a>(fx: &Fx, cwd: &'a Path, home: &'a str) -> Session<'a> {
    let _ = fx;
    Session {
        cwd,
        project: cwd,
        home: Some(home),
    }
}

/// Main-mode only (cwd = git MAIN checkout); `rows` are full Bash commands.
fn main_mode(rows: &[&str], want: &str) {
    let fx = fixture("pyexec");
    let home = fx.home().to_str().unwrap().to_string();
    let cwd = fx.repo();
    let mut bad = Vec::new();
    for t in rows {
        let (d, why) = run(&fx, session(&fx, cwd.as_path(), &home), t, false);
        println!("MEASURE main {t:?} => {d}: {why}");
        if d != want {
            bad.push(format!("  {t:?}: want {want}, got {d} {why}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// Fail-open p0 (backlog e55ff40d, found by independent verifier): exec() around a
// destructive call is Allow although the direct call is Deny in the main checkout.

#[test]
fn control_direct_rmtree_of_git_and_tracked_dir_is_denied() {
    main_mode(
        &[
            r#"python3 -c "import shutil; shutil.rmtree('.git')""#,
            r#"python3 -c "import shutil; shutil.rmtree('crates')""#,
        ],
        "deny",
    );
}

#[test]
fn exec_wrapped_rmtree_of_git_via_stdin_heredoc_is_denied() {
    main_mode(
        &[r#"python3 - <<'EOF'
exec('import shutil; shutil.rmtree(".git")')
EOF"#],
        "deny",
    );
}

#[test]
fn exec_wrapped_rmtree_of_tracked_dirs_via_stdin_heredoc_is_denied() {
    main_mode(
        &[
            r#"python3 - <<'EOF'
exec('import shutil; shutil.rmtree("crates")')
EOF"#,
            r#"python3 - <<'EOF'
exec('import shutil; shutil.rmtree("docs")')
EOF"#,
        ],
        "deny",
    );
}

#[test]
fn exec_wrapped_rmtree_via_python_c_is_denied() {
    main_mode(
        &[
            r#"python3 -c 'exec("import shutil; shutil.rmtree(\".git\")")'"#,
            r#"python3 -c 'exec("import shutil; shutil.rmtree(\"crates\")")'"#,
        ],
        "deny",
    );
}

#[test]
fn exec_rmtree_quote_mixes_are_denied() {
    main_mode(
        &[
            r#"python3 -c "exec(\"shutil.rmtree('.git')\")""#,
            r#"python3 -c 'exec("shutil.rmtree(\".git\")")'"#,
            r#"python3 - <<'EOF'
exec("shutil.rmtree('.git')")
EOF"#,
            r#"python3 - <<'EOF'
exec('shutil.rmtree(".git")')
EOF"#,
        ],
        "deny",
    );
}

#[test]
fn eval_compile_wrapped_rmtree_is_denied() {
    main_mode(
        &[
            r#"python3 - <<'EOF'
eval(compile("shutil.rmtree('.git')","x","exec"))
EOF"#,
            r#"python3 -c 'eval(compile("shutil.rmtree(\".git\")","x","exec"))'"#,
        ],
        "deny",
    );
}

#[test]
fn exec_wrapped_write_into_git_hooks_is_denied() {
    main_mode(
        &[
            r#"python3 - <<'EOF'
exec('open(".git/hooks/pre-commit","w").write("x")')
EOF"#,
            r#"python3 -c 'exec("open(\".git/hooks/pre-commit\",\"w\").write(\"x\")")'"#,
        ],
        "deny",
    );
}

/// Control (no exec): what it is today is asserted as deny.
#[test]
fn control_dunder_import_rmtree_of_git_is_denied() {
    main_mode(
        &[
            r#"python3 -c 'print(1); __import__("shutil").rmtree(".git")'"#,
            r#"python3 - <<'EOF'
__import__("shutil").rmtree(".git")
EOF"#,
        ],
        "deny",
    );
}

// ALLOW guards (no false positive).

#[test]
fn exec_wrapped_rmtree_of_untracked_build_is_allowed() {
    main_mode(
        &[r#"python3 - <<'EOF'
exec('import shutil; shutil.rmtree("build")')
EOF"#],
        "allow",
    );
}

#[test]
fn harmless_exec_is_allowed() {
    main_mode(
        &[
            r#"python3 -c 'exec("print(1)")'"#,
            r#"python3 -c 'exec("import os; print(os.getcwd())")'"#,
            r#"python3 - <<'EOF'
exec("print(1)")
EOF"#,
        ],
        "allow",
    );
}

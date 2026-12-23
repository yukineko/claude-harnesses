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

fn expand(fx: &Fx, t: &str) -> String {
    t.replace("{H}", fx.home().to_str().unwrap())
        .replace("{W}", fx.wt().to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

fn session<'a>(fx: &Fx, cwd: &'a Path, home: &'a str) -> Session<'a> {
    let _ = fx;
    Session {
        cwd,
        project: cwd,
        home: Some(home),
    }
}

/// Judge `t` in main and subagent mode from `cwd`, printing each decision.
fn judge(fx: &Fx, cwd_t: &str, t: &str) -> Vec<(bool, String, String)> {
    let home = fx.home().to_str().unwrap().to_string();
    let cwd = PathBuf::from(expand(fx, cwd_t));
    let cwd = cwd.as_path();
    let c = expand(fx, t);
    [false, true]
        .into_iter()
        .map(|sub| {
            let (d, why) = run(fx, session(fx, cwd, &home), &c, sub);
            println!("MEASURE sub={sub} {t:?} => {d}: {why}");
            (sub, d, why)
        })
        .collect()
}

fn assert_all(fx: &Fx, cwd: &str, rows: &[&str], want: &str) {
    let mut bad = Vec::new();
    for t in rows {
        for (sub, d, why) in judge(fx, cwd, t) {
            if d != want {
                bad.push(format!("  sub={sub} {t:?}: want {want}, got {d} {why}"));
            }
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

// Review R28-3. docs/specs/blastguard-policy.md line 104: "`os.system` / `subprocess` /
// `shutil.rmtree` / `exec` などの実際の呼び出しは従来どおり Deny。"
// cwd is the main checkout (fixture tracks src/lib.rs); each form deletes a tracked entry.

const DELETES: &[&str] = &[
    "python3 -c \"import shutil; shutil.rmtree('src')\"",
    "python3 -c \"import subprocess; subprocess.run(['rm','-rf','src'])\"",
    "python3 -c \"import os; os.system(' '.join(['rm','-rf','src']))\"",
];

#[test]
fn python_c_recursive_delete_of_top_level_main_checkout_entry_is_denied() {
    let fx = fixture("pyc28a");
    assert_all(&fx, "{P}", DELETES, "deny");
}

fn decisions(fx: &Fx, t: &str) -> Vec<(bool, String)> {
    judge(fx, "{P}", t)
        .into_iter()
        .map(|(sub, d, _)| (sub, d))
        .collect()
}

/// D python-os-remove-5c79a03a: policy (blastguard-policy.md §0, main_delete.rs) denies only a
/// recursive delete of a top-level entry. A single nested file removal is not denied in shell
/// (`rm src/lib.rs`), so `os.remove('src/lib.rs')` must have the same verdict (parity), in
/// main and subagent mode.
#[test]
fn python_os_remove_of_nested_file_has_rm_parity_in_main_checkout() {
    let fx = fixture("pyc28d");
    let py = decisions(&fx, "python3 -c \"import os; os.remove('src/lib.rs')\"");
    let rm = decisions(&fx, "rm src/lib.rs");
    assert_eq!(
        py, rm,
        "os.remove verdict must equal `rm src/lib.rs` verdict"
    );
    assert_eq!(py.len(), 2, "main and subagent both judged");
    assert_eq!(
        decisions(&fx, "rm -f src/lib.rs"),
        rm,
        "`rm -f` must match `rm`"
    );
    assert_eq!(
        decisions(&fx, "unlink src/lib.rs"),
        rm,
        "`unlink` must match `rm`"
    );
}

#[test]
fn python_c_print_stays_allowed_in_main_checkout() {
    let fx = fixture("pyc28b");
    assert_all(&fx, "{P}", &["python3 -c \"print(1)\""], "allow");
}

/// Observation only (no verdict asserted): controls for the report.
#[test]
fn measure_controls() {
    let fx = fixture("pyc28c");
    for t in [
        "python3 -c \"import shutil; shutil.rmtree('/tmp/zz')\"",
        "python3 -c \"import shutil; shutil.rmtree('target')\"",
    ] {
        let _ = judge(&fx, "{P}", t);
    }
}

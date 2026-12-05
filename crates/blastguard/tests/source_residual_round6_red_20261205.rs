#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED round 6 (2026-12-05): commands still classified as non-writing that
//! can write the sourced file. `git config -f/--file` writes the named file
//! directly; `git commit` runs project hooks; `rg --pre` runs a command per
//! searched file; yarn/pnpm/npx/tox/uv/bundle/gradle/mvn run project code.
//! Each followed by `.`/`source` must Deny. Plain git reads stay Allow.
//! DOES NOT PROVE: which rule fires (only the decision).

#[path = "support/bounded.rs"]
mod bounded;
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

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "source-residual6-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    std::fs::write(base.join("src").join("proj").join("env.sh"), "# env\n").unwrap();
    Fx { base }
}

fn run_as(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "source-residual6-20261205",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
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
    let d = h["permissionDecision"].as_str().unwrap_or("?").to_string();
    let r = h["permissionDecisionReason"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (d, r)
}

fn check(tag: &str, shapes: &[&str], want: &str) {
    let fx = fixture(tag);
    let cwd = fx.base.join("src").join("proj");
    let mut failures = Vec::new();
    for s in shapes {
        let (d, r) = run_as(&fx, &cwd, s);
        println!("SHAPE {s:?} => decision={d} reason={r:?}");
        if d != want {
            failures.push(format!("{s:?} => {d} (want {want})"));
        }
    }
    assert!(
        failures.is_empty(),
        "{tag}: decision != {want}: {failures:#?}"
    );
}

/// `git config -f/--file` writes the named file, which is then sourced.
#[test]
fn git_config_file_then_source_is_deny() {
    check(
        "gitcfg6",
        &[
            "git config -f ./env.sh a.b c; . ./env.sh",
            "git config --file ./env.sh a.b c; . ./env.sh",
            "git config --file=./env.sh a.b c; . ./env.sh",
            "git config --file x.sh a.b c; . ./x.sh",
        ],
        "deny",
    );
}

/// `git commit` runs project hooks (pre-commit, commit-msg, post-commit).
#[test]
fn git_commit_then_source_is_deny() {
    check(
        "gitcommit6",
        &[
            "git commit -m x; . ./env.sh",
            "git commit -q -F m.txt && . ./env.sh",
        ],
        "deny",
    );
}

/// Tools that run project code or a command per file, not in the table yet.
#[test]
fn code_running_tools_not_in_table_then_source_is_deny() {
    check(
        "coderun6",
        &[
            "rg --pre sh x .; . ./env.sh",
            "yarn test; . ./env.sh",
            "pnpm test; . ./env.sh",
            "npx jest; . ./env.sh",
            "tox; . ./env.sh",
            "uv run x; . ./env.sh",
            "py.test; . ./env.sh",
            "bundle exec rake; . ./env.sh",
            "gradle test; . ./env.sh",
            "mvn test; . ./env.sh",
        ],
        "deny",
    );
}

/// Plain git reads stay Allow.
#[test]
fn git_read_controls_stay_allow() {
    check(
        "fp6",
        &["git status; . ./env.sh", "git log --oneline -3; . ./env.sh"],
        "allow",
    );
}

/// `rg foo src` is not on the allowlist (rg can run `--pre`/`--hostname-bin`).
#[test]
fn rg_read_then_source_is_deny() {
    // re-anchored to deny: user ruling 2026-12-05 source allowlist
    check("fp6-rg", &["rg foo src; . ./env.sh"], "deny");
}

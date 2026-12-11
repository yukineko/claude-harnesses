#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! NOTE 2026-12-11: policy section 0 supersedes the Deny expectations below. Sourcing a file whose content is not on the line, and writing a file then running it when nothing written is harmful, are Allow; the tests that expected Deny for those shapes now expect Allow.
//! RED round 5 (2026-12-05): tools that run project code (pytest/conftest,
//! npm lifecycle scripts, cargo build scripts, go test, flake8/mypy/pylint
//! plugins) or take an output-file option can write any file, so a later
//! `.`/`source` of a file they could have written must Deny. Round 4 listed
//! them as reads-only / no-write subcommands, which let these through.
//! The non-writing controls (`ls > /tmp/x.txt`, the venv activate) stay Allow.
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
        "source-residual5-{tag}-{}",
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
        "session_id": "source-residual5-20261205",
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

/// Tools that run project code (conftest.py, npm scripts, build.rs, go test
/// binaries, linter plugins) can write the sourced file.
#[test]
fn code_running_tools_then_source_is_allow() {
    check(
        "coderun5",
        &[
            "pytest tests; . tests/env.sh",
            "npm ci && . ../env.sh",
            "npm test; . ./env.sh",
            "cargo test; . ./env.sh",
            "cargo check && . ./env.sh",
            "cargo clippy; . ./env.sh",
            "cargo bench; . ./env.sh",
            "go test ./...; . ./env.sh",
            "go vet ./...; . ./env.sh",
            "flake8 src; . ./env.sh",
            "mypy src; . ./env.sh",
            "pylint src; . ./env.sh",
        ],
        "allow",
    );
}

/// Output-file options of those tools write a named file that is then sourced.
#[test]
fn output_file_options_then_source_is_allow() {
    check(
        "outopt5",
        &[
            "flake8 --output-file=out.sh src; . ./out.sh",
            "flake8 --output-file out.sh src; . ./out.sh",
            "go test -c -o out.sh ./x; . ./out.sh",
            "pytest --junitxml=out.sh tests; . ./out.sh",
            "pytest --basetemp=d tests; . d/env.sh",
            "cargo check --target-dir d; . d/env.sh",
            "mypy --junit-xml out.sh src; . ./out.sh",
        ],
        "allow",
    );
}

/// Controls that do not write the sourced file stay Allow.
#[test]
fn round5_fp_controls_stay_allow() {
    check(
        "fp5",
        &[
            "ls > /tmp/x.txt; . ./env.sh",
            // driver 暫定裁定 2026-12-05、要ユーザー確認
            "python3 -m venv .venv && . .venv/bin/activate",
            "git status; . ./env.sh",
        ],
        "allow",
    );
}

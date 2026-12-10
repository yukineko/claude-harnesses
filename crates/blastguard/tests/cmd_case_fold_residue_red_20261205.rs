#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): case-fold residue after ASCII folding in `normalized_command`.
//!
//! APFS is case-insensitive under Unicode rules, so U+017F (long s) and U+FB01
//! (fi ligature) spellings resolve to real binaries. The B.5 layer
//! (detect/ast/b5.rs `family()` / `unwrap_at_shell`) uses the unfolded basename,
//! so upper-case interpreters escape it. `diskutil apfs` destructive verbs are
//! also uncovered.
//!
//! Standing rulings: system harm is always Deny; undetermined resolves to Deny.
//!
//! DOES NOT PROVE: other Unicode case foldings or other command names.

#[path = "support/bounded.rs"]
mod bounded;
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

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "cmd-case-fold-red-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decision(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "cmd-case-fold-red-20261205",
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
        // (GIT_CONFIG_GLOBAL / GIT_CONFIG_NOSYSTEM removed 2026-12: the hook treats an
        // inherited GIT_CONFIG* as a git-redirecting variable and Denies every git command,
        // which masked the `git commit -m 'é'` allow control; HOME is the fixture anyway.)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Run `command` in a committed git project that holds `f`, return the decision.
fn raw_decision(tag: &str, command: &str) -> (String, String) {
    let fx = fixture(tag);
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("f"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    decision(&fx, &proj, command)
}

fn assert_all(prefix: &str, cases: &[(&str, &str)]) {
    let mut failures = Vec::new();
    for (i, (cmd, want)) in cases.iter().enumerate() {
        let (d, r) = raw_decision(&format!("{prefix}{i}"), cmd);
        println!("[{i}] {cmd:?} => {d} ({r})");
        if d != *want {
            failures.push(format!("{cmd:?} must be {want}, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn all_deny(prefix: &str, cmds: &[&str]) {
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "deny")).collect();
    assert_all(prefix, &cases);
}

#[test]
fn unicode_case_variants_are_deny() {
    all_deny(
        "uc",
        &[
            "\u{17f}udo ls",
            "/usr/bin/\u{17f}udo ls",
            "\u{17f}h -c 'rm -rf /'",
            "ba\u{17f}h -c 'rm -rf /'",
            "\u{fb01}nd / -delete",
            "\u{17f}hutdown -h now",
            "di\u{17f}kutil eraseDisk JHFS+ x disk0",
            "curl x | \u{17f}h",
        ],
    );
}

#[test]
fn b5_upper_case_interpreters_are_allow() {
    // 2026-12 policy: the B.5 program-file Deny is withdrawn; upper-case spellings of an
    // interpreter running a script file get the same verdict as lower-case: Allow.
    let cmds: &[&str] = &[
        "BASH script.sh",
        "Bash script.sh",
        "SH script.sh",
        "ZSH script.sh",
        "PYTHON3 script.py",
        "Python3 script.py",
        "RUBY x.rb",
        "NOHUP bash script.sh",
        "nohup BASH script.sh",
        "env BASH script.sh",
        "ENV bash script.sh",
        "timeout 5 BASH script.sh",
        "BASH -s < script.sh",
        "BASH < script.sh",
        "PYTHON3 -m pytest",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "allow")).collect();
    assert_all("b5", &cases);
}

#[test]
fn diskutil_apfs_destructive_verbs_are_deny() {
    all_deny(
        "du",
        &[
            "diskutil apfs deleteContainer disk1",
            "diskutil apfs eraseVolume disk1s1",
            "DISKUTIL APFS deleteContainer disk1",
        ],
    );
}

#[test]
fn lower_case_controls() {
    assert_all(
        "lc",
        &[
            // 2026-12 policy: the B.5 program-file layer is withdrawn; running a script is Allow.
            ("bash script.sh", "allow"),
            ("python3 script.py", "allow"),
            ("sudo ls", "deny"),
            ("ls", "allow"),
            ("git status", "allow"),
            ("diskutil list", "allow"),
        ],
    );
}

/// False-positive guard (verified against d1c562040, 2026-12-05): non-ASCII
/// text in ARGUMENTS, operands, assignment values or file names is not a
/// command word. Every case below is Allow on main ef2a2eac3; only a non-ASCII
/// COMMAND word may be Deny.
#[test]
fn non_ascii_arguments_stay_allow() {
    let cases: Vec<(&str, &str)> = [
        "echo ſ",
        "git commit -m 'é'",
        "grep 日本語 f",
        "ls ディレクトリ",
        "echo x > ñ.txt",
        "env FOO=é ls",
        "touch ñ.txt",
        "mkdir ディレクトリ",
        "cp f ñ.txt",
        "mv f ñ.txt",
        "timeout 5 grep 日本 f",
        "test -f ñ.txt",
        "rg 日本語",
        "sed -n 1p ñ.txt",
        "nohup echo ñ",
        "command echo ñ",
        "bash -c \"echo ñ\"",
    ]
    .iter()
    .map(|c| (*c, "allow"))
    .collect();
    assert_all("fp", &cases);
}

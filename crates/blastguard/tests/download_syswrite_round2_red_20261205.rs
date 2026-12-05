#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED round 2 (2026-12-05): write-target options and writers missed by
//! 10169880d (which covered only curl -o/--output, wget -O/--output-document
//! and tar extract -C/--directory). Observed Allow by a main-session probe at
//! 10169880d. Standing user ruling: system harm is always Deny through any
//! writer.
//!
//! Proves: the listed spellings (other curl/wget file-writing options, tar
//! archive creation and absolute-member extraction, bsdtar/gtar, unzip -d,
//! cpio -D, rsync/scp/ditto destinations, openssl -out) are Deny, and the
//! benign controls stay Allow.
//!
//! DOES NOT PROVE: curl -K/--config files (their output options are not on
//! the command line), aria2c/fetch, sqlite3, the whole option grammar of each
//! tool.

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
        "download-syswrite-red-{tag}-{}",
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
        "session_id": "download-syswrite-red-20261205",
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
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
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

#[test]
fn other_download_write_options_are_deny() {
    let cmds = [
        "curl --output-dir /etc -O x",
        "curl --output-dir=/etc -O x",
        "curl -O --output-dir /usr/local/bin x",
        "curl -o /etc/hosts\\ x",
        "curl -D /etc/hosts x",
        "curl --dump-header /etc/hosts x",
        "curl -c /etc/hosts x",
        "curl --cookie-jar /etc/hosts x",
        "curl --trace /etc/hosts x",
        "curl --trace-ascii /etc/hosts x",
        "curl --stderr /etc/hosts x",
        "curl --libcurl /etc/hosts x",
        "curl --etag-save /etc/hosts x",
        "curl --hsts /etc/hosts x",
        "curl --alt-svc /etc/hosts x",
        "wget -P /etc x",
        "wget --directory-prefix=/etc x",
        "wget -o /etc/hosts x",
        "wget -a /etc/hosts x",
        "wget --output-file=/etc/hosts x",
        "wget -i list -P /usr/local/bin",
        "wget -x -P /etc x",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "deny")).collect();
    assert_all("d", &cases);
}

#[test]
fn archive_and_copy_writers_into_system_dirs_are_deny() {
    let cmds = [
        "bsdtar xf x.tar -C /",
        "gtar xf x.tar -C /",
        "tar -cf /etc/x.tar .",
        "tar cf /etc/hosts .",
        "tar -czf /etc/hosts .",
        "tar --create --file=/etc/hosts .",
        "tar xf x.tar -P",
        "tar xf x.tar --absolute-names",
        "unzip x.zip -d /etc",
        "unzip -o x.zip -d /usr/local/bin",
        "cpio -idm -D /etc < x",
        "rsync x /etc/hosts",
        "scp host:x /etc/hosts",
        "ditto x /etc/hosts",
        "openssl enc -out /etc/hosts",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "deny")).collect();
    assert_all("t", &cases);
}

#[test]
fn round2_controls_stay_allow() {
    let cmds = [
        "curl -o ./out.txt https://example.com",
        "curl -s https://example.com",
        "curl -O https://example.com/a.tgz",
        "curl --output-dir ./dl -O https://example.com/a",
        "curl -D ./h.txt https://example.com",
        "wget -O out.txt https://example.com",
        "wget -P ./dl https://example.com/a",
        "tar xf x.tar -C ./out",
        "tar tf x.tar",
        "tar xf x.tar",
        "tar cf ./x.tar .",
        "unzip x.zip -d ./out",
        "rsync -a src/ ./dst/",
        "curl https://example.com | tar xz",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "allow")).collect();
    assert_all("c", &cases);
}

/// Round 3 (main-session probe of f42147f52): a quoted system path holding a
/// space, quote or backslash is not read as a literal path on the cp/mv
/// route (`protected_call` / `system_path_block`), so it falls through to
/// Allow. f42147f52 fixed the same defect only for `judge()`.
#[test]
fn quoted_system_paths_on_copy_route_are_deny() {
    let cmds = [
        "cp f '/etc/new file'",
        "mv f \"/etc/a b\"",
        "cp f /etc/new\\ file",
        "install f '/usr/local/bin/a b'",
        "ln -s f '/etc/a b'",
        "cp -r d '/Library/LaunchDaemons/a b'",
    ];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "deny")).collect();
    assert_all("q", &cases);
}

#[test]
fn quoted_local_paths_stay_allow() {
    let cmds = ["cp f './new file'", "mv f \"a b\"", "cp f new\\ file"];
    let cases: Vec<(&str, &str)> = cmds.iter().map(|c| (*c, "allow")).collect();
    assert_all("ql", &cases);
}

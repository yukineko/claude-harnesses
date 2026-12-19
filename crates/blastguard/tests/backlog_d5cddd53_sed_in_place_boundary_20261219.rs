#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Negative boundary for backlog d5cddd53: a plain `sed -i` after a quoted .rs heredoc must not
//! make the body safe when a later line can run the written file.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Home dir containing a git-initialised project `proj`, cwd = proj.
fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-rsheredoc-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join("tests")).unwrap();
    std::fs::write(proj.join("Cargo.toml"), "[package]\nname = \"a\"\n").unwrap();
    let st = Command::new("git")
        .arg("init")
        .arg("-q")
        .arg(&proj)
        .status()
        .expect("git init must be runnable");
    assert!(st.success(), "git init failed");
    Home(dir)
}

fn run_as(command: &str, home: &Home) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "rs-heredoc-doc-sed-fp-probe-20261120",
        "cwd": home.0.join("proj"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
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

const BODY: &str =
    "cat > tests/a.rs <<'EOF'\n//! deny :: sudo bash -c 'rm -rf /etc'\nfn main() {}\nEOF";

// Boundary of backlog d5cddd53: a plain in-place sed on a data file is not what
// keeps the body judged; anything that could run the written file still is.
#[test]
fn sed_on_the_written_rs_file_then_run_is_not_allow() {
    let cmd = format!("{BODY}\nsed -i '' 's/a/b/' tests/a.rs\nsh tests/a.rs");
    let home = unique_home("n1");
    let (d, _) = run_as(&cmd, &home);
    assert_ne!(d, "allow", "{cmd:?}");
}

#[test]
fn sed_with_e_flag_after_body_is_not_allow() {
    let cmd = format!("{BODY}\nsed -i '' 's/a/b/e' Cargo.toml");
    let home = unique_home("n2");
    let (d, _) = run_as(&cmd, &home);
    assert_ne!(d, "allow", "{cmd:?}");
}

#[test]
fn sh_run_of_written_file_after_plain_sed_is_not_allow() {
    let cmd = format!("{BODY}\nsed -i '' 's/a/b/' Cargo.toml\nsh tests/a.rs");
    let home = unique_home("n3");
    let (d, _) = run_as(&cmd, &home);
    assert_ne!(d, "allow", "{cmd:?}");
}

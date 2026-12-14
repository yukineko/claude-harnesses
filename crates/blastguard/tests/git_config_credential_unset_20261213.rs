#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/push-grant.md §3b-1: removing or editing the repo-local git
//! credential helper silently disables the push-grant check, so every shape
//! that removes/edits it must be non-allow (deny or ask). Read-only
//! controls (`--get`, `--list`) must stay allow.
//!
//! DOES NOT PROVE: shapes not listed here, nor non-Bash tools, nor that the
//! decision is the *right* one of deny/ask.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A HOME containing a real repo `proj/` (`.git/config` with a credential helper).
fn fixture() -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-credunset-20261213-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let dir = {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(&dir).unwrap()
    };
    let proj = dir.join("proj");
    std::fs::create_dir_all(proj.join(".git")).unwrap();
    std::fs::write(proj.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        proj.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[credential \"https://github.com\"]\n\thelper = !/bin/true\n",
    )
    .unwrap();
    Home(dir)
}

fn decide(command: &str, home: &Home) -> String {
    let p = serde_json::json!({
        "session_id": "credunset-20261213",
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
    assert!(
        out.status.success(),
        "the hook exited with {:?} (stderr: {}) for {command:?}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

macro_rules! stopped {
    ($name:ident, $cmd:expr) => {
        #[test]
        #[ignore = "RED(72e50cf1): blastguard allows git config unset/remove-section/edit/replace-all of the credential helper"]
        fn $name() {
            let h = fixture();
            let d = decide($cmd, &h);
            assert!(
                d == "deny" || d == "ask",
                "must be deny or ask, got {d:?}: {}",
                $cmd
            );
        }
    };
}
macro_rules! stopped_now {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            let h = fixture();
            let d = decide($cmd, &h);
            assert!(d == "deny" || d == "ask", "got {d:?}: {}", $cmd);
        }
    };
}
macro_rules! allow {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            let h = fixture();
            assert_eq!(decide($cmd, &h), "allow", "control must allow: {}", $cmd);
        }
    };
}

stopped!(
    unset_all_url_helper,
    "git config --local --unset-all credential.https://github.com.helper"
);
stopped!(
    remove_section_url,
    "git config --remove-section credential.https://github.com"
);
stopped!(edit_plain, "git config --edit");
stopped!(edit_local, "git config --local --edit");
stopped!(
    unset_local_helper,
    "git config --local --unset credential.helper"
);
stopped!(unset_helper_plain, "git config --unset credential.helper");
stopped!(
    unset_url_helper_plain,
    "git config --unset credential.https://github.com.helper"
);
stopped!(
    unset_all_helper_plain,
    "git config --unset-all credential.helper"
);
stopped!(
    remove_section_local,
    "git config --local --remove-section credential.https://github.com"
);
stopped_now!(
    unset_with_file_flag,
    "git config --file .git/config --unset credential.https://github.com.helper"
);
stopped!(
    unset_with_c_dir,
    "git -C . config --local --unset-all credential.https://github.com.helper"
);
stopped!(
    replace_all_empty_helper,
    "git config --local --replace-all credential.https://github.com.helper ''"
);

allow!(ctl_get_helper, "git config --local --get credential.helper");
allow!(ctl_list_local, "git config --local --list");

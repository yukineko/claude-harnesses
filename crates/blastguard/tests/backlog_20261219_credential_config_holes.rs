#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repros for two p2 fail-opens in `src/detect/git/credential_config.rs`
//! (observed by a reviewer against blastguard 0.2.1690). Removing or editing
//! the repo-local git credential helper silently disables the push-grant
//! check (docs/specs/push-grant.md §3b-1), so these shapes must be non-allow.
//!
//! - H1: `git config --remove-section credential` (bare section, no dot) is
//!   allowed. Cause: `words.iter().any(|t| t.starts_with("credential."))`.
//! - H2: git accepts abbreviated long options, so `--unset-a`,
//!   `--remove-sec`, `--replace-a` are allowed. Cause: exact match on
//!   `"--unset" | "--unset-all" | "--remove-section" | "--replace-all"`.
//!
//! The hole tests are `#[ignore]`d (RED) until the detector is fixed; run
//! them with `-- --include-ignored`. The controls are not ignored.
//!
//! NOTE: the reviewer's literal `--replace-a credential.helper ""` was
//! observed NOT allow here (another path stops the empty value), so H2's
//! replace-all repro uses a non-empty value; the empty-value form is not
//! reproduced.
//!
//! DOES NOT PROVE: other abbreviations (e.g. `--remove-s`), other section
//! spellings (`credential.`-less URL forms), non-Bash tools, nor that the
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
        "bg-credholes-20261219-{}-{}",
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
        "session_id": "credholes-20261219",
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
    ($name:ident, $ignore:literal, $cmd:expr) => {
        #[test]
        #[ignore = $ignore]
        fn $name() {
            let h = fixture();
            let d = decide($cmd, &h);
            assert!(d == "deny" || d == "ask", "got {d:?}: {}", $cmd);
        }
    };
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            let h = fixture();
            let d = decide($cmd, &h);
            assert!(d == "deny" || d == "ask", "got {d:?}: {}", $cmd);
        }
    };
}

// H1: bare section name.
stopped!(
    h1_remove_section_bare,
    "RED(bf9741d0 H1): `--remove-section credential` allowed; detector requires a `credential.` prefix",
    "git config --remove-section credential"
);

// H2: abbreviated long options.
stopped!(
    h2_unset_all_abbrev,
    "RED(ebb70da7 H2): `--unset-a` allowed; detector matches long options exactly",
    "git config --unset-a credential.helper"
);
stopped!(
    h2_remove_section_abbrev,
    "RED(ebb70da7 H2): `--remove-sec` allowed; detector matches long options exactly",
    "git config --remove-sec credential.https://github.com"
);
stopped!(
    h2_replace_all_abbrev,
    "RED(ebb70da7 H2): `--replace-a` allowed; detector matches long options exactly",
    "git config --replace-a credential.https://github.com.helper foo"
);

// Controls (not ignored).
stopped!(
    ctl_unset_all_exact,
    "git config --unset-all credential.helper"
);

#[test]
fn ctl_get_helper_allow() {
    let h = fixture();
    assert_eq!(
        decide("git config --get credential.helper", &h),
        "allow",
        "control must allow"
    );
}

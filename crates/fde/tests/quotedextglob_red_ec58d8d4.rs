// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog ec58d8d4: `!(` inside a single-quoted argument is literal text to
//! the shell, not an extglob opener. With an unratified target registered, a
//! read-only command that uses `cd` and only quotes `eprintln!()` must not be
//! denied by `fde gate`.
//!
//! Written by a test author independent of the implementer (CLAUDE.md 2(a)).

mod common;

use std::fs;
use std::path::PathBuf;

use common::{code, init_repo_at, pretooluse_payload, run_fde, show, stdout, TempPlace};
use serde_json::{json, Value};

struct Fx {
    _parent: TempPlace,
    w: PathBuf,
    state: TempPlace,
    spec_dir: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let parent = TempPlace::new("fde-qeg-parent-");
        let root = init_repo_at(&parent.path.join("proj"));
        let w = parent.path.join("w");
        fs::create_dir_all(w.join("sub")).expect("create w/sub");
        // A link into the target inside the cwd subtree, so that a cwd glob /
        // extglob cannot be shown to stay clear of it.
        std::os::unix::fs::symlink("../proj", w.join("lnk")).expect("symlink");
        let state = TempPlace::new("fde-qeg-state-");
        let spec_dir = TempPlace::new("fde-qeg-spec-");
        let spec = common::write_spec(&spec_dir.path, "spec.toml", "qeg", &[("R1", "one")]);
        let out = run_fde(
            &root,
            &state.path,
            &["begin", "--spec", spec.to_str().expect("utf-8")],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        Fx {
            _parent: parent,
            w,
            state,
            spec_dir,
        }
    }

    /// `(allowed, transcript of the gate run)` for a Bash command run in `w`.
    fn gate(&self, cmd: &str) -> (bool, String) {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let payload = pretooluse_payload(
            &self.w,
            "Bash",
            json!({"command": cmd, "description": "qeg fixture"}),
        );
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.spec_dir.path)
            .arg("gate")
            .env("FDE_STATE_DIR", &self.state.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().expect("spawn fde gate");
        child
            .stdin
            .take()
            .expect("gate stdin")
            .write_all(payload.as_bytes())
            .expect("write payload");
        let out = child.wait_with_output().expect("wait fde gate");
        let v: Value = serde_json::from_str(stdout(&out).trim()).unwrap_or(Value::Null);
        let decision = v["hookSpecificOutput"]["permissionDecision"].as_str();
        let allowed = code(&out) == Some(0) && !matches!(decision, Some("deny" | "ask"));
        (allowed, show(&out))
    }
}

/// Control: the same `cd` command without `!(` is allowed, and a real extglob
/// after `shopt -s extglob` is not.
#[test]
fn guard_plain_cd_is_allowed_and_real_extglob_is_not() {
    let f = Fx::new();
    let (allowed, log) = f.gate("cd sub && echo 'eprintln x'");
    assert!(allowed, "plain command must be allowed: {log}");
    let (allowed, log) = f.gate("shopt -s extglob; cat !(zzz)");
    assert!(!allowed, "real extglob must not be allowed: {log}");
}

#[test]
#[ignore = "backlog RED: ec58d8d4 quoted `!(` with cd is denied as an extglob opener"]
fn quoted_bang_paren_with_cd_is_allowed() {
    let f = Fx::new();
    let (allowed, log) = f.gate("cd sub && echo 'eprintln!(x)'");
    assert!(allowed, "quoted `!(` is not an extglob: {log}");
}

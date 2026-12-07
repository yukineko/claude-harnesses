#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro, second review round (0a2a8128, 2026-12-07, against 8db33c0c4).
//! `readonly::guarded_read_only` finds a git subcommand by skipping every
//! word that starts with `-`, but several global options take their value as
//! the NEXT word (`--namespace <path>`, `--work-tree <path>`, ...). The value
//! is then mistaken for the subcommand, so a WRITING git command is judged
//! read-only and its directory is not a written candidate (fail-open).
//!
//! Observed in real git (a scratch repo): `git --namespace log add f` stages
//! `f`, and `git --namespace status commit -m x` creates a commit.
//!
//! Observed through `attribution::session_written_paths(..).bash`. The control
//! (`git -C . log`, really read-only) must stay green.

use harness_core::attribution::session_written_paths;
use harness_core::verdict::Determination;
use std::path::{Path, PathBuf};

struct Fx {
    _tmp: tempfile::TempDir,
    cwd: PathBuf,
    a: PathBuf,
}

fn fixture() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let cwd = base.join("cwd");
    let a = base.join("a");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&a).unwrap();
    Fx { _tmp: tmp, cwd, a }
}

fn observe(f: &Fx, name: &str, command: &str) -> Vec<PathBuf> {
    let user = serde_json::json!({"type":"user","message":{"role":"user","content":"go"}});
    let call = serde_json::json!({
        "type": "assistant",
        "cwd": f.cwd.to_string_lossy(),
        "isSidechain": false,
        "message": {"role": "assistant", "content": [{
            "type": "tool_use", "id": "toolu_0", "name": "Bash",
            "input": {"command": command}
        }]}
    });
    let path = f.cwd.join(format!("{name}.jsonl"));
    std::fs::write(&path, format!("{user}\n{call}\n")).unwrap();
    match session_written_paths(&path.to_string_lossy()) {
        Determination::Known(w) => w.bash.into_iter().collect(),
        Determination::Undetermined(why) => panic!("Undetermined: {}", why.as_str()),
    }
}

fn under(paths: &[PathBuf], dir: &Path) -> bool {
    paths.iter().any(|p| p.starts_with(dir))
}

#[test]
#[ignore = "RED: git global option value mistaken for subcommand drops write (0a2a8128 review r2)"]
fn git_namespace_value_is_not_the_subcommand_add() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do git --namespace log add f; done");
    let bash = observe(&f, "ns-add", &cmd);
    assert!(under(&bash, &f.a), "`git --namespace log add` dropped: {bash:?}");
}

#[test]
#[ignore = "RED: git global option value mistaken for subcommand drops write (0a2a8128 review r2)"]
fn git_namespace_value_is_not_the_subcommand_commit() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do git --namespace status commit -m x; done");
    let bash = observe(&f, "ns-commit", &cmd);
    assert!(
        under(&bash, &f.a),
        "`git --namespace status commit` dropped: {bash:?}"
    );
}

/// Control: a genuinely read-only git call stays excluded.
#[test]
fn git_dash_c_dir_log_is_read_only() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do git -C . log; done");
    let bash = observe(&f, "ctl", &cmd);
    assert!(!under(&bash, &f.a), "read-only git attributed: {bash:?}");
}

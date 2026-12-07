#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (0a2a8128 adversarial review, 2026-12-07). A FENCED Bash command
//! now leaves out statements `read_only_stage` calls read-only. Two writing
//! forms slip through that exclusion, so the directory they write into is not
//! a written candidate (fail-open):
//! - `echo x >& out` / `echo x >&out`: bash sends stdout+stderr to the FILE
//!   `out` (observed: the file is created), but the parser only treats `>&`
//!   as an fd duplication, so the statement stays "read-only";
//! - `tree -o out .`: `tree` is on the read-only allow-list without looking
//!   at `-o FILE`.
//!
//! Observed through `attribution::session_written_paths(..).bash`. The control
//! test (`>&2` really is not a write) must stay green.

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
#[ignore = "RED: fenced read-only exclusion drops >&word / tree -o writes (0a2a8128 review)"]
fn redirect_ampersand_word_with_space_is_a_write() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do echo x >& out; done");
    let bash = observe(&f, "amp-space", &cmd);
    assert!(under(&bash, &f.a), "`>& out` write dropped: {bash:?}");
}

#[test]
#[ignore = "RED: fenced read-only exclusion drops >&word / tree -o writes (0a2a8128 review)"]
fn redirect_ampersand_word_glued_is_a_write() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do echo x >&out; done");
    let bash = observe(&f, "amp-glued", &cmd);
    assert!(under(&bash, &f.a), "`>&out` write dropped: {bash:?}");
}

#[test]
#[ignore = "RED: fenced read-only exclusion drops >&word / tree -o writes (0a2a8128 review)"]
fn tree_output_option_is_a_write() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do tree -o out .; done");
    let bash = observe(&f, "tree-o", &cmd);
    assert!(under(&bash, &f.a), "`tree -o out` write dropped: {bash:?}");
}

/// Control: `>&2` duplicates an fd, writes no file, so A stays out.
#[test]
fn redirect_to_fd_two_is_not_a_write() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do echo x >&2; done");
    let bash = observe(&f, "amp-fd", &cmd);
    assert!(!under(&bash, &f.a), "`>&2` attributed: {bash:?}");
}

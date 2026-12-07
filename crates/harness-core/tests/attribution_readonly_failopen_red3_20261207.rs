#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro, third review round (2026-12-07). `read_only_stage` judges
//! a stage read-only by program basename / flag whitelist, which fails open:
//!  (a) `./cat`, `../bin/git status`, `bin/jq .` match the allow-list by
//!      basename, but a path-qualified program is a repo-local script that can
//!      do anything. A program name with a path separator is not read-only.
//!  (b) `tree -R` re-runs in each directory with `-o 00Tree.html` (per man
//!      tree), so it writes files.
//!  (c) `less '+!touch X' f`: a `+cmd` argument (and anything with `!`) runs a
//!      shell command.
//! Each is `cd A; while true; do CMD; done`; A must be a written candidate.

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

fn check(name: &str, inner: &str) {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("cd {a}; while true; do {inner}; done");
    let bash = observe(&f, name, &cmd);
    assert!(
        under(&bash, &f.a),
        "`{inner}` judged read-only, A dropped: {bash:?}"
    );
}

#[test]
#[ignore = "RED(312760be: path-qualified program matched by basename as read-only)"]
fn path_qualified_program_is_not_read_only() {
    check("dotslash-cat", "./cat");
    check("dotdot-git", "../bin/git status");
    check("bin-jq", "bin/jq .");
}

#[test]
#[ignore = "RED(312760be: tree -R re-runs with -o and writes 00Tree.html)"]
fn tree_recursive_is_not_read_only() {
    check("tree-R", "tree -R -L 1 -H .");
}

#[test]
#[ignore = "RED(312760be: less +cmd / ! runs a shell command)"]
fn less_plus_bang_command_is_not_read_only() {
    check("less-bang", "less '+!touch X' f");
}

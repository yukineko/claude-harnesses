#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 0a2a8128 review follow-up: allow-listed programs with a write/exec option,
//! and `>&word` redirects, must stay attributed inside a fenced command.
//! Implementer-written; an independent reviewer should extend the list.

use harness_core::attribution::session_written_paths;
use harness_core::verdict::Determination;
use std::path::PathBuf;

fn run(command_tail: &str) -> (bool, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let a = base.join("a");
    std::fs::create_dir_all(&a).unwrap();
    let cmd = format!("cd {}; while true; do {command_tail}; done", a.display());
    let user = serde_json::json!({"type":"user","message":{"role":"user","content":"go"}});
    let call = serde_json::json!({
        "type": "assistant", "cwd": base.to_string_lossy(), "isSidechain": false,
        "message": {"role": "assistant", "content": [{
            "type": "tool_use", "id": "t0", "name": "Bash", "input": {"command": cmd}
        }]}
    });
    let p = base.join("t.jsonl");
    std::fs::write(&p, format!("{user}\n{call}\n")).unwrap();
    let bash: Vec<PathBuf> = match session_written_paths(&p.to_string_lossy()) {
        Determination::Known(w) => w.bash.into_iter().collect(),
        Determination::Undetermined(w) => panic!("Undetermined: {}", w.as_str()),
    };
    (bash.iter().any(|x| x.starts_with(&a)), tmp)
}

#[test]
fn write_or_exec_options_stay_attributed() {
    for tail in [
        "less -o out f",
        "less -ao out f",
        "less --log-file=out f",
        "file -C -m out",
        "file --compile",
        "git -c core.pager=x log",
        "git grep -O x y",
        "git grep --open-files-in-pager=x y",
        "git log --outp=out",
        "rg --pre x y",
        "tree -ao out",
        "echo x >&2foo",
        "echo x >& 2foo",
    ] {
        let (attributed, _t) = run(tail);
        assert!(attributed, "`{tail}` dropped from the written candidates");
    }
}

#[test]
fn plain_read_only_forms_are_not_attributed() {
    for tail in [
        "less f",
        "file f",
        "git log --oneline",
        "git grep x y",
        "tree .",
        "echo x >&2",
        "echo x >& 2",
        "echo x 2>&1",
    ] {
        let (attributed, _t) = run(tail);
        assert!(!attributed, "`{tail}` attributed although read-only");
    }
}

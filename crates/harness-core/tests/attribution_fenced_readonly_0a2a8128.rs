#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 0a2a8128: a FENCED Bash command (a `cd` inside a non-flat command, e.g. one
//! holding a `for` loop) used to keep every path it names as a written
//! candidate. Provably read-only statements are now left out, but only when
//! the command can be followed. These tests pin both sides through
//! `attribution::session_written_paths(..).bash`:
//! - read-only statements (and a `cd` no kept statement follows) are not
//!   attributed;
//! - a writing statement after a `cd`, a `cd` inside an open loop, an
//!   unbalanced loop and a function all stay attributed (restrictive side).
//!
//! Written by the implementer of the fix, so the restrictive cases are the
//! ones an independent reviewer should attack first.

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
    std::fs::write(a.join("f"), "x").unwrap();
    std::fs::write(base.join("base.txt"), "x").unwrap();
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
        Determination::Undetermined(why) => {
            panic!("Undetermined: {}", why.as_str())
        }
    }
}

fn under(paths: &[PathBuf], dir: &Path) -> bool {
    paths.iter().any(|p| p.starts_with(dir))
}

#[test]
fn read_only_loop_then_read_only_cd_statement_is_not_attributed() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("for i in 1 2; do echo hi; done; cd {a} && git status --short");
    let bash = observe(&f, "ro-loop", &cmd);
    assert!(
        !under(&bash, &f.a),
        "read-only command attributed: {bash:?}"
    );
}

#[test]
fn writing_statement_after_cd_in_a_loop_command_is_attributed() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("for i in 1; do echo hi; done; cd {a} && touch f");
    let bash = observe(&f, "w-after-cd", &cmd);
    assert!(under(&bash, &f.a), "write after cd lost: {bash:?}");
}

#[test]
fn cd_at_the_end_of_an_open_loop_is_kept_for_earlier_writes() {
    let f = fixture();
    let a = f.a.display();
    // `touch f` runs in {a} on the second iteration.
    let cmd = format!("for i in 1 2; do touch f; cd {a}; done");
    let bash = observe(&f, "cd-in-loop", &cmd);
    assert!(under(&bash, &f.a), "cd inside the loop dropped: {bash:?}");
}

#[test]
fn unbalanced_loop_keeps_the_whole_command() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("for i in 1 2; do touch f; cd {a}");
    let bash = observe(&f, "unbalanced", &cmd);
    assert!(
        under(&bash, &f.a),
        "unbalanced loop not kept whole: {bash:?}"
    );
}

#[test]
fn function_command_keeps_the_whole_command() {
    let f = fixture();
    let a = f.a.display();
    let cmd = format!("g() {{ cd {a}; }}; for i in 1; do touch f; g; done");
    let bash = observe(&f, "func", &cmd);
    assert!(
        under(&bash, &f.a),
        "function command not kept whole: {bash:?}"
    );
}

#[test]
fn quoted_done_does_not_close_the_loop() {
    let f = fixture();
    let a = f.a.display();
    // `"done"` is an ordinary word, so the loop is still open at `cd`.
    let cmd = format!("for i in 1 2; do touch f; \"done\"; cd {a}; done");
    let bash = observe(&f, "quoted-done", &cmd);
    assert!(under(&bash, &f.a), "quoted done closed the loop: {bash:?}");
}

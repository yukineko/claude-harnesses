#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Attribution must follow `cd ~/repo` (tilde expansion, user ruling
//! 2026-12-01). Mutates the process-wide HOME env var, so everything lives in
//! ONE #[test].

use harness_core::attribution::has_unattributable_write_in;
use harness_core::verdict::Determination;
use std::path::Path;

fn transcript(dir: &Path, name: &str, command: &str, cwd: &Path) -> String {
    let user = serde_json::json!({
        "type": "user", "message": {"role": "user", "content": "go"}
    });
    let bash = serde_json::json!({
        "parentUuid": "p", "isSidechain": false, "cwd": cwd.to_string_lossy(),
        "message": {"model": "claude-opus-5", "id": "m-1", "type": "message",
            "role": "assistant",
            "content": [{"type": "tool_use", "id": "t-1", "name": "Bash",
                "input": {"command": command}}]}
    });
    let p = dir.join(name);
    std::fs::write(&p, format!("{user}\n{bash}\n")).unwrap();
    p.to_string_lossy().into_owned()
}

fn known(d: Determination<bool>) -> bool {
    match d {
        Determination::Known(b) => b,
        Determination::Undetermined(u) => panic!("Undetermined: {}", u.as_str()),
    }
}

#[test]
fn tilde_cd_is_resolved_against_home() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    let other = base.join("other");
    let neutral = base.join("neutral");
    std::fs::create_dir_all(home.join("repo")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::create_dir_all(&neutral).unwrap();
    std::env::set_var("HOME", &home);

    let t = transcript(
        &base,
        "tilde.jsonl",
        "cd ~/repo && sed -i 's/a/b/' x.rs",
        &neutral,
    );
    assert!(
        !known(has_unattributable_write_in(&t, &other)),
        "cd ~/repo must resolve to $HOME/repo; root `other` is unrelated"
    );
}

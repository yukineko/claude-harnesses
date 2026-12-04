#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Attribution must follow a `cd "$HOME/..."` once `$HOME` is expandable
//! (variable-expansion ban, user ruling 2026-12-01). Mutates the process-wide
//! HOME env var, so everything lives in ONE #[test].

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
fn home_cd_is_resolved_but_other_var_cd_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let home = base.join("home");
    let repo = home.join("repo");
    let other = base.join("other");
    let neutral = base.join("neutral");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    std::fs::create_dir_all(&neutral).unwrap();
    std::env::set_var("HOME", &home);

    // The recorded cwd is unrelated to both roots, so only the `cd` can place
    // the write.
    let t_home = transcript(
        &base,
        "home.jsonl",
        "cd \"$HOME/repo\" && sed -i 's/a/b/' x.rs",
        &neutral,
    );
    let t_var = transcript(
        &base,
        "var.jsonl",
        "cd \"$W\" && sed -i 's/a/b/' x.rs",
        &neutral,
    );

    // re-anchored: ruling 2026-12-04 any $ → Deny. `$HOME` is no longer
    // expanded for attribution (scan_command forbids it), so the target stays
    // unknown exactly like any other variable.
    assert!(
        known(has_unattributable_write_in(&t_home, &other)),
        "cd \"$HOME/repo\" is no longer resolvable (ruling 2026-12-04)"
    );
    // control: an unexpandable variable leaves the target unknown.
    assert!(
        known(has_unattributable_write_in(&t_var, &other)),
        "cd \"$W\" must stay unattributable"
    );
}

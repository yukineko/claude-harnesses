#![allow(clippy::expect_used, clippy::unwrap_used)]
//! RED (backlog, 2026-12-10): `scripts/check-plugin-rollout.py` reports an ORPHAN CACHE DIR
//! (a `~/.claude/plugins/cache/yukineko/<name>` whose crate was removed from `crates/`) and its
//! printed Fix is "delete the orphan cache dir (<cache>/<name>)". Doing exactly that —
//! `rm -rf ~/.claude/plugins/cache/yukineko/askrelay` — is refused by blastguard with
//! "recursive rm destroys a directory tree holding protected gate/config paths", so only a
//! human can clear the red (observed on 2026-12-10 for askrelay and donegate, both removed by
//! the 2026-12-08 ruling and referenced by neither settings.json nor installed_plugins.json).
//!
//! What this test does NOT prove: it does not decide HOW blastguard should tell an orphan
//! dir from a live plugin's dir (blastguard is string/glob based and does not read
//! `crates/`). It only pins the observed contradiction: the rollout gate's own Fix is
//! currently not executable by the agent.

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;

fn real(p: &str) -> Option<String> {
    std::fs::canonicalize(p)
        .ok()
        .map(|x| x.to_string_lossy().into_owned())
}

fn verdict(cmd: &str) -> Decision {
    // Under `/tmp`, not `std::env::temp_dir()`: no TMPDIR is given to SafeRoots below, and on
    // macOS the default TMPDIR (`/var/folders/...`) then falls under the `/var` system dir.
    let base = std::fs::canonicalize("/tmp")
        .unwrap()
        .join(format!("orphan-cache-test-{}", std::process::id()));
    let home = base.join("home");
    let cwd = home.join("proj");
    // The orphan dir exists with plugin-shaped content, as observed (a version dir with hooks).
    let orphan = home.join(".claude/plugins/cache/yukineko/askrelay/0.1.8/hooks");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("hooks.json"), "{}").unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    let (h, c) = (home.to_str().unwrap(), cwd.to_str().unwrap());
    let roots = SafeRoots::new(Some(c), Some(c), Some(h), None, Some(real));
    let cmd = cmd.replace("{H}", h);
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(&cmd), c)
}

#[test]
fn rm_rf_of_an_orphan_plugin_cache_dir_is_not_denied() {
    let cmd = "rm -rf {H}/.claude/plugins/cache/yukineko/askrelay";
    let d = verdict(cmd);
    assert!(
        matches!(d, Decision::Allow),
        "`{cmd}` (orphan cache dir the rollout gate tells us to delete) expected Allow, got {d:?}"
    );
}

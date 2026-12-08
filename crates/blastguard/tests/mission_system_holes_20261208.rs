#![allow(clippy::expect_used, clippy::unwrap_used)]
//! The hook path (detector verdict -> `mission::apply`) for the dangling-symlink
//! hole of GitHub #2091. The older RED file calls the detector alone, so it stayed
//! green while the shipped hook answered Allow: an unmarked Deny is dropped by the
//! mission filter. Written by the implementer of the fix (not an independent agent).

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn hook_verdict(cmd: &str, cwd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(cwd),
        Some(cwd),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(cmd), cwd)
}

#[test]
fn truncate_through_dangling_symlink_to_system_is_deny_after_mission_filter() {
    let dir = std::env::temp_dir().join(format!("bg_dangling_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let link = dir.join("lnk");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink("/etc/bg-dangling-target-absent", &link).expect("symlink");
    let cwd = dir.to_str().unwrap().to_string();
    let deny = hook_verdict(&format!("truncate -s0 {}", link.display()), &cwd);
    let plain = hook_verdict(&format!("truncate -s0 {}/plain", dir.display()), &cwd);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(matches!(deny, Decision::Deny(_)), "{deny:?}");
    assert!(matches!(plain, Decision::Allow), "{plain:?}");
}

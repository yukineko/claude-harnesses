#![allow(clippy::expect_used, clippy::unwrap_used)]
//! The hook path (detector verdict -> `mission::apply`) for the three system
//! holes of GitHub #2083 / #2091. The older RED files call the detector alone,
//! so they stayed green while the shipped hook answered Allow: an unmarked Deny
//! or an Ask is dropped by the mission filter. Each case must stay a Deny AFTER
//! the filter. Written by the implementer of the fix (not an independent agent).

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

fn assert_deny(cmd: &str, cwd: &str) {
    let v = hook_verdict(cmd, cwd);
    assert!(matches!(v, Decision::Deny(_)), "{v:?}  <= {cmd}");
}

#[test]
fn unknown_wrapper_cd_root_then_relative_system_rm_is_deny_after_mission_filter() {
    let prefix: String = (0..10).map(|i| format!("w{i} ")).collect();
    assert_deny(&format!("{prefix}cd / ; rm -rf etc"), "/home/yuki/proj");
}

#[test]
fn formatter_built_system_rm_is_deny_after_mission_filter() {
    for c in [
        r#"python3 -c 'import os; os.system("rm -rf %s" % "/etc")'"#,
        r#"python3 -c 'import os; os.system("rm -rf {}".format("/etc"))'"#,
        r#"ruby -e 'system(format("rm -rf %s","/etc"))'"#,
        r#"awk 'BEGIN{system(sprintf("rm -rf %s","/etc"))}'"#,
    ] {
        assert_deny(c, "/home/yuki/proj");
    }
}

#[test]
fn formatter_with_a_project_target_stays_allow() {
    let v = hook_verdict(
        r#"python3 -c 'import os; os.system("rm -rf %s" % "build")'"#,
        "/home/yuki/proj",
    );
    assert!(matches!(v, Decision::Allow), "{v:?}");
}

#[test]
fn truncate_through_dangling_symlink_to_system_is_deny_after_mission_filter() {
    let dir = std::env::temp_dir().join(format!("bg_dangling_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let link = dir.join("lnk");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink("/etc/bg-dangling-target-absent", &link).expect("symlink");
    let cwd = dir.to_str().unwrap().to_string();
    let cmd = format!("truncate -s0 {}", link.display());
    assert_deny(&cmd, &cwd);
    let plain = format!("truncate -s0 {}/plain", dir.display());
    let v = hook_verdict(&plain, &cwd);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(matches!(v, Decision::Allow), "{v:?}");
}

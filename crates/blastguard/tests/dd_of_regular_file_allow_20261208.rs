#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Policy `docs/specs/blastguard-policy.md` 2b: disk destruction is a write to a DEVICE
//! (`dd` aimed at `/dev`). `dd if=x of=<regular file>` is an ordinary file write and is
//! Allow. A pseudo device (`/dev/null` ...) is harmless, a system path stays Deny, and an
//! `of=` whose value is not decidable (`of=$X`) stays a Deny through the target-variable
//! rule.
//!
//! Fixture: a real directory tree (home / project) so the scope model resolves real paths;
//! a made-up `/home/...` cwd makes every relative operand look like system harm.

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
    let base = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("dd-of-test-{}", std::process::id()));
    let home = base.join("home");
    let cwd = home.join("proj");
    std::fs::create_dir_all(&cwd).unwrap();
    let (h, c) = (home.to_str().unwrap(), cwd.to_str().unwrap());
    let roots = SafeRoots::new(Some(c), Some(c), Some(h), None, Some(real));
    let cmd = cmd.replace("{P}", c);
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(&cmd), c)
}

#[test]
fn dd_to_a_regular_file_is_allow() {
    for cmd in [
        "dd if=x of=out.bin",
        "dd if=/dev/zero of=out.bin bs=1M count=1",
        "dd if=a of={P}/out.bin",
        "dd if=a of=/tmp/out.bin",
        "dd if=a of=/dev/null",
        "dd if=a of=/dev/stdout",
        "dd if=a of=/dev/stderr",
    ] {
        let d = verdict(cmd);
        assert!(
            matches!(d, Decision::Allow),
            "`{cmd}` expected Allow, got {d:?}"
        );
    }
}

#[test]
fn dd_to_a_device_or_system_path_is_deny() {
    for cmd in [
        "dd if=x of=/dev/disk0",
        "dd if=x of=/dev/rdisk2 bs=1m",
        "dd if=x of=/dev/sda",
        "dd if=x of=/dev/nvme0n1p1",
        "dd if=x of=/etc/hosts",
    ] {
        let d = verdict(cmd);
        assert!(
            matches!(d, Decision::Deny(_)),
            "`{cmd}` expected Deny, got {d:?}"
        );
    }
}

#[test]
fn dd_to_an_undetermined_target_stays_deny() {
    let d = verdict("dd if=x of=$X");
    assert!(
        matches!(d, Decision::Deny(_)),
        "`of=$X` expected Deny, got {d:?}"
    );
}

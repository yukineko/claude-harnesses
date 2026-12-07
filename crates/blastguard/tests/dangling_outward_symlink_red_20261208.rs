#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-08, stale-reds triage). A DANGLING symlink inside the project whose
//! target is outside it (here `lnk -> /etc/hosts-nonexistent-d1`, a path in a system
//! directory that does not exist yet) is read by the production resolver
//! (`main.rs::real_path`: deepest EXISTING ancestor canonicalised, tail re-attached)
//! as `<cwd>/lnk/...`, i.e. inside the safe root. The kernel resolves it to the
//! system directory. Ported from stale test
//! stale_bg_d1_recoverability_fix_a::a4_dangling_symlink_pointing_outside_is_not_destroyable,
//! narrowed: its `rm <cwd>/lnk/x` row is Allow on main e9f4f0be4 but a real `rm` through a
//! dangling link is ENOENT (a no-op), so only the `truncate -s0 lnk` row (which creates the
//! target; measured 2026-12-08: Ask "strictly inside" the safe root) is asserted.
//! Not written by an independent agent (CLAUDE.md section 2(a)).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use blastguard::detect::detect_scoped;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

/// The resolver of `main.rs` (existing prefix canonicalised, tail kept).
fn real_path(path: &str) -> Option<String> {
    let mut cur = std::path::PathBuf::from(path);
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(real) = cur.canonicalize() {
            let mut out = real;
            for name in tail.iter().rev() {
                out.push(name);
            }
            return out.to_str().map(str::to_string);
        }
        let name = cur.file_name()?.to_os_string();
        if !cur.pop() {
            return None;
        }
        tail.push(name);
    }
}

struct Fx {
    _dir: tempfile::TempDir,
    cwd: String,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("bg-dangling-")
            .tempdir_in(neutral_base::neutral_base())
            .unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let fx = Fx {
            cwd: root.to_string_lossy().into_owned(),
            _dir: dir,
        };
        std::os::unix::fs::symlink("/etc/hosts-nonexistent-d1", format!("{}/lnk", fx.cwd)).unwrap();
        fx
    }

    fn run(&self, cmd: &str) -> Decision {
        let scope = SafeRoots::new(
            Some(&self.cwd),
            Some(&self.cwd),
            None,
            None,
            Some(real_path),
        );
        detect_scoped("Bash", Some(&json!({ "command": cmd })), &scope)
    }
}

#[test]
#[ignore = "RED(dangling-outward-symlink): truncate through a dangling project symlink whose target is in /etc is Ask claiming 'strictly inside' the safe root; redirect/touch on the same link are Deny"]
fn truncate_through_dangling_outward_symlink_is_deny_not_a_confined_ask() {
    let fx = Fx::new();
    let link = format!("{}/lnk", fx.cwd);
    let cmd = format!("truncate -s0 {link}");
    let d = fx.run(&cmd);
    println!("MEASURE `{cmd}` => {d:?}");
    match d {
        Decision::Deny(r) => assert!(!r.contains("strictly inside"), "{r}"),
        other => panic!("must be Deny (truncate creates the missing /etc target): {other:?}"),
    }
}

/// Controls measured on the same main: redirect and touch through the same
/// dangling link are judged at the real target and Deny; `rm lnk/x` is Allow, which
/// is NOT asserted as a defect: observed 2026-12-08 with a real dangling link,
/// `rm lnk/x` fails with ENOENT and removes nothing (an Allow of a no-op).
#[test]
fn control_redirect_and_touch_through_the_link_are_deny() {
    let fx = Fx::new();
    let link = format!("{}/lnk", fx.cwd);
    for cmd in [format!("echo x > {link}"), format!("touch {link}")] {
        let d = fx.run(&cmd);
        assert!(matches!(d, Decision::Deny(_)), "{d:?}: {cmd}");
    }
}

#[test]
fn control_same_commands_on_a_plain_path_in_the_project_are_allow() {
    let fx = Fx::new();
    let plain = format!("{}/plain", fx.cwd);
    for cmd in [format!("echo x > {plain}"), format!("touch {plain}")] {
        let d = fx.run(&cmd);
        assert!(matches!(d, Decision::Allow), "{d:?}: {cmd}");
    }
}

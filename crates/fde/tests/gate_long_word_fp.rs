#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED regression: a Bash word longer than NAME_MAX (255 bytes) must not make
//! the fde gate deny while an unrelated unratified target is registered.
//!
//! A path component over 255 bytes cannot exist on disk, and any open/write
//! through it fails with ENAMETOOLONG, so such a word cannot reach the guarded
//! target. Other canonicalize errors (EACCES, ...) must still deny.
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;

use common::{code, init_repo_at, pretooluse_payload, run_fde, run_gate, show, stdout, TempPlace};
use serde_json::json;

struct Fx {
    _parent: TempPlace,
    root: std::path::PathBuf,
    other: TempPlace,
    state: TempPlace,
    _spec_dir: TempPlace,
}

fn fixture() -> Fx {
    let parent = TempPlace::new("fde-longword-parent-");
    let root = init_repo_at(&parent.path.join("proj"));
    let other = TempPlace::new("fde-longword-other-");
    let state = TempPlace::new("fde-longword-state-");
    let spec_dir = TempPlace::new("fde-longword-spec-");
    let spec = common::write_spec(&spec_dir.path, "spec.toml", "lw", &[("R1", "one")]);
    let spec = spec.to_str().expect("utf-8 spec").to_string();
    let out = run_fde(&root, &state.path, &["begin", "--spec", &spec]);
    assert_eq!(code(&out), Some(0), "fixture begin: {}", show(&out));
    let st = run_fde(&root, &state.path, &["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "fixture: target unratified: {}",
        show(&st)
    );
    Fx {
        _parent: parent,
        root,
        other,
        state,
        _spec_dir: spec_dir,
    }
}

fn gate(fx: &Fx, cwd: &Path, cmd: &str) -> Output {
    let payload = pretooluse_payload(cwd, "Bash", json!({"command": cmd, "description": "lw"}));
    run_gate(&fx.other.path, &fx.state.path, payload.as_bytes())
}

fn denied(out: &Output) -> bool {
    stdout(out).contains("\"deny\"") || code(out) == Some(2)
}

#[test]
fn word_over_name_max_is_not_denied() {
    let fx = fixture();
    let long = "x".repeat(300);
    let cmd = format!(
        "fde evidence red --req R1 --cmd '{long}' {}",
        fx.other.path.display()
    );
    let out = gate(&fx, &fx.other.path, &cmd);
    assert!(!denied(&out), "long word must be allowed: {}", show(&out));
}

#[test]
fn control_word_inside_guarded_target_is_denied() {
    let fx = fixture();
    let cmd = format!(
        "fde evidence red --req R1 --cmd 'echo' {}",
        fx.root.display()
    );
    let out = gate(&fx, &fx.other.path, &cmd);
    assert!(denied(&out), "word in target must deny: {}", show(&out));
}

#[test]
fn control_eacces_canonicalize_error_is_denied() {
    let fx = fixture();
    let locked = fx.other.path.join("locked");
    fs::create_dir_all(locked.join("inner")).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let cmd = "fde evidence red --req R1 --cmd 'echo' locked/inner";
    let out = gate(&fx, &fx.other.path, cmd);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(denied(&out), "EACCES word must deny: {}", show(&out));
}

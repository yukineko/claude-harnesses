//! want 23f5cf38: with a `.compass/goal.toml`, charter.md is generated from it,
//! so `compass charter --write` refuses (exit 1) instead of diverging.
//! Implementer's self-check (not written by an independent agent).

use std::process::{Command, Stdio};

#[test]
fn charter_write_is_refused_when_goal_toml_exists() {
    let tmp = tempfile::tempdir().unwrap();
    let compass = tmp.path().join(".compass");
    std::fs::create_dir_all(&compass).unwrap();
    let write = || {
        Command::new(env!("CARGO_BIN_EXE_compass"))
            .args(["charter", "--write", r#"{"north_star":"other"}"#])
            .current_dir(tmp.path())
            .env("HOME", tmp.path())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    // Control: without goal.toml the write goes through.
    let out = write();
    assert_eq!(out.status.code(), Some(0), "{out:?}");

    std::fs::write(compass.join("goal.toml"), "north_star = \"N\"\n").unwrap();
    std::fs::write(compass.join("charter.md"), "generated\n").unwrap();
    let out = write();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("goal.toml"), "{err}");
    assert!(err.contains("compass goal render --write"), "{err}");
    assert_eq!(
        std::fs::read_to_string(compass.join("charter.md")).unwrap(),
        "generated\n"
    );
}

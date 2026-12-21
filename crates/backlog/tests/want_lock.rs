#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §6 tests 5-6 (§5: lock failure -> no write, exit 2).
//! The lockfile is assumed to be the sibling `.backlog/wants.toml.lock` holding
//! the holder's pid, mirroring tasks.toml's `tasks.toml.lock` convention (see
//! the report: the spec does not name it).

mod want_support;
use want_support::*;

#[test]
fn concurrent_adds_both_survive() {
    let fx = fixture();
    // Positive control so an unknown subcommand cannot hide behind the loop.
    let (code, out, err) = want_add(&fx, &fx.linked, "control");
    assert_eq!(code, 0, "control add must succeed; out={out:?} err={err:?}");

    let cwd = fx.linked.clone();
    let proj = cwd.to_str().unwrap().to_string();
    let mut kids = Vec::new();
    for i in 0..8 {
        let title = format!("concurrent-want-{i}");
        kids.push((
            title.clone(),
            spawn(
                &fx,
                &cwd,
                &["want", "add", "--title", &title, "--project", &proj],
            ),
        ));
    }
    for (title, kid) in kids {
        let o = kid.wait_with_output().unwrap();
        assert_eq!(
            o.status.code(),
            Some(0),
            "{title}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    let body = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    for i in 0..8 {
        assert!(
            body.contains(&format!("concurrent-want-{i}")),
            "lost update: concurrent-want-{i} missing from {body}"
        );
    }
}

#[test]
fn lock_unavailable_refuses_write() {
    let fx = fixture();
    let (code, out, err) = want_add(&fx, &fx.linked, "before-lock");
    assert_eq!(code, 0, "control add must succeed; out={out:?} err={err:?}");
    let before = std::fs::read(wants_path(&fx.linked)).unwrap();

    // A live holder: this test process's own pid.
    let lock = fx.linked.join(".backlog").join("wants.toml.lock");
    std::fs::write(&lock, std::process::id().to_string()).unwrap();

    let (code, out, err) = want_add(&fx, &fx.linked, "while-locked");
    assert_eq!(
        code, 2,
        "an unobtainable lock must refuse with exit 2; out={out:?} err={err:?}"
    );
    assert_eq!(
        std::fs::read(wants_path(&fx.linked)).unwrap(),
        before,
        "refused add must not write (no unlocked fall-through)"
    );
    assert!(
        !String::from_utf8_lossy(&before).contains("while-locked"),
        "sanity"
    );
}

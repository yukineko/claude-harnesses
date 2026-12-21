// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/fde-multiplex.md T3 (§3 slots, §5 claim row, §7 point 1, §10-1):
//! `driver register` enforces the slot cap.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first.
//!
//! The cap seam is test author's choice (spec §3 only says "human-only config,
//! the model cannot write it"): a top-level integer key `driver_slots` in
//! `$HOME/.backlog/config.toml`. That file is the operator's existing config
//! (`config.rs` reads it from `base_dir("backlog")`). The `load_cap` half of
//! `slots = min(user_cap, load_cap)` is not driven here (not hermetic); the
//! tests only fix `user_cap = 2` and assume the host load cap is >= 2, which
//! the implementer must make injectable if it cannot be assumed.
//!
//! Isolated HOME (the Fixture's): the real driver registry is never touched.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;

fn set_slots(f: &Fixture, n: u32) {
    let dir = f.home.join(".backlog");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), format!("driver_slots = {n}\n")).unwrap();
}

fn register(f: &Fixture, session: &str) -> common::Out {
    let p = f.project();
    f.run(&[
        "driver",
        "register",
        "--session-id",
        session,
        "--project",
        &p,
    ])
}

fn driver_count(f: &Fixture) -> i64 {
    let p = f.project();
    let o = f.run(&["lock", "status", "--project", &p]);
    if o.stdout.trim() == "none" {
        return 0;
    }
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim())
        .unwrap_or_else(|e| panic!("lock status not JSON ({e}): {}", o.both()));
    v["driver_count"].as_i64().unwrap()
}

fn find_driver_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            find_driver_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "driver") {
            out.push(p);
        }
    }
}

#[test]
fn positive_control_first_two_registrations_succeed_under_two_slots() {
    // If this fails, the refusal tests below could be passing for the wrong
    // reason (e.g. the cap config breaking registration altogether).
    let f = Fixture::new("mux-slots-control");
    set_slots(&f, 2);
    let a = register(&f, "sess-a");
    assert_eq!(a.code, 0, "1st must register: {}", a.both());
    let b = register(&f, "sess-b");
    assert_eq!(b.code, 0, "2nd must register: {}", b.both());
    assert_eq!(driver_count(&f), 2);
}

#[test]
fn third_registration_is_refused_and_not_registered_with_two_slots() {
    let f = Fixture::new("mux-slots-third");
    set_slots(&f, 2);
    assert_eq!(register(&f, "sess-a").code, 0);
    assert_eq!(register(&f, "sess-b").code, 0);

    let c = register(&f, "sess-c");
    assert_ne!(
        c.code,
        0,
        "3rd register must be refused at slots=2: {}",
        c.both()
    );
    assert!(
        !c.stderr.trim().is_empty(),
        "the refusal must say why on stderr"
    );
    assert_eq!(
        driver_count(&f),
        2,
        "a refused driver must NOT be registered (count stays 2)"
    );
}

#[test]
fn a_freed_slot_can_be_taken_again() {
    // The cap counts live drivers, not registrations ever made.
    let f = Fixture::new("mux-slots-free");
    set_slots(&f, 2);
    assert_eq!(register(&f, "sess-a").code, 0);
    assert_eq!(register(&f, "sess-b").code, 0);
    let p = f.project();
    let u = f.run(&[
        "driver",
        "unregister",
        "--session-id",
        "sess-a",
        "--project",
        &p,
    ]);
    assert_eq!(u.code, 0, "setup: unregister: {}", u.both());
    let c = register(&f, "sess-c");
    assert_eq!(c.code, 0, "slot freed, must register: {}", c.both());
}

#[test]
fn undeterminable_live_count_refuses_registration() {
    let f = Fixture::new("mux-slots-undetermined");
    set_slots(&f, 2);
    assert_eq!(register(&f, "sess-a").code, 0);

    // Corrupt the registry: a sibling record that cannot be parsed makes the
    // live count undeterminable (not "one fewer").
    let mut files = Vec::new();
    find_driver_files(&f.home.join(".backlog").join("drivers"), &mut files);
    assert_eq!(files.len(), 1, "setup: one driver record: {files:?}");
    let dir = files[0].parent().unwrap().to_path_buf();
    std::fs::write(dir.join("ffffffffffffffff.driver"), b"\x00{not json").unwrap();

    let b = register(&f, "sess-b");
    assert_ne!(
        b.code,
        0,
        "an undeterminable live count must refuse (spec §7 point 1): {}",
        b.both()
    );
    assert!(
        !b.stderr.trim().is_empty(),
        "refusal must explain itself on stderr"
    );
    // sess-b must not have been written.
    let mut after = Vec::new();
    find_driver_files(&f.home.join(".backlog").join("drivers"), &mut after);
    assert_eq!(
        after.len(),
        2,
        "no new driver record for the refused session: {after:?}"
    );
}

// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/fde-multiplex.md §3 / §7 point 2 / §10-1 / §11: the `load_cap` half of
//! `slots = min(user_cap, load_cap)`. `driver register` must respect parallelguard's
//! load decision, not only the operator's `driver_slots`.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first.
//!
//! Interface (observed, not invented): parallelguard exposes NO stable machine
//! interface for the admission limit. `parallelguard status` prints human text
//! (`subagent admission limit: N` / `上限なし（低負荷）`) and the library function
//! `parallelguard::load::admission_limit_with` is not a backlog dependency. What
//! parallelguard does document (crates/parallelguard/src/main.rs header, "Test
//! seams (env)") is the load INPUT: `PARALLELGUARD_PROC_ROOT` (a proc-like dir with
//! `pressure/{cpu,memory,io}` and `meminfo`) and `PARALLELGUARD_CORES`. These tests
//! drive the load signal through exactly those seams, so the implementer is free to
//! link `parallelguard::load` or shell out to `parallelguard status`, as long as the
//! same inputs yield the same decision.
//!
//! Choices fixed here (D candidates, see the commit body):
//! - overloaded => admission limit 1 => a second concurrent driver is refused even
//!   though `driver_slots = 2`; the refusal reason mentions "load".
//! - undeterminable load (missing proc root / garbage) => restrictive (limit 1): the
//!   FIRST driver is still admitted so the system never fully stops (user goal
//!   「なにより止まらないことが大事」), the second is refused.
//!
//! Isolated HOME (the Fixture's): the real driver registry is never touched.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;

const GIB_KIB: u64 = 1024 * 1024;

fn set_slots(f: &Fixture, n: u32) {
    let dir = f.home.join(".backlog");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), format!("driver_slots = {n}\n")).unwrap();
}

/// A fake proc root. `psi` is the `some avg10` value for cpu, memory and io.
fn fake_proc(f: &Fixture, name: &str, psi: f64, mem_available_kib: u64) -> PathBuf {
    let root = f.home.join(name);
    let pressure = root.join("pressure");
    std::fs::create_dir_all(&pressure).unwrap();
    for k in ["cpu", "memory", "io"] {
        std::fs::write(
            pressure.join(k),
            format!(
                "some avg10={psi:.2} avg60={psi:.2} avg300={psi:.2} total=1\n\
                 full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
            ),
        )
        .unwrap();
    }
    std::fs::write(
        root.join("meminfo"),
        format!(
            "MemTotal:       {} kB\nMemAvailable:   {mem_available_kib} kB\n",
            128 * GIB_KIB
        ),
    )
    .unwrap();
    root
}

fn register(f: &Fixture, session: &str, proc_root: &Path) -> common::Out {
    let p = f.project();
    f.run_env(
        &[
            "driver",
            "register",
            "--session-id",
            session,
            "--project",
            &p,
        ],
        &[
            ("PARALLELGUARD_PROC_ROOT", proc_root.to_str().unwrap()),
            ("PARALLELGUARD_CORES", "16"),
        ],
    )
}

fn assert_refused_for_load(o: &common::Out) {
    assert_ne!(o.code, 0, "must be refused: {}", o.both());
    assert!(
        o.stderr.to_lowercase().contains("load"),
        "the refusal must say it is the load cap (stderr mentions \"load\"): {}",
        o.both()
    );
}

#[test]
fn overloaded_refuses_second_driver_even_with_two_slots() {
    let f = Fixture::new("mux-loadcap-overloaded");
    set_slots(&f, 2);
    // PSI 90 on all three, plenty of memory: not low load, headroom 10% => limit 1.
    let proc_root = fake_proc(&f, "proc-hot", 90.0, 64 * GIB_KIB);

    let a = register(&f, "sess-a", &proc_root);
    assert_eq!(a.code, 0, "first driver is always admitted: {}", a.both());
    let b = register(&f, "sess-b", &proc_root);
    assert_refused_for_load(&b);
}

#[test]
fn normal_load_keeps_two_slots() {
    let f = Fixture::new("mux-loadcap-normal");
    set_slots(&f, 2);
    // PSI 1 and 64 GiB available: parallelguard's low-load branch (no admission cap).
    let proc_root = fake_proc(&f, "proc-calm", 1.0, 64 * GIB_KIB);

    assert_eq!(register(&f, "sess-a", &proc_root).code, 0);
    let b = register(&f, "sess-b", &proc_root);
    assert_eq!(b.code, 0, "normal load: 2nd slot allowed: {}", b.both());
    let c = register(&f, "sess-c", &proc_root);
    assert_ne!(
        c.code,
        0,
        "driver_slots=2 still caps the third: {}",
        c.both()
    );
}

#[test]
fn missing_proc_root_is_restrictive_but_admits_the_first_driver() {
    let f = Fixture::new("mux-loadcap-missing");
    set_slots(&f, 2);
    let proc_root = f.home.join("no-such-proc-root");
    assert!(!proc_root.exists(), "setup: root must not exist");

    let a = register(&f, "sess-a", &proc_root);
    assert_eq!(
        a.code,
        0,
        "undeterminable load must not stop the first driver: {}",
        a.both()
    );
    let b = register(&f, "sess-b", &proc_root);
    assert_refused_for_load(&b);
}

#[test]
fn garbage_load_signal_is_restrictive_but_admits_the_first_driver() {
    let f = Fixture::new("mux-loadcap-garbage");
    set_slots(&f, 2);
    let root = f.home.join("proc-garbage");
    std::fs::create_dir_all(root.join("pressure")).unwrap();
    for k in ["cpu", "memory", "io"] {
        std::fs::write(root.join("pressure").join(k), b"\x00not a psi file").unwrap();
    }
    std::fs::write(root.join("meminfo"), b"garbage").unwrap();

    let a = register(&f, "sess-a", &root);
    assert_eq!(a.code, 0, "first driver admitted: {}", a.both());
    let b = register(&f, "sess-b", &root);
    assert_refused_for_load(&b);
}

#[test]
fn refused_session_leaves_no_driver_record() {
    let f = Fixture::new("mux-loadcap-norecord");
    set_slots(&f, 2);
    let proc_root = fake_proc(&f, "proc-hot", 90.0, 64 * GIB_KIB);
    assert_eq!(register(&f, "sess-a", &proc_root).code, 0);
    assert_ne!(register(&f, "sess-b", &proc_root).code, 0);

    let mut files = Vec::new();
    find_driver_files(&f.home.join(".backlog").join("drivers"), &mut files);
    assert_eq!(files.len(), 1, "only sess-a is recorded: {files:?}");
}

fn find_driver_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            find_driver_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "driver") {
            out.push(p);
        }
    }
}

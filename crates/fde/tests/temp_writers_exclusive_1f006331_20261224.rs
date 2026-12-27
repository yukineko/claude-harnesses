// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 1f006331 (review R58-4 / R58-5): two more writers that use a FIXED temp name and
//! follow a symlink planted there (the shared safe helper is `state::write_bytes_atomic`,
//! create_new + O_NOFOLLOW; see atomic_write_exclusive_e66629fa_20261224.rs).
//!
//! Site 1 (R58-4): `p_condukt/condukt.rs::save_run` does `std::fs::write(<run>.json.tmp)` then
//! rename. Reachable from the binary: `fde stop-gate` with a pending condukt run calls
//! `condukt::mark_running` -> `update_run` -> `save_run` (the stage3_p5 fixture drives it).
//!
//! Site 2 (R58-5): `state/scoped.rs::copy_target` does `std::fs::copy(reg, to/.registration.json.migrating)`
//! then rename. Reachable from the binary: any `with_target` command (`fde status`) runs
//! `migrate_reporting`, which copies a legacy `<state>/targets/<key>` into the scoped dir.
//!
//! Contract pinned (satisfied by an exclusive-create fix, whether it errors or retries under
//! another name): the victim file the symlink points at is byte-for-byte unchanged. Controls
//! pin that without a plant the final file is correct and no temp is left behind.

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use common::{code, run_fde, show, Engagement, TempPlace};
use harness_core::scope;
use harness_core::verdict::Determination;
use stage3_p5_support::Env;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

const VICTIM: &str = "VICTIM-ORIGINAL-CONTENT\n";
const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn victim() -> (TempPlace, PathBuf) {
    let vd = TempPlace::new("fde-victim-");
    let v = vd.path.join("victim.txt");
    fs::write(&v, VICTIM).unwrap();
    (vd, v)
}

fn names_with_suffix(dir: &Path, needle: &str) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|x| x.ok())
        .map(|x| x.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(needle))
        .collect()
}

// ---- site 1: condukt save_run ------------------------------------------------------------

fn pending_env() -> Env {
    let env = Env::new();
    env.write_phase("continuing");
    env.pending(1);
    env
}

#[test]
fn condukt_save_run_does_not_follow_symlink_planted_at_its_temp_name() {
    let env = pending_env();
    let (_vd, v) = victim();
    let mut tmp = env.run_path().as_os_str().to_owned();
    tmp.push(".tmp");
    symlink(&v, PathBuf::from(tmp)).unwrap();
    let o = env.run(false);
    assert_eq!(
        fs::read_to_string(&v).unwrap(),
        VICTIM,
        "save_run followed a planted symlink at <run>.json.tmp and overwrote the victim\n{}",
        o.dbg()
    );
}

#[test]
fn condukt_save_run_control_without_plant_writes_final_file_and_leaves_no_temp() {
    let env = pending_env();
    let o = env.run(false);
    assert_eq!(
        env.statuses(),
        vec![("t1".to_string(), "running".to_string())],
        "{}",
        o.dbg()
    );
    let left = names_with_suffix(&env.run_dir(), ".tmp");
    assert!(left.is_empty(), "no temp leftovers: {left:?}");
}

// ---- site 2: scoped-state migration copy_target ------------------------------------------

fn find_dir_named(root: &Path, name: &str) -> Option<PathBuf> {
    for ent in fs::read_dir(root).ok()? {
        let p = ent.ok()?.path();
        if p.is_dir() {
            if p.file_name().and_then(|n| n.to_str()) == Some(name) {
                return Some(p);
            }
            if let Some(f) = find_dir_named(&p, name) {
                return Some(f);
            }
        }
    }
    None
}

/// Seed the legacy layout `<state>/targets/<key>/` (as scoped_state_dbf69054 does).
fn seed_legacy(e: &Engagement) -> (PathBuf, String) {
    let seed = TempPlace::new("fde-seed-");
    let out = run_fde(e.root(), &seed.path, &["begin", "--spec", e.spec_str()]);
    assert_eq!(code(&out), Some(0), "seed begin: {}", show(&out));
    let out = run_fde(e.root(), &seed.path, &["resolve"]);
    let key = common::parse_resolved(&out).1;
    let src = find_dir_named(&seed.path, &key).expect("seed: per-target dir exists");
    let legacy = e.state.path.join("targets").join(&key);
    fs::create_dir_all(&legacy).unwrap();
    for ent in fs::read_dir(&src).unwrap() {
        let ent = ent.unwrap();
        if ent.path().is_file() {
            fs::copy(ent.path(), legacy.join(ent.file_name())).unwrap();
        }
    }
    assert!(
        legacy.join("registration.json").is_file(),
        "fixture: legacy registration"
    );
    (legacy, key)
}

fn scoped_target(e: &Engagement, key: &str) -> PathBuf {
    match scope::resolve(e.root()) {
        Determination::Known(s) => scope::scoped_dir(&e.state.path, &s)
            .join("targets")
            .join(key),
        Determination::Undetermined(why) => panic!("fixture: scope undetermined: {why:?}"),
    }
}

#[test]
fn scoped_migration_does_not_follow_symlink_planted_at_registration_migrating() {
    let e = Engagement::new(REQS);
    let (_legacy, key) = seed_legacy(&e);
    let (_vd, v) = victim();
    let to = scoped_target(&e, &key);
    fs::create_dir_all(&to).unwrap();
    symlink(&v, to.join(".registration.json.migrating")).unwrap();
    let st = e.fde(&["status"]);
    assert_eq!(
        fs::read_to_string(&v).unwrap(),
        VICTIM,
        "copy_target followed a planted symlink at .registration.json.migrating and overwrote \
         the victim: {}",
        show(&st)
    );
}

#[test]
fn scoped_migration_control_without_plant_copies_registration_and_leaves_no_temp() {
    let e = Engagement::new(REQS);
    let (legacy, key) = seed_legacy(&e);
    let st = e.fde(&["status"]);
    let to = scoped_target(&e, &key);
    let got = fs::read(to.join("registration.json"))
        .unwrap_or_else(|er| panic!("scoped registration.json must exist: {er}: {}", show(&st)));
    assert_eq!(got, fs::read(legacy.join("registration.json")).unwrap());
    let left = names_with_suffix(&to, "migrating");
    assert!(left.is_empty(), "no temp leftovers: {left:?}");
}

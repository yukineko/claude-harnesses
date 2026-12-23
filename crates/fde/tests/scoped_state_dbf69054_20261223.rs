// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want dbf69054 (p1), USER RULING 2026-12-23: fde's per-target state, evidence and logs are
//! split per (user, repo) with `harness_core::scope::scoped_dir`; the old unscoped
//! `<state>/targets/<key>` is migrated (copied; the original is left in place with a marker).
//!
//! Ruling (verbatim): 「user=UID / 旧 ~/.fde/targets は自動移行（元は残して印） /
//! scoped_dir(user,RepoKey)/targets/<worktree key>（批准は worktree ごとのまま） /
//! push-grants・push.toml は分けない。注意: 旧データを読まないと gate.rs の targets.is_empty() で
//! fail-open。push_delegate.rs:315 と sandbox_profiles.rs:269 の .fde 直参照も直す。」
//!
//! Every test drives the real `fde` binary with `FDE_STATE_DIR` = a temp dir (the state root, i.e.
//! the `base` handed to `scoped_dir`). Nothing here touches the real ~/.fde.
//!
//! Decisions of the test author (ruling ambiguities, recorded for review):
//! - base of `scoped_dir` = the state dir resolved by `fde::target::state_dir` (FDE_STATE_DIR
//!   when set, else ~/.fde). The (user, repo) scope comes from `harness_core::scope::resolve(cwd)`
//!   of the repo the command runs in.
//! - the migration marker is "any entry directly under the legacy `<state>/targets/` whose name
//!   contains `migrat` (case-insensitive)"; the exact name is left to the implementer.
//! - migration is triggered by running the gate and `fde status` (not pinned to one of them).
//! - "logs": the fde ledgers that exist today live in the per-target dir (evidence.json,
//!   evidence.lock) plus root-level ledgers (stop-advisory.jsonl, log.jsonl). Only the
//!   per-target dir is observable here; a root-level log is not pinned (could not be provoked
//!   from the CLI), see test (2b), which pins that no per-target file stays in the legacy dir.
//! - push-grants / push.toml live under the ACCOUNT home `.fde`, which a test must not touch, so
//!   (4)/(5) are source scans.
//!
//! Does not prove: cross-repo gate behaviour (what a gate in repo B decides about a write into
//! repo A's registered target), concurrent migration, symlinked state dirs.
//! Run: `cargo test -p fde --test scoped_state_dbf69054_20261223`

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{
    code, parse_resolved, pretooluse_payload, run_fde, run_gate, show, write_spec, Engagement,
    TempPlace, TempRepo,
};
use harness_core::scope;
use harness_core::verdict::Determination;
use serde_json::json;

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

/// `<state>/<uid>/<repo-key>` for the repo containing `cwd`.
fn scoped(state: &Path, cwd: &Path) -> PathBuf {
    match scope::resolve(cwd) {
        Determination::Known(s) => scope::scoped_dir(state, &s),
        Determination::Undetermined(why) => {
            panic!("fixture: scope of {} undetermined: {why:?}", cwd.display())
        }
    }
}

fn key_of(cwd: &Path, state: &Path) -> String {
    let out = run_fde(cwd, state, &["resolve"]);
    parse_resolved(&out).1
}

/// A second repo + spec sharing the engagement's state dir.
struct Other {
    repo: TempRepo,
    _spec_dir: TempPlace,
    spec: PathBuf,
}

fn other() -> Other {
    let repo = TempRepo::new();
    let spec_dir = TempPlace::new("fde-spec-b-");
    let spec = write_spec(&spec_dir.path, "spec.toml", "fixture-b", REQS);
    Other {
        repo,
        _spec_dir: spec_dir,
        spec,
    }
}

#[test]
fn target_registered_in_repo_a_lives_under_scoped_dir_and_not_in_repo_b() {
    let a = Engagement::new(REQS);
    let b = other();
    let state = &a.state.path;
    a.begin();
    let out = run_fde(
        &b.repo.root,
        state,
        &["begin", "--spec", b.spec.to_str().unwrap()],
    );
    assert_eq!(code(&out), Some(0), "begin in B: {}", show(&out));

    let key_a = key_of(a.root(), state);
    let key_b = key_of(&b.repo.root, state);
    let dir_a = scoped(state, a.root());
    let dir_b = scoped(state, &b.repo.root);
    assert_ne!(dir_a, dir_b, "fixture: two repos must have two scopes");

    assert!(
        dir_a
            .join("targets")
            .join(&key_a)
            .join("registration.json")
            .is_file(),
        "A's registration must be at {}/targets/{key_a}/registration.json",
        dir_a.display()
    );
    assert!(
        dir_b
            .join("targets")
            .join(&key_b)
            .join("registration.json")
            .is_file(),
        "B's registration must be at {}/targets/{key_b}/registration.json",
        dir_b.display()
    );
    // not visible from the other repo's scope
    assert!(
        !dir_b.join("targets").join(&key_a).exists(),
        "A's target must not appear in B's scoped dir"
    );
    assert!(
        !dir_a.join("targets").join(&key_b).exists(),
        "B's target must not appear in A's scoped dir"
    );
    // and nothing is written to the legacy unscoped location
    assert!(
        !state.join("targets").join(&key_a).exists(),
        "a fresh registration must not use the legacy {}/targets/<key>",
        state.display()
    );
}

#[test]
fn evidence_for_a_target_lands_under_the_same_scoped_dir() {
    let e = Engagement::ratified(REQS);
    let state = &e.state.path;
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", "false"]);
    assert_eq!(code(&out), Some(0), "evidence red: {}", show(&out));

    let key = key_of(e.root(), state);
    let tdir = scoped(state, e.root()).join("targets").join(&key);
    assert!(
        tdir.join("evidence.json").is_file(),
        "evidence ledger must be at {}/evidence.json",
        tdir.display()
    );
    assert!(
        tdir.join("registration.json").is_file(),
        "registration must be beside the evidence"
    );
    // (2b) no per-target file (evidence, locks, ledgers) is left in the legacy dir
    assert!(
        !state.join("targets").join(&key).exists(),
        "no per-target file may be written under the legacy {}/targets/{key}",
        state.display()
    );
}

/// Seed the LEGACY layout as the pre-change code wrote it, independent of the implementation
/// under test: run the real binary against a throwaway state dir, locate the per-target dir by
/// name wherever it ended up, and copy its files into `<legacy_state>/targets/<key>/`.
fn seed_legacy(e: &Engagement, ratify: bool) -> (PathBuf, String) {
    let seed = TempPlace::new("fde-seed-");
    let out = run_fde(e.root(), &seed.path, &["begin", "--spec", e.spec_str()]);
    assert_eq!(code(&out), Some(0), "seed begin: {}", show(&out));
    if ratify {
        let out = run_fde(e.root(), &seed.path, &["ratify", "--spec", e.spec_str()]);
        assert_eq!(code(&out), Some(0), "seed ratify: {}", show(&out));
    }
    let key = key_of(e.root(), &seed.path);
    let src = find_dir_named(&seed.path, &key).expect("seed: per-target dir exists somewhere");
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
        "fixture: legacy registration seeded"
    );
    (legacy, key)
}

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

fn gate_write(e: &Engagement) -> std::process::Output {
    let target_file = e.root().join("new-file.txt");
    let p = pretooluse_payload(
        e.root(),
        "Write",
        json!({"file_path": target_file.to_str().unwrap(), "content": "x"}),
    );
    run_gate(e.root(), &e.state.path, p.as_bytes())
}

/// Guard (GREEN on main, must stay GREEN): a legacy-only unratified target still denies a write.
/// If the implementation scopes the lookup and forgets the legacy data, `targets.is_empty()` in
/// gate.rs turns this into allow (fail-open).
#[test]
fn legacy_only_unratified_target_still_denies_writes_fail_closed() {
    let e = Engagement::new(REQS);
    seed_legacy(&e, false);
    let out = gate_write(&e);
    assert_eq!(
        code(&out),
        Some(2),
        "a write into a legacy-registered, unratified target must stay denied: {}",
        show(&out)
    );
}

#[test]
fn legacy_targets_are_migrated_to_scoped_dir_original_kept_with_marker() {
    let e = Engagement::new(REQS);
    let (legacy, key) = seed_legacy(&e, true);
    let state = &e.state.path;

    // trigger: gate then status (either may perform the migration)
    let g = gate_write(&e);
    assert_ne!(code(&g), Some(1), "gate must not crash: {}", show(&g));
    let st = e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(0),
        "a legacy ratified target must still read as ratified after migration: {}",
        show(&st)
    );

    let tdir = scoped(state, e.root()).join("targets").join(&key);
    assert!(
        tdir.join("registration.json").is_file() && tdir.join("ratification.json").is_file(),
        "legacy registration + ratification must be copied to {}",
        tdir.display()
    );
    assert!(
        legacy.join("registration.json").is_file(),
        "the original legacy data must be left in place ({})",
        legacy.display()
    );
    let marked = fs::read_dir(state.join("targets"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|en| {
            en.file_name()
                .to_string_lossy()
                .to_lowercase()
                .contains("migrat")
        });
    assert!(
        marked,
        "a marker (entry named *migrat*) must sit directly under {}/targets",
        state.display()
    );
}

/// (4) push-grants and push.toml stay unscoped. They live under the account home `.fde`, which a
/// test must not touch, so this scans the sources: none of them may route through `scope`.
/// Reason a source scan is used: reading/writing the account home is denied for tests.
#[test]
fn push_grants_and_push_toml_are_not_scoped() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in [
        "gate/push_toml.rs",
        "ask.rs",
        "git_credential.rs",
        "gate/cd_out.rs",
    ] {
        let text = fs::read_to_string(src.join(f)).unwrap_or_else(|e| panic!("read {f}: {e}"));
        assert!(
            !text.contains("scoped_dir") && !text.contains("harness_core::scope"),
            "{f}: push-grants / push.toml must stay at the unscoped account path"
        );
    }
}

/// (5) push_delegate.rs:315 (`pw.join(".fde")`) and sandbox_profiles.rs:269
/// (`vec![real(state_dir)?, home.join(".fde")]`) hard-code `.fde` instead of resolving through the
/// state root. Source scan, because both sit behind account-home / sandbox environments a test
/// may not construct without touching the real ~/.fde.
#[test]
fn push_delegate_and_sandbox_profiles_do_not_hardcode_dot_fde() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let pd = fs::read_to_string(src.join("push_delegate.rs")).unwrap();
    let bad: Vec<&str> = pd
        .lines()
        .filter(|l| l.contains("pw.join(\".fde\")"))
        .collect();
    assert!(
        bad.is_empty(),
        "push_delegate.rs must not hard-code pw.join(\".fde\"): {bad:?}"
    );
    let sp = fs::read_to_string(src.join("sandbox_profiles.rs")).unwrap();
    let bad: Vec<&str> = sp
        .lines()
        .filter(|l| l.contains("home.join(\".fde\")") && !l.contains("real_home"))
        .collect();
    assert!(
        bad.is_empty(),
        "sandbox_profiles.rs must not hard-code home.join(\".fde\"): {bad:?}"
    );
}

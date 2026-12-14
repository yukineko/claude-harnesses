#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 (fde-multisession), in-process: only the claim holder may record
//! `fde evidence` for a claimed requirement.
//!
//! These call `record` directly instead of spawning `fde evidence`, because
//! the integration tests in `tests/multisession_evidence.rs` spawn it and
//! cannot run where sandbox-exec is nested (observed: fde's generated outer
//! profile is refused there with `sandbox_apply: Operation not permitted`,
//! preflight exit 71). For each `record` call the parent module's
//! `seam::SANDBOX_EXEC` (thread-local, `#[cfg(test)]` only) is pointed at a
//! pass-through script that drops `-p PROFILE` and execs the rest. So the
//! real `/usr/bin/sandbox-exec` is never spawned (neither the preflight nor
//! the CMD), and the CMD runs UNCONFINED: these tests do not exercise the
//! confinement, only the holder check that runs before it. The claims file
//! and the heartbeats are planted as files (layout:
//! `<state>/targets/<key>/claims.json`,
//! `<state>/targets/<key>/heartbeats/<session>`).
//!
//! Every refusal test asserts the reason text (so an unrelated exit 2 cannot
//! pass it), that the ledger bytes are unchanged, that the CMD never ran, and
//! has a control: the same fixture, with the holder, records.

use super::*;
use std::fs;
use std::sync::Mutex;
use tempfile::TempDir;

const VAR: &str = "CLAUDE_CODE_SESSION_ID";
/// The process environment is shared by all test threads.
static ENV: Mutex<()> = Mutex::new(());

fn git(dir: &Path, args: &[&str]) {
    let mut c = Command::new("git");
    harness_core::git_env::scrub(&mut c);
    let out = c.current_dir(dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn tmp(prefix: &str) -> (TempDir, PathBuf) {
    let d = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
    let p = d.path().canonicalize().unwrap();
    (d, p)
}

struct Fix {
    _dirs: Vec<TempDir>,
    /// Pass-through stand-in for sandbox-exec (see the module docs).
    passthrough: PathBuf,
    target: ResolvedTarget,
    state: PathBuf,
    markers: PathBuf,
}

/// A ratified target with requirements R1 and R2.
fn fix() -> Fix {
    let (rd, root) = tmp("fde-r3u-target-");
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.name", "fde-test"]);
    git(&root, &["config", "user.email", "fde-test@example.invalid"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    fs::write(root.join("README.md"), "fixture\n").unwrap();
    git(&root, &["add", "README.md"]);
    git(&root, &["commit", "-q", "-m", "initial"]);
    let (sd, state) = tmp("fde-r3u-state-");
    let (pd, spec_dir) = tmp("fde-r3u-spec-");
    let (md, markers) = tmp("fde-r3u-marker-");
    let (wd, wdir) = tmp("fde-r3u-wrap-");
    let passthrough = wdir.join("sandbox-exec-passthrough");
    fs::write(&passthrough, "#!/bin/sh\nshift 2\nexec \"$@\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&passthrough, fs::Permissions::from_mode(0o755)).unwrap();
    }
    // ratify::begin reads the session id: hold the env lock and set it here.
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var(VAR, "sess-fixture");
    let spec = spec_dir.join("spec.toml");
    fs::write(
        &spec,
        "[spec]\nid = \"unit\"\n\n[[requirement]]\nid = \"R1\"\nstatement = \"s\"\n\n[[requirement]]\nid = \"R2\"\nstatement = \"t\"\n",
    )
    .unwrap();
    let target = match crate::target::resolve(Some(&root), &root) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => panic!("resolve: {}", why.as_str()),
    };
    assert!(matches!(
        ratify::begin(&target, &spec, &state),
        Verdict::Clean(_)
    ));
    assert!(matches!(
        ratify::ratify(&target, Some(&spec), &state),
        Verdict::Clean(_)
    ));
    std::env::remove_var(VAR);
    Fix {
        _dirs: vec![rd, sd, pd, md, wd],
        passthrough,
        target,
        state,
        markers,
    }
}

impl Fix {
    fn tdir(&self) -> PathBuf {
        state::target_dir(&self.state, &self.target.state_key)
    }
    fn ledger(&self) -> Option<Vec<u8>> {
        fs::read(ledger_path(&self.target, &self.state)).ok()
    }
    /// CMD: touch the marker (CARGO_TARGET_DIR is writable in the sandbox),
    /// then succeed iff the `go` flag file exists. The same string is used
    /// for RED and GREEN, as a GREEN must repeat the RED command.
    fn cmd(&self) -> String {
        format!(
            "touch \"$CARGO_TARGET_DIR/ran\"; test -e '{}'",
            self.markers.join("go").display()
        )
    }
    fn set_go(&self, on: bool) {
        let p = self.markers.join("go");
        if on {
            fs::write(p, "").unwrap();
        } else {
            let _ = fs::remove_file(p);
        }
    }
    fn ran(&self) -> bool {
        self.markers.join("ran").exists()
    }
    fn clear(&self) {
        let _ = fs::remove_file(self.markers.join("ran"));
    }
    fn plant_claim(&self, req: &str, holder: &str) {
        fs::create_dir_all(self.tdir()).unwrap();
        let body = format!(
            "{{\"schema\":1,\"claims\":{{\"{req}\":{{\"session\":\"{holder}\",\"claimed_at\":{}}}}}}}",
            now()
        );
        fs::write(self.tdir().join("claims.json"), body).unwrap();
        self.heartbeat(holder);
    }
    fn heartbeat(&self, session: &str) {
        let d = self.tdir().join("heartbeats");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(session), now().to_string()).unwrap();
    }
    /// Record `kind` for `req` as `session` (`None` = variable removed).
    fn rec(&self, session: Option<&str>, kind: Kind, req: &str) -> Verdict {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        match session {
            Some(s) => std::env::set_var(VAR, s),
            None => std::env::remove_var(VAR),
        }
        std::env::set_var("CARGO_TARGET_DIR", &self.markers);
        seam::SANDBOX_EXEC.with(|c| *c.borrow_mut() = Some(self.passthrough.clone()));
        let v = record(
            kind,
            req,
            &self.cmd(),
            &self.target,
            &self.state,
            None,
            None,
        );
        seam::SANDBOX_EXEC.with(|c| *c.borrow_mut() = None);
        std::env::remove_var("CARGO_TARGET_DIR");
        std::env::remove_var(VAR);
        v
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A violation (exit 1) whose text contains `needle`; nothing recorded, the
/// CMD never ran.
fn assert_violation(f: &Fix, v: &Verdict, before: &Option<Vec<u8>>, needle: &str, what: &str) {
    match v {
        Verdict::Violation(why) => {
            assert!(why.as_str().contains(needle), "{what}: {}", why.as_str())
        }
        other => panic!("{what}: expected Violation, got {other:?}"),
    }
    assert_eq!(&f.ledger(), before, "{what}: ledger must be unchanged");
    assert!(!f.ran(), "{what}: the refused CMD must never run");
}

/// An undetermined verdict (exit 2) whose text contains `needle`.
fn assert_undetermined(f: &Fix, v: &Verdict, before: &Option<Vec<u8>>, needle: &str, what: &str) {
    match v {
        Verdict::Undetermined(why) => {
            assert!(why.as_str().contains(needle), "{what}: {}", why.as_str())
        }
        other => panic!("{what}: expected Undetermined, got {other:?}"),
    }
    assert_eq!(&f.ledger(), before, "{what}: ledger must be unchanged");
    assert!(!f.ran(), "{what}: the refused CMD must never run");
}

fn assert_recorded(f: &Fix, v: &Verdict, before: &Option<Vec<u8>>, what: &str) {
    assert!(matches!(v, Verdict::Clean(_)), "{what}: {v:?}");
    assert!(f.ran(), "{what}: CMD must run");
    assert_ne!(&f.ledger(), before, "{what}: must be recorded");
}

#[test]
fn ms_r3_other_session_red_is_refused_naming_the_holder() {
    let f = fix();
    f.plant_claim("R1", "sess-a");
    let before = f.ledger();
    let v = f.rec(Some("sess-b"), Kind::Red, "R1");
    assert_violation(&f, &v, &before, "sess-a", "red by non-holder");
    // control: the holder records on the same fixture
    let v = f.rec(Some("sess-a"), Kind::Red, "R1");
    assert_recorded(&f, &v, &before, "red by holder");
}

#[test]
fn ms_r3_other_session_green_is_refused_naming_the_holder() {
    let f = fix();
    f.plant_claim("R1", "sess-a");
    // a RED by the holder first, so GREEN is otherwise acceptable
    assert!(matches!(
        f.rec(Some("sess-a"), Kind::Red, "R1"),
        Verdict::Clean(_)
    ));
    f.clear();
    f.set_go(true);
    let before = f.ledger();
    let v = f.rec(Some("sess-b"), Kind::Green, "R1");
    assert_violation(&f, &v, &before, "sess-a", "green by non-holder");
    // control
    let v = f.rec(Some("sess-a"), Kind::Green, "R1");
    assert_recorded(&f, &v, &before, "green by holder");
}

#[test]
fn ms_r3_other_session_pass_is_refused_naming_the_holder() {
    let f = fix();
    f.plant_claim("R1", "sess-a");
    f.set_go(true);
    let before = f.ledger();
    let v = f.rec(Some("sess-b"), Kind::Pass, "R1");
    assert_violation(&f, &v, &before, "sess-a", "pass by non-holder");
    let v = f.rec(Some("sess-a"), Kind::Pass, "R1");
    assert_recorded(&f, &v, &before, "pass by holder");
}

#[test]
fn ms_r3_unclaimed_requirement_records_for_any_session() {
    let f = fix();
    f.plant_claim("R1", "sess-a");
    let before = f.ledger();
    let v = f.rec(Some("sess-b"), Kind::Red, "R2");
    assert_recorded(&f, &v, &before, "R2 is unclaimed");
}

#[test]
fn ms_r3_missing_or_blank_session_with_claims_is_undetermined() {
    let f = fix();
    f.plant_claim("R1", "sess-a");
    let before = f.ledger();
    let v = f.rec(None, Kind::Red, "R1");
    assert_undetermined(&f, &v, &before, "holder check cannot be made", "no session");
    let v = f.rec(Some("  "), Kind::Red, "R1");
    assert_undetermined(
        &f,
        &v,
        &before,
        "holder check cannot be made",
        "blank session",
    );
    // control: with a session id the holder records
    let v = f.rec(Some("sess-a"), Kind::Red, "R1");
    assert_recorded(&f, &v, &before, "holder with id");
}

#[test]
fn ms_r3_unreadable_claims_file_is_undetermined() {
    let f = fix();
    // a directory where claims.json should be: unreadable as a file
    fs::create_dir_all(f.tdir().join("claims.json")).unwrap();
    let before = f.ledger();
    let v = f.rec(Some("sess-a"), Kind::Red, "R1");
    assert_undetermined(&f, &v, &before, "claims file cannot be read", "unreadable");
    // control: the same fixture without the obstruction records
    fs::remove_dir(f.tdir().join("claims.json")).unwrap();
    let v = f.rec(Some("sess-a"), Kind::Red, "R1");
    assert_recorded(&f, &v, &before, "claims file removed");
}

#[test]
fn ms_r3_no_claims_records_without_a_session_id() {
    let f = fix();
    assert!(!f.tdir().join("claims.json").exists(), "premise");
    let before = f.ledger();
    let v = f.rec(None, Kind::Red, "R1");
    assert_recorded(&f, &v, &before, "no claims, no session id");
}

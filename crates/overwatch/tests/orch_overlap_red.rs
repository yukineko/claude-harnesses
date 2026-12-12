#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(orch-overlap) OV1: `overwatch begin` must REFUSE a declared --scope that
//! overlaps a live peer lease's declared scope (today it only warns in
//! `scope_overlap`, so two drivers can take items touching the same files).
//!
//! Contract fixed here:
//! - both sides declare a scope AND the scopes overlap (lease.rs `scopes_overlap`
//!   == Known(true)) AND the peer lease is live -> exit non-zero, NO lease
//!   created for the new key, stdout/stderr names the peer lease key.
//! - disjoint declared scopes -> allowed (exit 0, lease created).
//! - either side without a declared scope (Undetermined) -> unchanged advisory
//!   behaviour: exit 0, lease created.
//! - `--allow-overlap` (explicit override flag on `begin`): the overlapping
//!   begin succeeds, the lease is created, and the override is recorded: the
//!   begin JSON output keeps listing the peer under `scope_overlap` and carries
//!   `"overlap_override": true`.

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_overwatch");

struct Sb {
    _t: TempDir,
    home: PathBuf,
    proj: PathBuf,
}

impl Sb {
    fn new() -> Sb {
        let t = TempDir::new().unwrap();
        let home = t.path().join("home");
        let proj = t.path().join("proj");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&proj).unwrap();
        let st = harness_core::git_env::scrub(&mut Command::new("git"))
            .current_dir(&proj)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(st.success(), "fixture: git init failed");
        Sb { _t: t, home, proj }
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut c = Command::new(BIN);
        harness_core::git_env::scrub(&mut c);
        c.current_dir(&self.proj)
            .env("HOME", &self.home)
            .env("PATH", "/usr/bin:/bin")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("OVERWATCH_RUN_ID")
            .env_remove("OVERWATCH_DUP_THRESHOLD")
            .stdin(Stdio::null())
            .args(args);
        c.output().unwrap()
    }

    fn begin(
        &self,
        key: &str,
        session: &str,
        title: &str,
        scope: Option<&str>,
        extra: &[&str],
    ) -> Output {
        let mut a = vec![
            "begin",
            "--key",
            key,
            "--title",
            title,
            "--session",
            session,
        ];
        if let Some(s) = scope {
            a.push("--scope");
            a.push(s);
        }
        a.extend_from_slice(extra);
        self.run(&a)
    }

    /// True when `session` holds a lease (`overwatch lease` exits 0 only then).
    fn has_lease(&self, session: &str) -> bool {
        self.run(&["lease", "--session", session, "--json"])
            .status
            .success()
    }
}

fn text(o: &Output) -> String {
    format!(
        "status={:?}\nstdout={}\nstderr={}",
        o.status,
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn seeded() -> Sb {
    let sb = Sb::new();
    let o = sb.begin("peer", "PEER", "alpha one", Some("crates/a/**"), &[]);
    assert!(o.status.success(), "fixture peer begin: {}", text(&o));
    sb
}

#[test]
#[ignore = "RED(orch-overlap): begin only warns on declared-scope overlap; must refuse"]
fn ov1_overlapping_declared_scope_refused() {
    let sb = seeded();
    let o = sb.begin("me", "ME", "zulu two", Some("crates/a/src/**"), &[]);
    assert!(!o.status.success(), "overlap must be refused: {}", text(&o));
    assert!(
        text(&o).contains("peer"),
        "refusal must name the other lease key: {}",
        text(&o)
    );
    assert!(
        !sb.has_lease("ME"),
        "refused begin must not create a lease: {}",
        text(&o)
    );
}

#[test]
#[ignore = "RED(orch-overlap): control; only meaningful once refusal exists (guards over-refusal)"]
fn ov1_control_disjoint_declared_scope_allowed() {
    let sb = seeded();
    let o = sb.begin("me", "ME", "zulu two", Some("docs/**"), &[]);
    assert!(o.status.success(), "disjoint must be allowed: {}", text(&o));
    assert!(sb.has_lease("ME"));
}

#[test]
#[ignore = "RED(orch-overlap): control; only meaningful once refusal exists (guards over-refusal)"]
fn ov1_control_new_side_without_scope_stays_advisory() {
    let sb = seeded();
    let o = sb.begin("me", "ME", "zulu two", None, &[]);
    assert!(
        o.status.success(),
        "undeclared scope stays advisory: {}",
        text(&o)
    );
    assert!(sb.has_lease("ME"));
}

#[test]
#[ignore = "RED(orch-overlap): control; only meaningful once refusal exists (guards over-refusal)"]
fn ov1_control_peer_without_scope_stays_advisory() {
    let sb = Sb::new();
    let o = sb.begin("peer", "PEER", "alpha one", None, &[]);
    assert!(o.status.success(), "{}", text(&o));
    let o = sb.begin("me", "ME", "zulu two", Some("crates/a/src/**"), &[]);
    assert!(
        o.status.success(),
        "peer undeclared stays advisory: {}",
        text(&o)
    );
    assert!(sb.has_lease("ME"));
}

#[test]
#[ignore = "RED(orch-overlap): --allow-overlap flag does not exist yet"]
fn ov1_allow_overlap_override_succeeds_and_is_recorded() {
    let sb = seeded();
    let o = sb.begin(
        "me",
        "ME",
        "zulu two",
        Some("crates/a/src/**"),
        &["--allow-overlap"],
    );
    assert!(o.status.success(), "override must allow: {}", text(&o));
    assert!(sb.has_lease("ME"), "override must create the lease");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!("begin stdout must be JSON ({e}): {}", text(&o));
    });
    assert_eq!(v["overlap_override"], Value::Bool(true), "{v}");
    assert_eq!(v["scope_overlap"][0]["key"], "peer", "{v}");
}

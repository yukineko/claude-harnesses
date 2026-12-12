#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(orch-overlap-norm): `overwatch begin` overlap refusal must compare
//! NORMALIZED scopes. Today lease.rs compares raw text (`starts_with`), so a
//! spelling variant of a peer's scope slips through (`./crates/a` vs
//! `crates/a` exits 0 and creates the lease with `"scope_overlap":[]`).
//!
//! Contract fixed here (peer lease declares `crates/a`):
//! - `./crates/a`, `crates/./a`, `crates/b/../a`, the absolute path of
//!   `<repo>/crates/a`, and the brace glob `crates/{a,b}` all overlap it ->
//!   refused (non-zero, no lease for the new key, names the peer key).
//! - a scope that cannot be normalized (`../outside`, an absolute path outside
//!   the repo) is undeterminable -> restrictive (CLAUDE.md section 3): refused,
//!   no lease, message says it could not be normalized.
//! - controls: `./crates/ab` and `crates/b` are disjoint from `crates/a` ->
//!   allowed (exit 0, lease created).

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
        let proj = proj.canonicalize().unwrap();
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

    fn begin(&self, key: &str, session: &str, title: &str, scope: &str) -> Output {
        self.run(&[
            "begin",
            "--key",
            key,
            "--title",
            title,
            "--session",
            session,
            "--scope",
            scope,
        ])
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
    let o = sb.begin("peer", "PEER", "alpha one", "crates/a");
    assert!(o.status.success(), "fixture peer begin: {}", text(&o));
    sb
}

fn assert_refused_overlap(scope: &str) {
    let sb = seeded();
    let o = sb.begin("me", "ME", "zulu two", scope);
    assert!(
        !o.status.success(),
        "scope {scope:?} overlaps peer crates/a and must be refused: {}",
        text(&o)
    );
    assert!(
        text(&o).contains("peer"),
        "refusal must name the peer lease key: {}",
        text(&o)
    );
    assert!(
        !sb.has_lease("ME"),
        "refused begin must not create a lease: {}",
        text(&o)
    );
}

fn assert_refused_unnormalizable(scope: &str) {
    let sb = seeded();
    let o = sb.begin("me", "ME", "zulu two", scope);
    assert!(
        !o.status.success(),
        "un-normalizable scope {scope:?} must be refused: {}",
        text(&o)
    );
    assert!(
        text(&o).contains("normaliz"),
        "refusal must say the scope could not be normalized: {}",
        text(&o)
    );
    assert!(
        !sb.has_lease("ME"),
        "refused begin must not create a lease: {}",
        text(&o)
    );
}

fn assert_allowed(scope: &str) {
    let sb = seeded();
    let o = sb.begin("me", "ME", "zulu two", scope);
    assert!(
        o.status.success(),
        "disjoint scope {scope:?} must be allowed: {}",
        text(&o)
    );
    assert!(sb.has_lease("ME"), "allowed begin must create the lease");
}

#[test]
#[ignore = "RED(orch-overlap-norm): leading ./ not stripped; ./crates/a vs crates/a is not seen as overlap"]
fn norm_dot_slash_prefix_refused() {
    assert_refused_overlap("./crates/a");
}

#[test]
#[ignore = "RED(orch-overlap-norm): inner ./ segment not collapsed"]
fn norm_inner_dot_segment_refused() {
    assert_refused_overlap("crates/./a");
}

#[test]
#[ignore = "RED(orch-overlap-norm): .. segment not resolved"]
fn norm_dotdot_segment_refused() {
    assert_refused_overlap("crates/b/../a");
}

#[test]
#[ignore = "RED(orch-overlap-norm): absolute path inside the repo not made repo-relative"]
fn norm_absolute_path_inside_repo_refused() {
    let sb = seeded();
    let abs = sb.proj.join("crates/a");
    let abs = abs.to_str().unwrap().to_string();
    let o = sb.begin("me", "ME", "zulu two", &abs);
    assert!(
        !o.status.success(),
        "absolute scope {abs:?} overlaps peer crates/a and must be refused: {}",
        text(&o)
    );
    assert!(
        text(&o).contains("peer"),
        "refusal must name the peer lease key: {}",
        text(&o)
    );
    assert!(
        !sb.has_lease("ME"),
        "refused begin must not create a lease: {}",
        text(&o)
    );
}

#[test]
#[ignore = "RED(orch-overlap-norm): brace glob crates/{a,b} not expanded"]
fn norm_brace_glob_refused() {
    assert_refused_overlap("crates/{a,b}");
}

#[test]
#[ignore = "RED(orch-overlap-norm): ../outside escapes the repo; undeterminable must be refused"]
fn norm_escaping_dotdot_scope_refused_as_unnormalizable() {
    assert_refused_unnormalizable("../outside");
}

#[test]
#[ignore = "RED(orch-overlap-norm): absolute path outside the repo; undeterminable must be refused"]
fn norm_absolute_path_outside_repo_refused_as_unnormalizable() {
    assert_refused_unnormalizable("/etc/outside");
}

#[test]
fn norm_control_dot_slash_sibling_prefix_allowed() {
    assert_allowed("./crates/ab");
}

#[test]
fn norm_control_disjoint_sibling_allowed() {
    assert_allowed("crates/b");
}

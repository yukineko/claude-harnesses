// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! RED regression test (backlog, fde-multisession known gap, written by the
//! test author, not the implementer: CLAUDE.md 2(a)).
//! Run: `cargo test -p fde --test backlog_20261213_begin_overwrites_owner`.
//!
//! Known gap recorded in the commit message of 297de37f9 (R4):
//! "begin on an already-registered target overwrites owner.json".
//!
//! Contract fixed here: a target already registered by session A and owned by
//! A (owner.json) must not be taken over by `fde begin` from another session B.
//! B's begin exits non-zero and owner.json still names A. (Ownership moves
//! only through `fde run handover`.) A's own re-begin keeps working (control).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{code, fde_bin, parse_resolved, show, spec_toml, Engagement, TempPlace};
use serde_json::Value;

const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";
const MASTER_VAR: &str = "SESSION_MASTER_HOME";

fn fde_as(cwd: &Path, state: &Path, master_home: &Path, session: &str, args: &[&str]) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .args(args)
        .env("FDE_STATE_DIR", state)
        .env(MASTER_VAR, master_home)
        .env(SESSION_VAR, session);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.output().expect("spawn fde")
}

struct B {
    e: Engagement,
    master_home: TempPlace,
}

impl B {
    fn new() -> B {
        let e = Engagement::new(&[("R1", "first")]);
        fs::write(&e.spec, spec_toml("ms-begin-owner", &[("R1", "first")])).unwrap();
        B {
            e,
            master_home: TempPlace::new("fde-ms-bo-master-"),
        }
    }
    fn begin(&self, session: &str) -> Output {
        fde_as(
            self.e.root(),
            &self.e.state.path,
            &self.master_home.path,
            session,
            &["begin", "--spec", self.e.spec_str()],
        )
    }
    fn dir(&self) -> PathBuf {
        let o = fde_as(
            self.e.root(),
            &self.e.state.path,
            &self.master_home.path,
            "sess-a",
            &["resolve"],
        );
        self.e.state.path.join("targets").join(parse_resolved(&o).1)
    }
    fn owner(&self) -> Value {
        serde_json::from_slice(&fs::read(self.dir().join("owner.json")).expect("owner.json"))
            .expect("owner.json parses")
    }
}

#[test]
#[ignore = "RED(d99cf306): begin from another session takes over a registered owner"]
fn begin_from_another_session_does_not_take_over_a_registered_owner() {
    let b = B::new();
    let a = b.begin("sess-a");
    assert_eq!(code(&a), Some(0), "A's begin: {}", show(&a));
    assert_eq!(b.owner()["owner"], "sess-a");

    let other = b.begin("sess-b");
    assert_ne!(
        code(&other),
        Some(0),
        "B's begin on a target owned by A must be refused: {}",
        show(&other)
    );
    assert_eq!(
        b.owner()["owner"],
        "sess-a",
        "owner.json must still name A after B's refused begin"
    );
}

#[test]
fn control_the_owner_may_begin_again() {
    let b = B::new();
    assert_eq!(code(&b.begin("sess-a")), Some(0));
    let again = b.begin("sess-a");
    assert_eq!(code(&again), Some(0), "A's re-begin: {}", show(&again));
    assert_eq!(b.owner()["owner"], "sess-a");
}

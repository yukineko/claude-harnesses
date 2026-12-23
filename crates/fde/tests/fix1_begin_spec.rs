// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-fix1: `fde begin [TARGET] --spec FILE` checks the spec
//! before it registers anything. Run: `cargo test -p fde --test fix1_begin_spec`.
//!
//! A refusal is exit 2 (undetermined; exit 1 stays the existing "spec
//! missing / not a file / inside the target"), says why on stderr, and leaves
//! the state dir byte-identical. Each refusal sits beside the good spec that
//! is accepted (a begin that refuses everything fails the positive tests).
//!
//! Controls (pass before the implementation): a good spec registers and the
//! downstream commands behave as the spec says; a missing spec and a spec
//! inside the target are still exit 1; the three downstream readers really
//! reject the specs listed (reached by swapping the file after begin, spec A11).
//!
//! Readings: after a good begin, plain `fde ratify` exits 0 and
//! `fde evidence verify` exits 1 (no evidence), never 2. The stderr of a
//! refusal must be non-empty, mention the spec, and name the offending thing
//! where the spec text has one (`R 1`, `blocking`, `statement`, the duplicate id).
//! Not tested: the 0.1.91 baseline "begin exits 0 for these specs" (it is the
//! behaviour being removed, so it cannot be a control that survives).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{
    code, parse_resolved, run_fde, show, snapshot_files, stderr, Engagement, TempPlace, TempRepo,
};

const GOOD: &str = "[spec]\nid = \"good\"\ntitle = \"t\"\n\n[[requirement]]\nid = \"R1\"\nstatement = \"first\"\nacceptance = [\"a\"]\n";

fn req(id: &str) -> String {
    format!("\n[[requirement]]\nid = \"{id}\"\nstatement = \"s\"\nacceptance = [\"a\"]\n")
}

/// (label, bytes, a word the stderr must contain besides "spec")
fn bad_specs() -> Vec<(&'static str, Vec<u8>, Option<&'static str>)> {
    let head = "[spec]\nid = \"x\"\ntitle = \"t\"\n";
    vec![
        ("not TOML", b"this = = is [[[ not toml".to_vec(), None),
        ("not UTF-8", vec![0xff, 0xfe, 0xfd, 0x80], None),
        (
            "no [spec] id",
            format!("[spec]\ntitle = \"t\"\n{}", req("R1")).into_bytes(),
            None,
        ),
        (
            "duplicate requirement id",
            format!("{head}{}{}", req("R1"), req("R1")).into_bytes(),
            Some("R1"),
        ),
        (
            "empty requirement id",
            format!("{head}{}", req("")).into_bytes(),
            None,
        ),
        (
            "requirement id `R 1`",
            format!("{head}{}", req("R 1")).into_bytes(),
            Some("R 1"),
        ),
        (
            "neither requirement nor assumption",
            head.as_bytes().to_vec(),
            None,
        ),
        (
            "assumption without statement",
            format!("{head}{}\n[[assumption]]\nbasis = \"b\"\nreversible = true\nblocking = false\n", req("R1")).into_bytes(),
            Some("statement"),
        ),
        (
            "assumption without blocking",
            format!("{head}{}\n[[assumption]]\nstatement = \"s\"\nbasis = \"b\"\nreversible = true\n", req("R1")).into_bytes(),
            Some("blocking"),
        ),
        (
            "assumption with a string blocking",
            format!("{head}{}\n[[assumption]]\nstatement = \"s\"\nbasis = \"b\"\nreversible = true\nblocking = \"no\"\n", req("R1")).into_bytes(),
            Some("blocking"),
        ),
    ]
}

struct Fx {
    repo: TempRepo,
    state: TempPlace,
    spec_dir: TempPlace,
}

impl Fx {
    fn new() -> Fx {
        Fx {
            repo: TempRepo::new(),
            state: TempPlace::new("fde-state-"),
            spec_dir: TempPlace::new("fde-spec-"),
        }
    }
    fn spec(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.spec_dir.path.join(name);
        fs::write(&p, bytes).unwrap();
        p
    }
    fn begin(&self, spec: &Path) -> std::process::Output {
        run_fde(
            &self.repo.root,
            &self.state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        )
    }
    fn fde(&self, args: &[&str]) -> std::process::Output {
        run_fde(&self.repo.root, &self.state.path, args)
    }
}

// ------------------------------------------------------------ positive + controls

#[test]
fn good_spec_registers_and_downstream_reads_it() {
    let f = Fx::new();
    let spec = f.spec("good.toml", GOOD.as_bytes());
    let b = f.begin(&spec);
    assert_eq!(code(&b), Some(0), "good spec: begin: {}", show(&b));
    assert!(
        snapshot_files(&f.state.path)
            .keys()
            .any(|k| k.ends_with("registration.json")),
        "registered"
    );
    let r = f.fde(&["ratify"]);
    assert_eq!(code(&r), Some(0), "plain ratify: {}", show(&r));
    let v = f.fde(&["evidence", "verify"]);
    assert_eq!(
        code(&v),
        Some(1),
        "verify: no evidence is exit 1, not a spec read failure (2): {}",
        show(&v)
    );
}

#[test]
fn existing_exit_1_refusals_stay_exit_1() {
    let f = Fx::new();
    let missing = f.spec_dir.path.join("nope.toml");
    let m = f.begin(&missing);
    assert_eq!(code(&m), Some(1), "missing spec stays exit 1: {}", show(&m));
    let inside = f.repo.root.join("spec.toml");
    fs::write(&inside, GOOD).unwrap();
    let i = f.begin(&inside);
    assert_eq!(
        code(&i),
        Some(1),
        "spec inside the target stays exit 1: {}",
        show(&i)
    );
    assert!(
        snapshot_files(&f.state.path).is_empty(),
        "nothing registered"
    );
}

#[test]
fn downstream_readers_reject_the_unparseable_duplicate_and_idless_specs() {
    // Control (A11 route): begin a good spec, swap the file, ratify, verify.
    for (label, bytes, _) in bad_specs()
        .into_iter()
        .filter(|(l, _, _)| matches!(*l, "not TOML" | "no [spec] id" | "duplicate requirement id"))
    {
        let f = Fx::new();
        let spec = f.spec("s.toml", GOOD.as_bytes());
        assert_eq!(
            code(&f.begin(&spec)),
            Some(0),
            "premise: begin the good spec"
        );
        fs::write(&spec, &bytes).unwrap();
        let r = f.fde(&["ratify"]);
        assert_eq!(
            code(&r),
            Some(0),
            "{label}: plain ratify hashes the swapped file: {}",
            show(&r)
        );
        let v = f.fde(&["evidence", "verify"]);
        assert_eq!(
            code(&v),
            Some(2),
            "{label}: downstream verify rejects it: {}",
            show(&v)
        );
    }
}

// ------------------------------------------------------------ the new behaviour

#[test]
fn every_rejected_spec_is_exit_2_with_a_reason_and_registers_nothing() {
    let mut problems = Vec::new();
    for (label, bytes, word) in bad_specs() {
        let f = Fx::new();
        let good = f.spec("good.toml", GOOD.as_bytes());
        let bad = f.spec("bad.toml", &bytes);
        let before = snapshot_files(&f.state.path);
        let out = f.begin(&bad);
        let err = stderr(&out);
        if code(&out) != Some(2) {
            problems.push(format!(
                "{label}: begin must exit 2, got {:?}: {}",
                code(&out),
                show(&out)
            ));
        }
        if err.trim().is_empty() || !err.to_lowercase().contains("spec") {
            problems.push(format!(
                "{label}: stderr must give a reason that mentions the spec: {err:?}"
            ));
        }
        if let Some(w) = word {
            if !err.contains(w) {
                problems.push(format!("{label}: stderr must name {w:?}: {err:?}"));
            }
        }
        if snapshot_files(&f.state.path) != before {
            problems.push(format!(
                "{label}: the state dir changed (something was registered)"
            ));
        }
        // positive twin in the same fixture: the good spec registers.
        let g = f.begin(&good);
        if code(&g) != Some(0) {
            problems.push(format!(
                "{label}: positive twin: the good spec must register: {}",
                show(&g)
            ));
        }
    }
    common_assert(problems);
}

fn common_assert(problems: Vec<String>) {
    assert!(
        problems.is_empty(),
        "{} problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn rejected_specs_leave_a_registered_and_ratified_target_untouched() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let (_, k) = parse_resolved(&e.fde(&["resolve"]));
    let key = crate::common::target_dir_of(&e.state.path, k);
    let reg = fs::read(key.join("registration.json")).unwrap();
    let rat = fs::read(key.join("ratification.json")).unwrap();
    let before = snapshot_files(&e.state.path);
    let work = TempPlace::new("fde-bad-");
    let mut problems = Vec::new();
    for (label, bytes, _) in bad_specs() {
        let bad = work.path.join("bad.toml");
        fs::write(&bad, &bytes).unwrap();
        let out = e.fde(&["begin", "--spec", bad.to_str().unwrap()]);
        if code(&out) != Some(2) {
            problems.push(format!(
                "{label}: begin must exit 2, got {:?}: {}",
                code(&out),
                show(&out)
            ));
        }
        if fs::read(key.join("registration.json")).ok().as_ref() != Some(&reg) {
            problems.push(format!("{label}: registration.json changed"));
        }
        if fs::read(key.join("ratification.json")).ok().as_ref() != Some(&rat) {
            problems.push(format!("{label}: ratification.json changed"));
        }
        let st = e.fde(&["status"]);
        if code(&st) != Some(0) {
            problems.push(format!("{label}: status must stay exit 0: {}", show(&st)));
        }
        if snapshot_files(&e.state.path) != before {
            problems.push(format!("{label}: the state dir changed"));
        }
    }
    common_assert(problems);
}

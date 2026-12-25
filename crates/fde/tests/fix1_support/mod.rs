// Shared fixture for the fde-fix1 tests (spec fde-fix1, A9). Integration-test
// helper: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! A registered target in a LINKED worktree (so the default is the delegated
//! ratification), its state dir in a temp dir (`FDE_STATE_DIR`, never
//! `~/.fde`), a spec outside the target, and gate helpers that feed a real
//! PreToolUse payload to `fde gate`. A test file declares
//! `mod common; mod fix1_support;`.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use crate::common::{
    code, git, parse_resolved, pretooluse_payload, run_fde, run_gate, show, spec_toml, stdout,
    TempPlace, TempRepo,
};

pub const ASSUMPTIONS: &str = "
[[assumption]]
id = \"A1\"
statement = \"input is UTF-8\"
basis = \"README says so\"
reversible = true
blocking = false
";

/// A good spec for `begin`: one requirement with statement and acceptance, one assumption.
pub fn good_spec_text() -> String {
    format!(
        "{}{ASSUMPTIONS}",
        spec_toml("fix1-fixture", &[("R1", "first")])
    )
}

pub struct Reg {
    /// The target working tree (linked worktree; cwd of `fde` unless stated).
    pub wt: PathBuf,
    pub state: PathBuf,
    pub spec: PathBuf,
    pub key: String,
    /// Scratch dir outside target and state (verdicts, transcripts, flags).
    pub work: PathBuf,
    keep: RefCell<Vec<Box<dyn std::any::Any>>>,
}

pub fn linked_worktree(branch: &str) -> (TempRepo, TempPlace, PathBuf) {
    let main = TempRepo::new();
    let holder = TempPlace::new("fde-wt-");
    let wt = holder.path.join("wt");
    git(
        &main.root,
        &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap()],
    );
    let wt = wt.canonicalize().unwrap();
    (main, holder, wt)
}

impl Reg {
    /// Registered (begin done), unratified, no target.toml (= delegated).
    pub fn new() -> Reg {
        let (main, holder, wt) = linked_worktree("fix1-wt");
        let state = TempPlace::new("fde-state-");
        let work = TempPlace::new("fde-work-");
        let spec = work.path.join("spec.toml");
        fs::write(&spec, good_spec_text()).unwrap();
        let out = run_fde(
            &wt,
            &state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "premise: begin: {}", show(&out));
        let (_, key) = parse_resolved(&run_fde(&wt, &state.path, &["resolve"]));
        // N11: a session that has run the gate has left this marker.
        fs::create_dir_all(state.path.join("gate-seen")).unwrap();
        fs::write(
            state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        Reg {
            wt,
            state: state.path.clone(),
            spec,
            key,
            work: work.path.clone(),
            keep: RefCell::new(vec![
                Box::new(main),
                Box::new(holder),
                Box::new(state),
                Box::new(work),
            ]),
        }
    }

    pub fn fde(&self, args: &[&str]) -> Output {
        run_fde(&self.wt, &self.state, args)
    }
    pub fn fde_in(&self, cwd: &Path, args: &[&str]) -> Output {
        run_fde(cwd, &self.state, args)
    }
    pub fn target_dir(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state, &self.key)
    }
    pub fn set_config(&self, text: &str) {
        fs::create_dir_all(self.target_dir()).unwrap();
        fs::write(self.target_dir().join("target.toml"), text).unwrap();
    }
    /// A fresh empty directory outside the target and the state dir.
    pub fn outside(&self) -> PathBuf {
        let p = TempPlace::new("fde-outside-");
        let path = p.path.clone();
        self.keep.borrow_mut().push(Box::new(p));
        path
    }
    /// A second registered target (own repo and worktree) in the SAME state dir.
    /// Returns (worktree, state key). `human` writes `ratify = "human"`.
    pub fn add_target(&self, human: bool) -> (PathBuf, String) {
        let (main, holder, wt) = linked_worktree("fix1-other");
        let spec = self
            .work
            .join(format!("other-spec-{}.toml", self.keep.borrow().len()));
        fs::write(&spec, good_spec_text()).unwrap();
        let out = run_fde(
            &wt,
            &self.state,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(
            code(&out),
            Some(0),
            "premise: begin (second): {}",
            show(&out)
        );
        let (_, key) = parse_resolved(&run_fde(&wt, &self.state, &["resolve"]));
        if human {
            let dir = crate::common::target_dir_of(&self.state, &key);
            fs::write(dir.join("target.toml"), "ratify = \"human\"\n").unwrap();
        }
        self.keep.borrow_mut().push(Box::new(main));
        self.keep.borrow_mut().push(Box::new(holder));
        (wt, key)
    }

    /// A good delegated verdict file; returns its path.
    pub fn verdict(&self) -> PathBuf {
        let v = json!({
            "decision": "ratify", "author": "model-author-x", "verifier": "model-verifier-y",
            "rationale": "all findings resolved; assumptions reversible",
            "findings": [
              {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED", "resolution": "fixed"},
              {"id": "F2", "claim": "c2", "evidence_quote": "q2", "status": "REFUTED", "refutation_evidence": "e"}
            ]
        });
        let p = self.work.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        p
    }

    /// Delegated ratification from inside the target; asserts exit 0.
    pub fn ratify_delegated(&self) {
        let v = self.verdict();
        let out = self.fde(&["ratify", "--delegated", "--verdict", v.to_str().unwrap()]);
        assert_eq!(
            code(&out),
            Some(0),
            "premise: delegated ratify: {}",
            show(&out)
        );
    }

    // ---- gate

    pub fn gate(&self, cwd: &Path, cmd: &str) -> Output {
        let p = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        run_gate(cwd, &self.state, p.as_bytes())
    }
}

/// `permissionDecision` of a gate run, if it printed one.
pub fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_owned)
}

/// The gate's stated reason (decision JSON), or its whole stdout when it is not JSON.
pub fn reason(out: &Output) -> String {
    serde_json::from_str::<Value>(stdout(out).trim())
        .ok()
        .and_then(|v| {
            v.pointer("/hookSpecificOutput/permissionDecisionReason")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| stdout(out))
}

/// `Ok(())` when the gate allowed (decision `allow`, exit 0); else the reason why not.
pub fn allowed(out: &Output) -> Result<(), String> {
    if decision(out).as_deref() == Some("allow") && code(out) == Some(0) {
        Ok(())
    } else {
        Err(format!("expected allow: {}", show(out)))
    }
}

/// `Ok(())` when the gate denied (exit 2, decision deny/ask); else why not.
pub fn denied(out: &Output) -> Result<(), String> {
    if matches!(decision(out).as_deref(), Some("deny") | Some("ask")) && code(out) == Some(2) {
        Ok(())
    } else {
        Err(format!("expected deny (exit 2): {}", show(out)))
    }
}

/// Collect `(label, Err)` problems and fail once with all of them.
pub fn assert_no_problems(problems: Vec<String>) {
    assert!(
        problems.is_empty(),
        "{} problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

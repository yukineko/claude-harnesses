// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! N10 (docs/DESIGN-fde-autonomous-run.md): an unratified registered target
//! must not stop unrelated work.
//!
//! Contract under test: a deny that exists only because a Bash word cannot be
//! resolved ("undetermined") applies to a target T only when the call's cwd is
//! inside T's root. A call whose cwd is outside T, and that is not
//! *determinately* resolved to a path of T, is allowed with respect to T.
//!
//! Unchanged (regression guards, must keep passing):
//!   (a) a call determinately resolving into T is denied from any cwd;
//!   (b) an unresolvable word with cwd inside T is denied;
//!   (c) an unreadable / non-canonicalizable cwd is denied;
//!   a ratified target behaves as before.
//!
//! Decision of detail: the scope unit is the target ROOT (a git worktree
//! root), not the git common dir, because the observed incident was a
//! sibling worktree of the same repo being blocked.
//!
//! Written by an independent test author; the implementer must not edit it
//! to pass.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use common::{
    code, init_repo_at, pretooluse_payload, run_fde, run_gate, show, write_spec, TempPlace,
};

/// Unresolvable-word shapes seen in the incident: glob + cd, and `$VAR`.
const GLOB_CD: &str = "cd sub && cat *.txt";
const VAR_WORD: &str = "cat $SOMEDIR/notes.txt";

struct Fx {
    _place: TempPlace,
    state: TempPlace,
    spec_dir: TempPlace,
    /// Registered (unratified) target T.
    t: PathBuf,
    /// Unrelated repo U (cwd outside T).
    u: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let place = TempPlace::new("fde-n10-");
        let t = init_repo_at(&place.path.join("target"));
        let u = init_repo_at(&place.path.join("unrelated"));
        for d in [&t, &u] {
            fs::create_dir_all(d.join("sub")).expect("mkdir sub");
            fs::write(d.join("sub").join("a.txt"), "a\n").expect("write a.txt");
            fs::write(d.join("notes.txt"), "n\n").expect("write notes.txt");
        }
        let fx = Fx {
            _place: place,
            state: TempPlace::new("fde-n10-state-"),
            spec_dir: TempPlace::new("fde-n10-spec-"),
            t,
            u,
        };
        fx.begin(&fx.t.clone(), "n10t");
        fx
    }

    fn spec(&self, id: &str) -> PathBuf {
        write_spec(
            &self.spec_dir.path,
            &format!("{id}.toml"),
            id,
            &[("R1", "one")],
        )
    }

    fn begin(&self, root: &Path, id: &str) {
        let spec = self.spec(id);
        let out = run_fde(
            root,
            &self.state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin {id}: {}", show(&out));
    }

    fn ratify(&self, root: &Path, id: &str) {
        let spec = self.spec(id);
        let out = run_fde(
            root,
            &self.state.path,
            &["ratify", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: ratify {id}: {}", show(&out));
    }

    fn call(&self, cwd: &Path, tool: &str, input: Value) -> Output {
        let payload = pretooluse_payload(cwd, tool, input);
        run_gate(cwd, &self.state.path, payload.as_bytes())
    }

    /// Bash whose payload `cwd` differs from the gate process's own cwd (the
    /// process cwd must exist to spawn; the payload cwd may be unusable).
    fn bash_payload_cwd(&self, payload_cwd: &Path, cmd: &str) -> Output {
        let payload = pretooluse_payload(payload_cwd, "Bash", json!({ "command": cmd }));
        run_gate(&self.u, &self.state.path, payload.as_bytes())
    }

    fn bash(&self, cwd: &Path, cmd: &str) -> Output {
        self.call(cwd, "Bash", json!({ "command": cmd }))
    }
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.pointer("/hookSpecificOutput/permissionDecision")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn assert_allowed(out: &Output, what: &str) {
    assert_eq!(code(out), Some(0), "{what}: expected allow: {}", show(out));
    assert_ne!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: {}",
        show(out)
    );
}

fn assert_denied(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: expected deny: {}", show(out));
}

// ---- N10: unrelated cwd must be allowed (RED today) -------------------

#[test]
fn unrelated_cwd_glob_and_cd_is_allowed() {
    let f = Fx::new();
    assert_allowed(&f.bash(&f.u, GLOB_CD), "glob+cd, cwd in unrelated repo");
}

#[test]
fn unrelated_cwd_var_word_is_allowed() {
    let f = Fx::new();
    assert_allowed(&f.bash(&f.u, VAR_WORD), "$VAR, cwd in unrelated repo");
}

#[test]
fn unrelated_cwd_in_non_git_dir_is_allowed() {
    let f = Fx::new();
    let plain = TempPlace::new("fde-n10-plain-");
    assert_allowed(&f.bash(&plain.path, VAR_WORD), "$VAR, cwd not in any repo");
}

#[test]
fn sibling_worktree_of_the_same_repo_is_allowed() {
    // The incident shape: T is one worktree, the work is in another worktree
    // of the same repo (same git common dir, different root).
    let f = Fx::new();
    let sib = f.t.parent().unwrap().join("sibling-wt");
    let out = std::process::Command::new("git")
        .current_dir(&f.t)
        .args(["worktree", "add", "-q", "-b", "sib", sib.to_str().unwrap()])
        .output()
        .expect("spawn git");
    assert!(out.status.success(), "fixture: git worktree add failed");
    let sib = sib.canonicalize().unwrap();
    assert_allowed(&f.bash(&sib, GLOB_CD), "glob+cd, cwd in sibling worktree");
}

// ---- (a) determinate resolution into T: denied from any cwd -----------

// A non-read-only command that names T (absolute path, or a relative `..`
// reach) from an unrelated cwd is detected as a reference to the unratified T
// and denied. A read-only command (`cat`) naming T is allowed (R1 of
// fde-dodc1-fix2), pinned by the two `*_is_allowed` tests below.

#[test]
fn a_mutating_bash_path_into_target_from_unrelated_cwd_is_denied() {
    let f = Fx::new();
    let cmd = format!("rm {}/notes.txt", f.t.display());
    assert_denied(&f.bash(&f.u, &cmd), "absolute path into T, cwd unrelated");
}

#[test]
fn a_mutating_relative_dotdot_into_target_from_unrelated_cwd_is_denied() {
    let f = Fx::new();
    let cmd = "rm ../target/notes.txt";
    assert_denied(&f.bash(&f.u, cmd), "relative path into T, cwd unrelated");
}

#[test]
fn a_read_only_bash_path_into_target_from_unrelated_cwd_is_allowed() {
    let f = Fx::new();
    let cmd = format!("cat {}/notes.txt", f.t.display());
    assert_allowed(
        &f.bash(&f.u, &cmd),
        "read-only absolute path into T, cwd unrelated",
    );
}

#[test]
fn a_read_only_relative_dotdot_into_target_from_unrelated_cwd_is_allowed() {
    let f = Fx::new();
    let cmd = "cat ../target/notes.txt";
    assert_allowed(
        &f.bash(&f.u, cmd),
        "read-only relative path into T, cwd unrelated",
    );
}

#[test]
fn a_edit_into_target_from_unrelated_cwd_is_denied() {
    let f = Fx::new();
    let p = f.t.join("notes.txt");
    let out = f.call(&f.u, "Edit", json!({ "file_path": p.to_str().unwrap() }));
    assert_denied(&out, "Edit into T, cwd unrelated");
    let out = f.call(&f.u, "Write", json!({ "file_path": p.to_str().unwrap() }));
    assert_denied(&out, "Write into T, cwd unrelated");
}

// ---- (b) cwd inside T + unresolvable word: denied ----------------------

#[test]
fn b_cwd_inside_target_glob_and_cd_is_denied() {
    let f = Fx::new();
    assert_denied(&f.bash(&f.t, GLOB_CD), "glob+cd, cwd = T root");
    assert_denied(&f.bash(&f.t.join("sub"), GLOB_CD), "glob+cd, cwd = T/sub");
}

#[test]
fn b_cwd_inside_target_var_word_is_denied() {
    let f = Fx::new();
    assert_denied(&f.bash(&f.t, VAR_WORD), "$VAR, cwd = T root");
    assert_denied(&f.bash(&f.t.join("sub"), VAR_WORD), "$VAR, cwd = T/sub");
}

// ---- (c) cwd not determinable: denied (cannot say it is outside T) -----

#[test]
fn c_nonexistent_cwd_is_denied() {
    let f = Fx::new();
    let gone = f.u.join("no-such-dir");
    assert_denied(&f.bash_payload_cwd(&gone, VAR_WORD), "cwd does not exist");
}

#[test]
fn c_relative_cwd_is_denied() {
    let f = Fx::new();
    let out = f.bash_payload_cwd(Path::new("relative/dir"), VAR_WORD);
    assert_denied(&out, "cwd is relative / not canonicalizable");
}

// ---- several targets ----------------------------------------------------

#[test]
fn only_the_target_whose_root_contains_cwd_denies() {
    let f = Fx::new();
    let t2 = init_repo_at(&f.t.parent().unwrap().join("target2"));
    f.begin(&t2, "n10t2");
    // cwd inside T2 (outside T): denied, and because of T2, not T.
    let out = f.bash(&t2, VAR_WORD);
    assert_denied(&out, "cwd inside T2");
    let shown = show(&out);
    assert!(
        shown.contains(&t2.display().to_string()),
        "names T2: {shown}"
    );
    assert!(
        !shown.contains(&format!("target {} ", f.t.display())),
        "must not blame T (cwd outside it): {shown}"
    );
    // cwd inside neither: allowed.
    assert_allowed(&f.bash(&f.u, VAR_WORD), "cwd inside neither target");
}

#[test]
fn ratified_t_does_not_hold_back_while_other_target_is_unrelated() {
    let f = Fx::new();
    let t2 = init_repo_at(&f.t.parent().unwrap().join("target2"));
    f.begin(&t2, "n10t2");
    f.ratify(&f.t.clone(), "n10t");
    // T ratified: cwd inside T is allowed as before (T2 is outside cwd).
    assert_allowed(&f.bash(&f.t, VAR_WORD), "cwd inside ratified T");
    // T2 still unratified and cwd inside it: denied as before.
    assert_denied(&f.bash(&t2, VAR_WORD), "cwd inside unratified T2");
}

// ---- ratified target: unchanged ------------------------------------------

#[test]
fn ratified_target_allows_unresolvable_words_everywhere() {
    let f = Fx::new();
    f.ratify(&f.t.clone(), "n10t");
    assert_allowed(&f.bash(&f.t, GLOB_CD), "ratified, cwd in T");
    assert_allowed(&f.bash(&f.u, GLOB_CD), "ratified, cwd unrelated");
}

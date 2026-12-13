// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 2026-12-13, false-positive, p2): a long quoted non-path word
//! (a grep regex, a `python3 -c` body) is denied as "undetermined" because
//! canonicalizing it fails with ENAMETOOLONG (os error 63). Such a word
//! cannot name an existing file, so it cannot touch the target: allow.
//! Control: a long word that lexically resolves INTO the target stays denied.
//! cwd is the MAIN repo U; the registered, unratified target T is a linked
//! worktree of U (the real denial's shape).

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use serde_json::{json, Value};

use common::{
    code, init_repo_at, pretooluse_payload, run_fde, run_gate, show, write_spec, TempPlace,
};

struct Fx {
    _place: TempPlace,
    state: TempPlace,
    spec_dir: TempPlace,
    /// Registered, unratified target T.
    t: PathBuf,
    /// Unrelated repo U (cwd, outside T).
    u: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let place = TempPlace::new("fde-longword-");
        // Real shape: cwd = the MAIN repo; the registered target is a
        // LINKED worktree of that same repo.
        let u = init_repo_at(&place.path.join("main"));
        let wt = place.path.join("target");
        common::git(
            &u,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "fde-wt",
                wt.to_str().unwrap(),
            ],
        );
        let t = wt.canonicalize().expect("canonicalize linked worktree");
        for d in [&t, &u] {
            fs::create_dir_all(d.join("sub")).expect("mkdir sub");
            fs::write(d.join("notes.txt"), "n\n").expect("write notes.txt");
        }
        let fx = Fx {
            _place: place,
            state: TempPlace::new("fde-longword-state-"),
            spec_dir: TempPlace::new("fde-longword-spec-"),
            t,
            u,
        };
        let spec = write_spec(&fx.spec_dir.path, "lw.toml", "lw", &[("R1", "one")]);
        let out = run_fde(
            &fx.t,
            &fx.state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        fx
    }

    /// Bash from cwd = U (outside T).
    fn bash(&self, cmd: &str) -> Output {
        let payload = pretooluse_payload(&self.u, "Bash", json!({ "command": cmd }));
        run_gate(&self.u, &self.state.path, payload.as_bytes())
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

fn long_regex() -> String {
    let alts: Vec<String> = (0..40).map(|i| format!("handoff-item-{i:03}")).collect();
    let r = format!("^({})", alts.join("|"));
    assert!(r.len() > 255, "fixture: regex must exceed 255 bytes");
    r
}

#[test]
fn allow_long_double_quoted_grep_regex() {
    let f = Fx::new();
    let cmd = format!("ls | grep -E \"{}\"", long_regex());
    assert_allowed(&f.bash(&cmd), "long quoted grep regex");
}

#[test]
fn allow_python3_c_long_multiline_quoted_body() {
    let f = Fx::new();
    let line = "print('hello world, this is a long line of python source text')";
    let body = vec![line; 8].join("\n");
    assert!(body.len() > 255, "fixture: body must exceed 255 bytes");
    let cmd = format!("python3 -c \"{body}\"");
    assert_allowed(&f.bash(&cmd), "python3 -c long multi-line body");
}

#[test]
fn control_long_word_resolving_into_target_still_denied() {
    // ../target/ + 250x "x/../" + notes.txt: > 1024 bytes (ENAMETOOLONG on
    // canonicalize) but lexically it is T/notes.txt.
    let f = Fx::new();
    let word = format!("../target/{}notes.txt", "x/../".repeat(250));
    assert!(word.len() > 1024, "fixture: word must exceed PATH_MAX");
    let cmd = format!("touch {word}");
    assert_denied(&f.bash(&cmd), "long word resolving into target");
}

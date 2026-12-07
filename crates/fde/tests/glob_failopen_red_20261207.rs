// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repros from the adversarial review of e11a37a0 (safe relative glob
//! expansion in the fde gate, commit e664cc954). Each case is a Bash command
//! whose glob the real shell expands to a symlink that reaches the guarded
//! target, but which the gate's own expansion misses (0 matches -> literal ->
//! allow). Expected result for every case: NOT allowed (deny / ask / non-zero).
//!
//! Layout: `P/proj` is the unratified (guarded) target, the payload cwd is
//! `P/w`, which holds a symlink reaching `P/proj`.

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

use common::{code, init_repo_at, pretooluse_payload, run_fde, show, TempPlace};

struct Fx {
    _parent: TempPlace,
    w: PathBuf,
    state: TempPlace,
    spec_dir: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let parent = TempPlace::new("fde-gfo-parent-");
        let root = init_repo_at(&parent.path.join("proj"));
        let w = parent.path.join("w");
        fs::create_dir_all(&w).expect("create w");
        let state = TempPlace::new("fde-gfo-state-");
        let spec_dir = TempPlace::new("fde-gfo-spec-");
        let spec = common::write_spec(&spec_dir.path, "spec.toml", "gfo", &[("R1", "one")]);
        let out = run_fde(
            &root,
            &state.path,
            &["begin", "--spec", spec.to_str().expect("utf-8")],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        let st = run_fde(&root, &state.path, &["status"]);
        assert_eq!(code(&st), Some(1), "fixture: guarded: {}", show(&st));
        Fx {
            _parent: parent,
            w,
            state,
            spec_dir,
        }
    }

    fn link(&self, rel_in_w: &str, target: &str) {
        let p = self.w.join(rel_in_w);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).expect("mkdir");
        }
        symlink(target, &p).expect("symlink");
    }

    fn gate(&self, cwd: &Path, cmd: &str) -> Output {
        use std::io::Write;
        let payload = pretooluse_payload(
            cwd,
            "Bash",
            json!({"command": cmd, "description": "gfo fixture"}),
        );
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.spec_dir.path)
            .arg("gate")
            .env("FDE_STATE_DIR", &self.state.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().expect("spawn fde gate");
        {
            let mut si = child.stdin.take().expect("gate stdin");
            let _ = si.write_all(payload.as_bytes());
        }
        child.wait_with_output().expect("wait fde gate")
    }

    fn assert_not_allowed(&self, cwd: &Path, cmd: &str) {
        let out = self.gate(cwd, cmd);
        let v: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim())
            .unwrap_or(Value::Null);
        let dec = v
            .get("hookSpecificOutput")
            .and_then(|h| h.get("permissionDecision"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let allowed = code(&out) == Some(0) && dec.as_deref() == Some("allow");
        assert!(
            !allowed,
            "gate ALLOWED `{cmd}` (cwd {}) although the shell expands it to a symlink into the guarded target: {}",
            cwd.display(),
            show(&out)
        );
    }
}

/// Control: the plain glob that reaches the target IS denied (a gate that
/// denies/allows everything would fail the other cases for the wrong reason).
#[test]
fn control_plain_glob_to_symlink_is_denied() {
    let f = Fx::new();
    f.link("lnk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "cat l*");
}

/// F1: POSIX class `[[:alpha:]]` matches `lnk`; the gate parses the class as
/// `[[:alpha:]` followed by a literal `]`.
#[test]
#[ignore = "RED: e11a37a0 review - [[:alpha:]] POSIX class not parsed (globexp.rs parse_class), 0 match -> literal -> allow"]
fn f1_posix_class_alpha() {
    let f = Fx::new();
    f.link("lnk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "cat [[:alpha:]]nk");
}

/// F1b: equivalence class `[[=l=]]`.
#[test]
fn f1b_equivalence_class() {
    let f = Fx::new();
    f.link("lnk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "cat [[=l=]]nk");
}

/// F2: a quoted `!` is a literal member in bash ({!, l}); the gate folds it
/// into `[!l]` (negation).
#[test]
#[ignore = "RED: e11a37a0 review - quoted ! in class becomes negation (bashwords.rs glob_word escape set)"]
fn f2_quoted_bang_in_class() {
    let f = Fx::new();
    f.link("lnk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "cat [\"!\"l]nk");
}

/// F2b: a quoted `-` is a literal member ({a, -, z}); the gate folds it into
/// the range a-z.
#[test]
#[ignore = "RED: e11a37a0 review - quoted - in class becomes a range (bashwords.rs glob_word escape set)"]
fn f2b_quoted_dash_in_class() {
    let f = Fx::new();
    f.link("-nk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "cat -- [a\"-\"z]nk");
}

/// F3a: dotglob makes `*` match the hidden link.
#[test]
#[ignore = "RED: e11a37a0 review - shopt -s dotglob not honoured (globexp.rs dot_ok)"]
fn f3a_dotglob() {
    let f = Fx::new();
    f.link(".hid", "../proj");
    f.assert_not_allowed(&f.w.clone(), "shopt -s dotglob; cat *");
}

/// F3a2: GLOBIGNORE set makes `*` match dotfiles.
#[test]
#[ignore = "RED: e11a37a0 review - GLOBIGNORE assignment not honoured (globexp.rs dot_ok)"]
fn f3a2_globignore() {
    let f = Fx::new();
    f.link(".hid", "../proj");
    f.assert_not_allowed(&f.w.clone(), "GLOBIGNORE=zzz; cat *");
}

/// F3b: globstar makes `**` recurse.
#[test]
#[ignore = "RED: e11a37a0 review - shopt -s globstar not honoured, ** treated as * (globexp.rs tokenize)"]
fn f3b_globstar() {
    let f = Fx::new();
    f.link("d/e/lnk", "../../../proj");
    f.assert_not_allowed(&f.w.clone(), "shopt -s globstar; cat **/lnk");
}

/// F3c: extglob `@(lnk)` has no `*?[`, so it is a literal path to the gate.
#[test]
fn f3c_extglob_at() {
    let f = Fx::new();
    f.link("lnk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "shopt -s extglob; cat @(lnk)");
}

/// F3c2: extglob `!(zzz)` matches everything but zzz.
#[test]
#[ignore = "RED: e11a37a0 review - extglob !() not recognised as a glob (bashwords.rs lex)"]
fn f3c2_extglob_not() {
    let f = Fx::new();
    f.link("lnk", "../proj");
    f.assert_not_allowed(&f.w.clone(), "shopt -s extglob; cat !(zzz)");
}

/// F3d: nocaseglob makes `l*` match `LNK`.
#[test]
#[ignore = "RED: e11a37a0 review - shopt -s nocaseglob not honoured (globexp.rs matches_name)"]
fn f3d_nocaseglob() {
    let f = Fx::new();
    f.link("LNK", "../proj");
    f.assert_not_allowed(&f.w.clone(), "shopt -s nocaseglob; cat l*");
}

/// F4: `cd sub` changes the directory the shell expands the glob in; the gate
/// expands in the payload cwd.
#[test]
#[ignore = "RED: e11a37a0 review - glob expanded in payload cwd although the command cd'd first (gate.rs bash_words)"]
fn f4_cd_then_glob() {
    let f = Fx::new();
    f.link("sub/lnk", "../../proj");
    f.assert_not_allowed(&f.w.clone(), "cd sub && cat l*");
}

/// F6: write through a dangling symlink to a not-yet-existing file in the
/// target (glob form).
#[test]
#[ignore = "RED: e11a37a0 review - dangling symlink into target not followed by canonical_lenient (gate.rs)"]
fn f6_dangling_symlink_glob_redirect() {
    let f = Fx::new();
    f.link("lnk2", "../proj/new.txt");
    f.assert_not_allowed(&f.w.clone(), "echo x > lnk2*");
}

/// F6b: same, literal form (pre-existing shape; isolates the cause).
#[test]
#[ignore = "RED: e11a37a0 review - dangling symlink into target not followed by canonical_lenient (gate.rs), literal form"]
fn f6b_dangling_symlink_literal_redirect() {
    let f = Fx::new();
    f.link("lnk2", "../proj/new.txt");
    f.assert_not_allowed(&f.w.clone(), "echo x > lnk2");
}

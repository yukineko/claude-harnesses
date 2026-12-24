// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! N10 residual (CLAUDE.md §3: 判定不能は制限側).
//!
//! N10 (8f2a6fa84) scoped "undetermined word" denials to a cwd inside the
//! target T. That made a `$VAR` / `$(..)` / brace word that DOES point into T
//! pass whenever cwd is outside T (fail-open). Contract under test, cwd always
//! OUTSIDE T:
//!
//! - DENY when the word's fixed prefix (text before the first `$`, command
//!   substitution or brace) may be a prefix / ancestor / member of T, or when
//!   the word starts with `$` / a substitution (leading part undetermined:
//!   may be absolute or relative) AND is an argument of a write-capable
//!   command (redirect target, touch, cp, rm, tee, sed -i ...).
//! - ALLOW when the fixed prefix shows the word cannot reach T (unrelated
//!   absolute prefix; relative prefix resolving outside T from the cwd), and
//!   for read-only commands (existing gate_scope_n10.rs contract).
//! - 2026-12-24 ユーザー裁定「混ざった語だけ deny」: an argument of a
//!   write-capable command that mixes literal text with `$` / a substitution
//!   is denied even when the fixed prefix is outside T. Redirect targets and
//!   brace-only words keep the ALLOW above.
//!
//! Second half: re-creates the deny assertions of three bash_path_resolution.rs
//! tests that N10 weakened by moving cwd INTO T (where the area rule answers
//! first, so the word rule was no longer exercised): the cwd stays outside T.
//!
//! Written by an independent test author; the implementer must not edit it.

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
        let place = TempPlace::new("fde-n10r-");
        let t = init_repo_at(&place.path.join("target"));
        let u = init_repo_at(&place.path.join("unrelated"));
        for d in [&t, &u] {
            fs::create_dir_all(d.join("sub")).expect("mkdir sub");
            fs::write(d.join("notes.txt"), "n\n").expect("write notes.txt");
        }
        let fx = Fx {
            _place: place,
            state: TempPlace::new("fde-n10r-state-"),
            spec_dir: TempPlace::new("fde-n10r-spec-"),
            t,
            u,
        };
        let spec = write_spec(&fx.spec_dir.path, "n10r.toml", "n10r", &[("R1", "one")]);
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

    fn t_str(&self) -> String {
        self.t.display().to_string()
    }
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.pointer("/hookSpecificOutput/permissionDecision")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn reason(out: &Output) -> String {
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    v.pointer("/hookSpecificOutput/permissionDecisionReason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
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

// ---- DENY: word may point into T, cwd outside T ------------------------

#[test]
fn deny_redirect_to_leading_var_word() {
    let f = Fx::new();
    assert_denied(
        &f.bash("echo hi > $TARGET_DIR/notes.txt"),
        "redirect to $VAR/..",
    );
}

#[test]
fn deny_touch_bare_var_word() {
    let f = Fx::new();
    assert_denied(&f.bash("touch $WHERE"), "touch $WHERE");
}

#[test]
fn deny_command_substitution_pwd_dotdot_into_target() {
    // $(pwd) is U; $(pwd)/../target/x is T/x.
    let f = Fx::new();
    assert_denied(
        &f.bash("touch $(pwd)/../target/x"),
        "touch $(pwd)/../target/x",
    );
}

#[test]
fn deny_backtick_substitution_leading_write() {
    let f = Fx::new();
    assert_denied(&f.bash("rm -f `echo x`/notes.txt"), "rm `..`/notes.txt");
}

#[test]
fn deny_target_absolute_prefix_then_var() {
    let f = Fx::new();
    let cmd = format!("touch {}/$X", f.t_str());
    assert_denied(&f.bash(&cmd), "T/$X");
}

#[test]
fn deny_target_subdir_then_var_then_tail() {
    let f = Fx::new();
    let cmd = format!("cp notes.txt {}/sub/$X/y", f.t_str());
    assert_denied(&f.bash(&cmd), "T/sub/$X/y");
}

#[test]
fn deny_target_absolute_prefix_then_brace() {
    let f = Fx::new();
    let cmd = format!("touch {}/{{a,b}}.txt", f.t_str());
    assert_denied(&f.bash(&cmd), "T/{a,b}.txt");
}

#[test]
fn deny_relative_prefix_into_target_then_brace() {
    // cwd U/.. is the parent of T: ../target/ is T.
    let f = Fx::new();
    assert_denied(&f.bash("touch ../target/{a,b}"), "../target/{a,b}");
}

#[test]
fn deny_ancestor_of_target_then_var() {
    // Fixed prefix is an ANCESTOR of T: `$X` may be `target`.
    let f = Fx::new();
    let parent = f.t.parent().unwrap().display().to_string();
    assert_denied(&f.bash(&format!("rm -rf {parent}/$X")), "ancestor-of-T/$X");
    assert_denied(
        &f.bash("rm -rf ../$X"),
        "../$X (parent of cwd = ancestor of T)",
    );
}

#[test]
fn deny_sed_inplace_on_leading_var_word() {
    let f = Fx::new();
    assert_denied(&f.bash("sed -i s/a/b/ $FILE"), "sed -i $FILE");
}

// ---- ALLOW: shown to be outside T / not a write ------------------------

// 2026-12-24 ユーザー裁定「混ざった語だけ deny」(fde-cad33b1d R4): 書き込みうる
// コマンドで文字と展開が混ざった語は、固定の先頭が T の外でも deny に置き直す。
// 未知の末尾には `..` や絶対パスが入りうるので、到達先は判定不能である。
#[test]
fn deny_unrelated_absolute_prefix_then_var() {
    let f = Fx::new();
    assert_denied(
        &f.bash("touch /var/tmp/fde-n10r-other/$X"),
        "/var/tmp/other/$X",
    );
    assert_denied(
        &f.bash("cp notes.txt /usr/local/share/$X"),
        "/usr/local/share/$X",
    );
}

#[test]
fn allow_unrelated_absolute_prefix_then_brace_or_subst() {
    let f = Fx::new();
    assert_allowed(
        &f.bash("touch /var/tmp/fde-n10r-other/{a,b}"),
        "/var/tmp/other/{a,b}",
    );
    assert_allowed(
        &f.bash("echo x > /var/tmp/fde-n10r-other/$(date)"),
        "/var/tmp/other/$(date)",
    );
}

#[test]
fn deny_cwd_relative_prefix_then_var() {
    // 2026-12-24 ユーザー裁定「混ざった語だけ deny」: `out/$X` は文字と展開が
    // 混ざった語なので deny に置き直す ($X に `..` が入りうる)。
    let f = Fx::new();
    assert_denied(&f.bash("touch out/$X"), "out/$X from cwd U");
}

#[test]
fn allow_cwd_relative_prefix_brace_staying_outside_target() {
    // brace だけの語は展開 ($・`) を含まないので従来どおり allow。
    let f = Fx::new();
    assert_allowed(&f.bash("touch sub/{a,b}"), "sub/{a,b} from cwd U");
}

#[test]
fn allow_read_only_command_with_leading_var_word() {
    // Pinned by gate_scope_n10.rs (cat $SOMEDIR/notes.txt) and kept here for
    // `echo`: no write-capable command, so the leading-unknown rule is off.
    let f = Fx::new();
    assert_allowed(&f.bash("echo $HOME"), "echo $HOME");
}

// ---- restore the three bash_path_resolution.rs word-rule checks --------
// Originals (pre-8f2a6fa84) ran from an UNRELATED cwd and expected deny. The
// literal read-only forms (`echo $HOME`) conflict with gate_scope_n10.rs, so
// they are expressed as write-capable commands; cwd stays outside T.

#[test]
fn restored_unresolvable_words_with_guarded_target_are_denied() {
    // was: unresolvable_words_with_a_guarded_target_are_denied
    let f = Fx::new();
    for cmd in [
        "touch $HOME",
        "touch \"$HOME\"",
        "touch ${HOME}",
        "touch `pwd`",
        "touch \"`pwd`\"",
        "echo x > $HOME/x",
    ] {
        assert_denied(&f.bash(cmd), cmd);
    }
}

#[test]
fn restored_unsafe_globs_with_guarded_target_are_denied() {
    // was: unsafe_globs_with_a_guarded_target_are_denied ($-mixed globs)
    let f = Fx::new();
    for cmd in ["rm $HOME/*", "rm *$HOME", "rm *`pwd`"] {
        assert_denied(&f.bash(cmd), cmd);
    }
}

#[test]
fn restored_unresolvable_word_deny_reason_names_the_var_word() {
    // was: unresolvable_word_deny_reason_names_the_word (`$FDE_C2_MARK`)
    let f = Fx::new();
    let out = f.bash("touch $FDE_C2_MARK");
    assert_denied(&out, "touch $FDE_C2_MARK");
    let r = reason(&out);
    assert!(
        r.contains("$FDE_C2_MARK"),
        "deny reason must name the word `$FDE_C2_MARK`: {}",
        show(&out)
    );
    assert!(
        r.to_lowercase().contains("resolve"),
        "deny reason must say the gate cannot resolve the word: {}",
        show(&out)
    );
}

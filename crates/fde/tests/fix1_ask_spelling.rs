// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-fix1: the gate denies `fde ask-record` also when the verb is
//! spelled with quotes or backslashes (`fde 'ask-record'`, `f''de ask-record`, ...).
//! Run: `cargo test -p fde --test fix1_ask_spelling`.
//!
//! Out of scope (spec, written here on purpose): `X=ask-record; fde $X` -- a
//! word the lexer cannot resolve (variable, substitution, glob). This file
//! neither asserts allow nor deny for it.
//!
//! Every case runs twice, cwd outside the target: once with the target
//! registered (unratified) and once with an empty state dir (not registered).
//! Controls (pass today): the four string-check denials, `timeout 5 fde
//! ask-record`, the bare `fde ask-record`, and the allows (`fde status T`,
//! `echo ask-record`, `grep ask-record file`, the two `git` read-only forms).
//! One further test is `#[ignore]`d on purpose: a known false positive.

mod common;
mod fix1_support;

use common::{pretooluse_payload, run_gate, TempPlace};
use fix1_support::*;
use serde_json::json;

/// Gate answers for `cmd`, for a registered and an unregistered state.
fn both(
    cmd: &str,
    reg: &Reg,
    empty: &TempPlace,
    outside: &std::path::Path,
) -> [(&'static str, std::process::Output); 2] {
    let p = pretooluse_payload(outside, "Bash", json!({ "command": cmd }));
    [
        ("registered", reg.gate(outside, cmd)),
        ("unregistered", run_gate(outside, &empty.path, p.as_bytes())),
    ]
}

fn empty_state() -> TempPlace {
    let e = TempPlace::new("fde-empty-state-");
    std::fs::create_dir_all(e.path.join("gate-seen")).unwrap();
    std::fs::write(
        e.path.join("gate-seen/fde-test-session.json"),
        format!(
            "{{\"version\":\"{}\",\"seen_at\":0}}",
            env!("CARGO_PKG_VERSION")
        ),
    )
    .unwrap();
    e
}

fn check(cmds: &[&str], want_deny: bool) {
    let reg = Reg::new();
    let empty = empty_state();
    let outside = reg.outside();
    let mut problems = Vec::new();
    for c in cmds {
        for (state, out) in both(c, &reg, &empty, &outside) {
            let r = if want_deny {
                denied(&out)
            } else {
                allowed(&out)
            };
            if let Err(e) = r {
                problems.push(format!("[{state}] {c}\n  {e}"));
            } else if want_deny && !reason(&out).contains("ask-record") {
                problems.push(format!(
                    "[{state}] {c}\n  the deny reason must mention `ask-record`: {}",
                    reason(&out)
                ));
            }
        }
    }
    assert_no_problems(problems);
}

#[test]
fn quoted_or_escaped_spellings_of_ask_record_are_denied() {
    check(
        &[
            "fde 'ask-record'",
            "fde \"ask-record\"",
            "fde ask-rec''ord",
            "fde ask-\\record",
            "f''de ask-record",
            "\"fde\" ask-record",
            "/x/fde 'ask-record'",
            "command fde \"ask-record\"",
            "timeout 5 fde 'ask-record'",
        ],
        true,
    );
}

#[test]
fn already_denied_forms_stay_denied() {
    // Control (passes today): the string check's denials, plus the bare form.
    check(
        &[
            "fde ask-record",
            "bash -c 'fde ask-record'",
            "true && fde ask-record",
            "(fde ask-record)",
            "echo {} | fde ask-record",
            "timeout 5 fde ask-record",
        ],
        true,
    );
}

#[test]
fn mentions_and_read_only_uses_are_allowed() {
    // Control (passes today): the new check must not reject `fde` as an argument.
    let reg = Reg::new();
    let t = reg.wt.display().to_string();
    check(
        &[
            &format!("fde status {t}"),
            "echo ask-record",
            "grep ask-record file",
            "git -C /tmp/some/fde-x grep ask-record",
            "git -C crates/fde log -S ask-record",
        ],
        false,
    );
}

/// Known false positive, left open (spec A5): `fde` is only an argument of `ls`.
/// The string check `invokes_ask_record` fires on any `fde` word before the verb.
#[test]
#[ignore = "known false positive, left open (A5)"]
fn ls_of_the_fde_crate_dir_with_an_ask_record_word_should_be_allowed() {
    check(&["ls crates/fde ask-record"], false);
}

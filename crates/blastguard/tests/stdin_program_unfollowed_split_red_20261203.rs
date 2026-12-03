#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (c6-split-unfollowed, 2026-12-03): `stdin-program-fd-unfollowed-shape`
//! is split in two and the `{stdin.if_why}` / `{stdin.else}` / `{stdin.end}`
//! conditional in the stdin reason filler is deleted.
//!
//! FIXED NAMES: no `why` relayed -> id `stdin-program-fd-unfollowed-shape`,
//! class `fd_unfollowed_shape`; a `why` relayed from another reader -> id
//! `stdin-program-fd-unfollowed-relayed`, class `fd_unfollowed_relayed`. Both
//! reasons are byte-identical to the pre-split text (the toml reason with each
//! branch of the conditional expanded).
//!
//! Inputs (from reading `exec_fds.rs` ~1376-1450):
//! - `exec 3<<< 'echo hi'; echo hi >&3` should reach the no-`why` branch (the
//!   reader takes no script: `(None, None)`).
//! - `exec 3<<< 'echo hi'; f() { bash <&3; }; f` should reach the `why` branch
//!   (reader inside a function body: "the reader is inside a subshell or a
//!   function body").
//!
//! DOES NOT PROVE: that other `why` sentences (poisoned reader, inherited fd,
//! closed fd, copy of another fd) are attributed to `-relayed` (only the
//! function-body one is exercised); that the token search covers anything beyond
//! `src/ruleengine/mod.rs` and `rules/*.toml` (docs, other src files); that the
//! `{stdin.why}` placeholder still works for other rules; that the facts class
//! constants are renamed (only observable here through the rule id).
use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn rule_of(cmd: &str) -> (String, Option<String>) {
    let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
    let reason = match fin {
        Decision::Ask(r) => r,
        other => panic!("{cmd:?}: want Ask, got {other:?}"),
    };
    let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
    (reason, diff.rule_id)
}

const TAIL: &str = " \u{2014} blastguard cannot tell which text it reads";

#[test]
fn no_why_read_is_attributed_to_shape_with_default_wording() {
    let cmd = "exec 3<<< 'echo hi'; echo hi >&3";
    let (reason, id) = rule_of(cmd);
    assert_eq!(id.as_deref(), Some("stdin-program-fd-unfollowed-shape"));
    let want = format!(
        "`echo hi >&3` reads fd 3, which an `exec` on this line opens on literal text, and `echo hi >&3` reads fd 3 in a shape blastguard does not follow (a copy into another fd, a competing stdin redirection, or an fd path that is not the script){TAIL}"
    );
    assert_eq!(reason, want);
}

#[test]
fn relayed_why_read_is_attributed_to_relayed_with_why_wording() {
    let cmd = "exec 3<<< 'echo hi'; f() { bash <&3; }; f";
    let (reason, id) = rule_of(cmd);
    assert_eq!(id.as_deref(), Some("stdin-program-fd-unfollowed-relayed"));
    let want = format!(
        // Observed from the pre-split build (e3675207d, conditional template) on
        // 2026-12-03: the stage text the fd tracker reports here is `f() { bash <&3`.
        "`f() {{ bash <&3` reads fd 3, which an `exec` on this line opens on literal text, and the reader is inside a subshell or a function body{TAIL}"
    );
    assert_eq!(reason, want);
}

#[test]
fn conditional_tokens_are_gone_from_engine_and_rules() {
    let mut files = vec![crate_path("src/ruleengine/mod.rs")];
    for ent in fs::read_dir(crate_path("rules")).unwrap() {
        let p = ent.unwrap().path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            files.push(p);
        }
    }
    let mut left = Vec::new();
    for f in &files {
        let t = fs::read_to_string(f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
        assert!(!t.trim().is_empty(), "{f:?} read empty");
        for tok in ["stdin.if_why", "stdin.else", "stdin.end"] {
            if t.contains(tok) {
                left.push(format!("{} contains {tok}", f.display()));
            }
        }
    }
    assert!(left.is_empty(), "conditional tokens remain: {left:#?}");
}

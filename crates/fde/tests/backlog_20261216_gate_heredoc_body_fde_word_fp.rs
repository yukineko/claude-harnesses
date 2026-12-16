// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (reported by another agent, reproduced 2026-12-16): a Bash heredoc whose BODY has
//! a line starting with the word `fde` followed by a `$` word is denied by `fde gate` although
//! fde is not run (the line is heredoc text):
//! "fde: denied: the Bash command runs `fde` but its subcommand word cannot be statically
//! resolved to a literal (`$`, `$(...)`, backtick, glob, unterminated quote); write the
//! subcommand literally".
//! Measured 2026-12-16: the plain `cat >> f <<'EOF'` form (even with `$(..)` in the body) is
//! allowed (backlog_20261214_t14_r2); these shapes are denied: `<<-'EOF'` with tab-indented
//! body/terminator, `<<'EOF' && cmd` (opener line carries a chain), and the unquoted `<<EOF`.
//! Expected: allow (no registered target, no fde invocation).
//! Run: `cargo test -p fde --test backlog_20261216_gate_heredoc_body_fde_word_fp -- --ignored`.
//!
//! Does not prove: which non-fde-running bodies beyond a leading `fde $word` line are denied.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, show, Engagement, TempPlace};
use serde_json::{json, Value};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn assert_allow(cmd: &str) {
    let e = Engagement::new(&[("R1", "the fixture does one thing")]);
    let cwd = TempPlace::new("fde-hd-cwd-");
    let p = pretooluse_payload(&cwd.path, "Bash", json!({"command": cmd}));
    let out = run_gate(&cwd.path, &e.state.path, p.as_bytes());
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow (fde is not run; the word is heredoc text):\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
#[ignore = "RED(ccf2d449): backlog <<-'EOF' heredoc body line `fde $x` is denied as an unresolvable fde subcommand"]
fn dash_quoted_heredoc_body_fde_word_is_text() {
    assert_allow("cat > f.rs <<-'EOF'\n\tfde $x\n\tEOF");
}

#[test]
#[ignore = "RED(ccf2d449): backlog <<'EOF' && cmd heredoc body line `fde $y` is denied as an unresolvable fde subcommand"]
fn chained_opener_heredoc_body_fde_word_is_text() {
    assert_allow("cat >> a.rs <<'EOF' && cargo test\nfde $y\nEOF");
}

#[test]
#[ignore = "RED(ccf2d449): backlog unquoted <<EOF heredoc body line `fde $x` is denied as an unresolvable fde subcommand"]
fn unquoted_heredoc_body_fde_word_is_text() {
    assert_allow("cat > f.rs <<EOF\n  fde $x\nEOF");
}

/// Control (passes today): the plain quoted heredoc with fde words in the body is allowed.
#[test]
fn control_plain_quoted_heredoc_with_fde_words_is_allowed() {
    assert_allow("cat >> crates/x/tests/y.rs <<'EOF'\n//! fde gate doc text about fde\nEOF");
}

fn assert_not_allow(cmd: &str) {
    let e = Engagement::new(&[("R1", "the fixture does one thing")]);
    let cwd = TempPlace::new("fde-hd-cwd-");
    let p = pretooluse_payload(&cwd.path, "Bash", json!({"command": cmd}));
    let out = run_gate(&cwd.path, &e.state.path, p.as_bytes());
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must stay denied (fde runs outside the heredoc body):\n{cmd}\n{}",
        show(&out)
    );
}

/// Regression guard: `fde $x` executed outside a heredoc body (on the opener line, before it,
/// or after the terminator) stays denied.
#[test]
fn guard_fde_dollar_word_outside_heredoc_body_stays_denied() {
    for cmd in [
        "fde $x <<'EOF'\nbody\nEOF",
        "cat > f.rs <<'EOF' && fde $x\nbody\nEOF",
        "fde $x\ncat > f.rs <<'EOF'\nbody\nEOF",
        "cat > f.rs <<'EOF'\nbody\nEOF\nfde $x",
        "cat > f.rs <<-'EOF'\n\tbody\n\tEOF\nfde $x",
        "cat > f.rs <<EOF\nbody\nEOF\nfde $x",
    ] {
        assert_not_allow(cmd);
    }
}

//! R3 (N6): the stderr signals `fde evidence` emits for `fde run classify`
//! to read, and the forwarding of a mismatching CMD's output.
//!
//! * Fixed prefixes (`fde: spec-signal:` / `fde: harness:`; the third,
//!   `fde: env-not-ready:`, lives in `env_run`) are written as one line each,
//!   at the start of the line, by fde itself.
//! * When CMD's exit code contradicts the kind (RED exited 0, GREEN/PASS
//!   exited non-zero), the tail (at most [`TAIL_CAP`] bytes, assumption A7)
//!   of CMD's stdout followed by its stderr is written to fde's stderr between
//!   [`BEGIN`] and [`END`], and EVERY forwarded line starts with [`PFX`]. CMD
//!   output can therefore never look like an fde line (a CMD that prints
//!   `fde: harness: x` is forwarded as `fde: | fde: harness: x`).
//!
//! Lines of fde's own that embed CMD text must stay one line (see
//! [`one_line`]) so CMD cannot start a new, unprefixed line.

use std::cell::Cell;
use std::path::Path;

use harness_core::boundary;
use harness_core::verdict::{Determination, Verdict};

use super::{ratify, requirement_ids, Observed, RatifiedSpec, ResolvedTarget};

pub(crate) const SPEC_SIGNAL: &str = "fde: spec-signal:";
pub(crate) const HARNESS: &str = "fde: harness:";
pub(crate) const BEGIN: &str = "fde: cmd-output-begin";
pub(crate) const END: &str = "fde: cmd-output-end";
pub(crate) const PFX: &str = "fde: | ";
/// Upper bound of the forwarded CMD output (assumption A7).
const TAIL_CAP: usize = 16 * 1024;

thread_local! {
    /// Set once the confinement's preflight is over and CMD itself is about to
    /// run: an `Undetermined` after that point is about CMD, not the harness.
    static CMD_LAUNCHED: Cell<bool> = const { Cell::new(false) };
}

/// Collapse CMD-derived text to a single line.
pub(super) fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect()
}

pub(super) fn spec_signal(msg: &str) {
    eprintln!("{SPEC_SIGNAL} {}", one_line(msg));
}

pub(super) fn harness_signal(msg: &str) {
    eprintln!("{HARNESS} {}", one_line(msg));
}

/// Called by the confinement right before it launches CMD itself.
pub(super) fn cmd_launching() {
    CMD_LAUNCHED.with(|c| c.set(true));
}

/// Run `f` (the confinement: private TMPDIR, preflight, then CMD). A refusal
/// before CMD was launched is a harness failure and gets the fixed prefix.
pub(super) fn harness_guard<T>(f: impl FnOnce() -> Determination<T>) -> Determination<T> {
    CMD_LAUNCHED.with(|c| c.set(false));
    let r = f();
    if let Determination::Undetermined(why) = &r {
        if !CMD_LAUNCHED.with(Cell::get) {
            harness_signal(why.as_str());
        }
    }
    r
}

/// backlog a0d3818d: whether CMD's whole stdout or stderr carries a trace of a
/// write to a read-only file system. Deliberately not shared with
/// `CONFINEMENT_DENIAL_TRACES` of `baseline.rs`: its `Operation not permitted`
/// is ordinary output of a failing permission test.
pub(super) fn names_read_only_fs(out: &boundary::CommandOutput) -> bool {
    [cmd_stdout(out).as_str(), out.stderr()].iter().any(|s| {
        s.to_ascii_lowercase().contains("read-only file system")
            || s.contains("EROFS")
            || s.contains("os error 30")
    })
}

/// CMD's stdout.
fn cmd_stdout(out: &boundary::CommandOutput) -> String {
    // `CommandOutput` has no plain stdout accessor; `stdout_allowing` with its
    // own exit code is the identity on stdout.
    match out.clone().stdout_allowing(&[out.code()]) {
        Determination::Known(s) => s,
        // Named, not dropped: the forwarded block says stdout was unreadable
        // instead of reading as "CMD printed nothing".
        Determination::Undetermined(why) => {
            format!("(fde: CMD stdout could not be read: {})", why.as_str())
        }
    }
}

/// Write the tail of CMD's output to stderr (see the module docs).
pub(super) fn forward_cmd_output(out: &boundary::CommandOutput) {
    let mut text = cmd_stdout(out);
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(out.stderr());
    eprint!("{}", forwarded_block(&text));
}

/// The delimited, prefixed block for `text` (pure; unit-testable).
fn forwarded_block(text: &str) -> String {
    let mut tail = text;
    let mut cut = false;
    if text.len() > TAIL_CAP {
        let mut start = text.len() - TAIL_CAP;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        tail = &text[start..];
        cut = true;
    }
    let mut lines: Vec<&str> = tail.split('\n').collect();
    if tail.ends_with('\n') {
        lines.pop();
    }
    // A cut inside a line leaves a partial first line: drop it unless the
    // cut happened to land on a line start.
    if cut && !text[..text.len() - tail.len()].ends_with('\n') && !lines.is_empty() {
        lines.remove(0);
    }
    let mut s = format!("{BEGIN}\n");
    for l in lines {
        s.push_str(PFX);
        s.push_str(l.strip_suffix('\r').unwrap_or(l));
        s.push('\n');
    }
    s.push_str(END);
    s.push('\n');
    s
}

/// [`super::ratified`] with the R3 spec-signal: a ratified spec that cannot be
/// parsed, or that changed after ratification, prints `fde: spec-signal:`.
pub(super) fn ratified_with(
    target: &ResolvedTarget,
    state_dir: &Path,
    signal: bool,
) -> Result<(RatifiedSpec, Vec<String>), Verdict> {
    let spec = match ratify::observe(target, state_dir) {
        Determination::Known(Observed::Ratified(s)) => s,
        Determination::Known(Observed::Unratified { reason }) => {
            if signal && reason.contains(ratify::SPEC_CHANGED) {
                spec_signal(&reason);
            }
            return Err(Verdict::violation(format!(
                "refused: target {} is not ratified ({reason}); evidence is only recorded \
                 against a ratified spec",
                target.root.display()
            )));
        }
        Determination::Undetermined(why) => return Err(why.into_verdict()),
    };
    match requirement_ids(&spec) {
        Determination::Known(ids) => Ok((spec, ids)),
        Determination::Undetermined(why) => {
            if signal {
                spec_signal(why.as_str());
            }
            Err(why.into_verdict())
        }
    }
}

/// The refusal for `req` when it is not a requirement of the ratified spec, or
/// (fde-t21 R1) declares `platforms` without this OS: prints the signal / the
/// `fde: env-mismatch:` line on stderr. Nothing has run or been recorded.
pub(super) fn refuse_req(req: &str, spec: &RatifiedSpec, reqs: &[String]) -> Option<Verdict> {
    if !reqs.iter().any(|r| r == req) {
        spec_signal(&format!(
            "{req:?} is not a requirement of the ratified spec"
        ));
        let all = if reqs.is_empty() {
            "<none>".to_owned()
        } else {
            reqs.join(", ")
        };
        return Some(Verdict::violation(format!(
            "refused: {req:?} is not a requirement of the ratified spec {} (requirements: {all})",
            spec.path.display()
        )));
    }
    let why = crate::platforms::refusal(req, &spec.path, &spec.bytes)?;
    eprintln!("{why}");
    Some(Verdict::undetermined(format!(
        "not recorded for {req}: the requirement is not runnable on this OS; the command was not run"
    )))
}

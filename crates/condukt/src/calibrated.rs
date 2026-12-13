//! Calibrated-confidence soft dependency for `condukt policy` (moved out of main.rs
//! verbatim to keep main.rs under its file-growth cap).

use crate::policy;
use std::path::Path;

/// Soft dependency: resolve a *calibrated* confidence [`policy::Level`] from
/// fugu-router when task-identifying flags are supplied, else `None`.
///
/// This is the I/O boundary that keeps `policy::decide` / `Level::from_score`
/// pure. The entire path is gated behind at least one of the new optional flags
/// (`--title`/`--files`/`--class`): when none are supplied it returns `None`
/// immediately with NO shell-out, so the legacy CLI invocation is byte-for-byte
/// unchanged. When a flag IS supplied it shells out to `fugu-router confidence`
/// (a sibling task adds that subcommand; it prints a single float in `[0,1]` to
/// stdout when it has sufficient history), parses the float, and maps it through
/// [`policy::Level::from_score`].
///
/// Wire contract for the sibling subcommand:
/// `fugu-router confidence [--files <csv>] [--class <c>] <title text...>` — the
/// title is a POSITIONAL argument (no `--title` flag), passed LAST after the
/// flags. `--files` is comma-joined (fugu splits on `,`).
///
/// `fugu-router` is located with [`harness_core::plugin_bin::resolve`] (plugin
/// cache first, `$PATH` second), not by bare name: a hook-spawned process does
/// not inherit the plugin `bin/` dirs on `$PATH` (backlog abba6f0d).
///
/// One answer is NOT soft: when fugu-router could not be located
/// (`Undetermined`: the plugin cache could not be read, or — with no cache
/// copy — a `fugu-router` on `$PATH` exists but cannot be spawned), this returns `Some(Level::Low)` — the most
/// restrictive confidence — with a warning on stderr. "Could not look" must
/// not fall back to the self-reported `--confidence`, which may be higher than
/// a calibration would have allowed (CLAUDE.md §3: cannot-determine resolves
/// to the restrictive side).
///
/// Every other failure mode falls through to `None` (never a hard error),
/// mirroring the `fugu_fingerprint` / `record_runs` soft-probe precedent — so
/// the caller keeps the self-reported `--confidence`:
/// - fugu-router not installed (no plugin-cache copy, not on PATH) → `None`
/// - spawn failure → `None`
/// - non-zero exit (e.g. insufficient history) → `None`
/// - empty / unparseable / non-finite stdout → `None`
pub(crate) fn calibrated_confidence(
    title: &Option<String>,
    files: &[String],
    class: &Option<String>,
) -> Option<policy::Level> {
    use harness_core::verdict::Determination;
    // Gate: no new flags → the calibrated path is entirely inert (no shell-out,
    // not even the resolver's `$PATH` probe).
    if title.is_none() && files.is_empty() && class.is_none() {
        return None;
    }
    match harness_core::plugin_bin::resolve("fugu-router") {
        Determination::Known(Some(program)) => {
            calibrated_confidence_via(&program, title, files, class)
        }
        Determination::Known(None) => None, // not installed → soft-skip
        Determination::Undetermined(why) => {
            eprintln!(
                "condukt: fugu-router could not be located ({}); calibrated confidence \
                 could not be determined, so confidence is clamped to low",
                why.as_str()
            );
            Some(policy::Level::Low)
        }
    }
}

/// The shell-out half of [`calibrated_confidence`], run against an already
/// resolved `program`. Split out so the soft-skip mapping is testable against
/// a bare name and a controlled `$PATH`, independent of the host's plugin cache.
fn calibrated_confidence_via(
    program: &Path,
    title: &Option<String>,
    files: &[String],
    class: &Option<String>,
) -> Option<policy::Level> {
    calibrated_confidence_via_with_env_path(program, title, files, class, None)
}

/// [`calibrated_confidence_via`] with an optional `PATH` for the CHILD only.
/// `None` (production) inherits this process's environment as before;
/// `Some(p)` sets `PATH=p` on the child, which on Unix is also what a bare
/// `program` is resolved against — so a test can hide `fugu-router` without
/// mutating the process-wide PATH (backlog 7c798579).
fn calibrated_confidence_via_with_env_path(
    program: &Path,
    title: &Option<String>,
    files: &[String],
    class: &Option<String>,
    child_path: Option<&std::ffi::OsStr>,
) -> Option<policy::Level> {
    let mut cmd = std::process::Command::new(program);
    if let Some(p) = child_path {
        cmd.env("PATH", p);
    }
    cmd.arg("confidence");
    if !files.is_empty() {
        cmd.args(["--files", &files.join(",")]);
    }
    if let Some(c) = class {
        cmd.args(["--class", c]);
    }
    // Title is a POSITIONAL argument (no --title flag), passed last after the
    // flags so clap accepts it as the trailing free-form title text.
    if let Some(t) = title {
        cmd.arg(t);
    }
    let out = cmd.output().ok()?; // spawn failed → soft-skip
    if !out.status.success() {
        return None; // error / insufficient history → fall back
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let score: f64 = raw.trim().parse().ok()?; // empty/unparseable → fall back
    if !score.is_finite() {
        return None; // NaN/±inf on stdout → fall back
    }
    Some(policy::Level::from_score(score))
}

#[cfg(test)]
mod calibrated_confidence_tests {
    use super::{calibrated_confidence, calibrated_confidence_via_with_env_path};

    /// The legacy invocation supplies none of the new flags: the calibrated
    /// path must be entirely inert (return `None`, no shell-out) so `decide`
    /// keeps using the self-reported `--confidence`. This pins the hard
    /// backward-compat gate without depending on fugu-router being present.
    #[test]
    fn no_new_flags_is_inert_and_falls_back() {
        assert_eq!(calibrated_confidence(&None, &[], &None), None);
    }

    /// With a flag supplied but fugu-router absent (or its `confidence`
    /// subcommand missing), the probe must fail-soft to `None` — never a hard
    /// error — so the caller falls back to `--confidence`.
    ///
    /// This is made HERMETIC by forcing the child's `PATH` to exclude any directory that
    /// actually contains a `fugu-router` executable, so the assertion holds
    /// regardless of ambient machine state (e.g. a dev box where fugu-router
    /// IS on PATH and its episode store has history would otherwise return
    /// `Some(..)`, per `calibrated_confidence`'s shell-out above). Every
    /// other directory (git, gh, tty, ...) stays resolvable.
    ///
    /// The filtered PATH is passed to the fugu-router CHILD only, via
    /// [`calibrated_confidence_via_with_env_path`]; the process-wide PATH is
    /// never mutated. A process-wide swap is visible to every concurrently
    /// spawning test thread and made their bare-name spawns fail with ENOENT
    /// (backlog 7c798579).
    #[test]
    fn flag_supplied_but_probe_unusable_falls_back() {
        let original_path = std::env::var("PATH").unwrap_or_default();
        let sep = if cfg!(windows) { ';' } else { ':' };
        let filtered: Vec<&str> = original_path
            .split(sep)
            .filter(|dir| !std::path::Path::new(dir).join("fugu-router").exists())
            .collect();
        let sep_str = sep.to_string();
        let filtered_path = filtered.join(sep_str.as_str());

        let title = Some("some task".to_string());
        // With fugu-router unresolvable on the child's PATH, `Command::output()`
        // fails to spawn → soft-skip → `None`, regardless of any ambient
        // fugu-router install / episode history on the host. Goes through
        // the `calibrated_confidence_via` shell-out on the bare name:
        // `calibrated_confidence` resolves the host's plugin cache first,
        // which this PATH filter cannot hide.
        assert_eq!(
            calibrated_confidence_via_with_env_path(
                std::path::Path::new("fugu-router"),
                &title,
                &[],
                &None,
                Some(std::ffi::OsStr::new(&filtered_path)),
            ),
            None
        );
    }
}

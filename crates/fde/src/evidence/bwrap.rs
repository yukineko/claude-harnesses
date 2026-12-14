//! Linux (WSL) evidence confinement with bubblewrap (backlog ab3d047d). See the
//! parent module's docs (step 6) for the contract.

use super::*;

/// The only places a Linux `bwrap` is looked up. `PATH` is deliberately never
/// consulted: a fake `bwrap` earlier on `PATH` could turn the confinement off.
#[cfg(target_os = "linux")]
const BWRAP_CANDIDATES: [&str; 2] = ["/usr/bin/bwrap", "/bin/bwrap"];

/// The first existing fixed-path bwrap, or `Undetermined`.
#[cfg(target_os = "linux")]
#[track_caller]
fn bwrap_path() -> Determination<PathBuf> {
    for c in BWRAP_CANDIDATES {
        let p = Path::new(c);
        if p.is_file() {
            return Determination::known(p.to_path_buf());
        }
    }
    Determination::undetermined(format!(
        "bubblewrap was not found at {BWRAP_CANDIDATES:?} (PATH is not searched), so the \
         evidence CMD cannot be confined and was not run"
    ))
}

/// bwrap arguments (before the program to run) for `set`: die with the
/// parent, everything read-only, then the allow-set writable. Entries that do
/// not exist (or cannot be stat'ed) are left out: bwrap cannot bind them, and
/// leaving one out only removes a write permission.
#[cfg(target_os = "linux")]
fn bwrap_args(set: &[Writable], smoke: bool) -> Vec<std::ffi::OsString> {
    use std::ffi::OsString;
    // `--ro-bind / /` makes the host /dev nodev (git then cannot open
    // /dev/urandom), so a fresh minimal /dev is mounted and made read-only
    // again; only the allow-set's /dev entries are writable afterwards.
    // `--proc` mounts a fresh procfs: the inherited one belongs to the outer
    // pid namespace, so a nested bwrap (fde evidence run inside fde evidence)
    // could not mount its own proc over it. `--unshare-pid` only for a smoke
    // requirement (fde-t11 R1): the first process of the new PID namespace
    // ending ends every process in it, `setsid` escapes included.
    let mut a: Vec<OsString> = [
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--remount-ro",
        "/dev",
        "--proc",
        "/proc",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    if smoke {
        a.push(OsString::from("--unshare-pid"));
    }
    for w in set {
        let (flag, path) = match w {
            Writable::Literal(p) => ("--dev-bind", p),
            Writable::Subpath(p) => ("--bind", p),
        };
        if !path.exists() {
            continue;
        }
        a.push(OsString::from(flag));
        a.push(path.clone().into_os_string());
        a.push(path.clone().into_os_string());
    }
    a
}

/// The probe script (`echo`, not `:`: a failed redirection on a special
/// builtin would end the shell instead of returning a status): `$1` is
/// writable (inside the allow-set), `$0` is not.
/// Exit 10 = the allowed write failed (bind broken), 11 = the forbidden write
/// succeeded (confinement not in effect), 0 = as required.
#[cfg(target_os = "linux")]
const ESCAPE_PROBE_SCRIPT: &str =
    "echo x > \"$1\" || exit 10; if echo x 2>/dev/null > \"$0\"; then exit 11; fi; exit 0";

/// Preflight (b): inside bwrap, a write outside the allow-set must fail and a
/// write into the private TMPDIR must succeed. The outside location is an
/// existing directory that is not under any allow-set subpath and where the
/// same write succeeds without bwrap (so a failure inside proves the
/// confinement, not an unwritable directory): the parent of the private
/// TMPDIR, else `$HOME`.
#[cfg(target_os = "linux")]
#[track_caller]
fn escape_probe(
    bwrap: &Path,
    args: &[std::ffi::OsString],
    set: &[Writable],
    private: &Path,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    setup: &dyn Fn(&mut Command),
) -> Determination<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = private.parent() {
        candidates.push(p.to_path_buf());
    }
    if let Some(h) = env("HOME").filter(|h| !h.is_empty()) {
        candidates.push(PathBuf::from(h));
    }
    let tag = format!(
        "fde-confine-probe-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    for cand in candidates {
        let Ok(dir) = std::fs::canonicalize(&cand) else {
            continue;
        };
        let covered = set
            .iter()
            .any(|w| matches!(w, Writable::Subpath(s) if dir.starts_with(s)));
        if covered || !dir.is_dir() {
            continue;
        }
        let marker = dir.join(&tag);
        // Control: the same write must work outside bwrap.
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&marker)
            .is_err()
        {
            continue;
        }
        let _ = std::fs::remove_file(&marker);
        let ok_file = private.join(&tag);
        let mut c = Command::new(bwrap);
        c.args(args)
            .arg("/bin/sh")
            .arg("-c")
            .arg(ESCAPE_PROBE_SCRIPT)
            .arg(&marker)
            .arg(&ok_file);
        setup(&mut c);
        let res = boundary::run_with_timeout(&mut c, PROBE_TIMEOUT);
        let leaked = marker.exists();
        if leaked {
            let _ = std::fs::remove_file(&marker);
        }
        let _ = std::fs::remove_file(&ok_file);
        return match res {
            Determination::Known(o) if o.code() == 0 && !leaked => Determination::known(()),
            Determination::Known(o) if o.code() == 11 || leaked => {
                Determination::undetermined(format!(
                    "the confinement preflight wrote {} from inside bwrap although it is outside \
                     the write allow-set: the confinement is not in effect, so the evidence CMD \
                     was not run and nothing is recorded",
                    marker.display()
                ))
            }
            Determination::Known(o) => {
                let tail: String = o.stderr().chars().take(400).collect();
                Determination::undetermined(format!(
                    "the confinement escape preflight exited {} (10 = the private TMPDIR was not \
                     writable inside bwrap), so the evidence CMD was not run and nothing is \
                     recorded. stderr: {}",
                    o.code(),
                    if tail.is_empty() { "<empty>" } else { &tail }
                ))
            }
            Determination::Undetermined(why) => Determination::undetermined(format!(
                "the confinement escape preflight could not run bwrap, so the evidence CMD was \
                 not run and nothing is recorded: {}",
                why.as_str()
            )),
        };
    }
    Determination::undetermined(
        "the confinement escape preflight found no existing, writable directory outside the \
         write allow-set to probe, so the evidence CMD was not run and nothing is recorded"
            .to_owned(),
    )
}

/// Linux counterpart of [`run_in_sandbox`]: the same allow-set under bwrap,
/// with the two preflights of the module docs before `cmd` runs.
#[cfg(target_os = "linux")]
#[track_caller]
pub(super) fn run_in_bwrap(
    cmd: &str,
    root: &Path,
    private: &Path,
    extra: &[PathBuf],
    smoke: Option<Duration>,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Determination<boundary::CommandOutput> {
    let mut set = match allow_set(root, private, env) {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    // N5: the human-configured `extra_write_paths` (already normalised).
    set.extend(extra.iter().cloned().map(Writable::Subpath));
    let bwrap = match bwrap_path() {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let args = bwrap_args(&set, smoke.is_some());
    let setup = |c: &mut Command| {
        harness_core::git_env::scrub(c);
        c.env("TMPDIR", private)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    };

    // Preflight (a): bwrap itself must start and run a program.
    let mut probe = Command::new(&bwrap);
    probe.args(&args).arg("/usr/bin/true");
    setup(&mut probe);
    match boundary::run_with_timeout(&mut probe, PROBE_TIMEOUT) {
        Determination::Known(o) if o.code() == 0 => {}
        Determination::Known(o) => {
            let tail: String = o.stderr().chars().take(400).collect();
            return Determination::undetermined(format!(
                "the confinement preflight `{} ... /usr/bin/true` exited {}, so the evidence CMD \
                 {cmd:?} was not run and nothing is recorded. stderr: {}",
                bwrap.display(),
                o.code(),
                if tail.is_empty() { "<empty>" } else { &tail }
            ));
        }
        Determination::Undetermined(why) => {
            return Determination::undetermined(format!(
                "the confinement preflight could not run bwrap ({}), so the evidence CMD \
                 {cmd:?} was not run and nothing is recorded: {}",
                bwrap.display(),
                why.as_str()
            ))
        }
    }
    // Preflight (b): a write outside the allow-set must fail.
    if let Determination::Undetermined(why) =
        escape_probe(&bwrap, &args, &set, private, env, &setup)
    {
        return Determination::Undetermined(why);
    }

    let mut c = Command::new(&bwrap);
    c.args(&args).arg("/bin/sh").arg("-c").arg(cmd);
    setup(&mut c);
    super::forward::cmd_launching();
    crate::smoke::run_or_plain(&mut c, smoke)
}

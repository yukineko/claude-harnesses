//! `overwatch audit verify|export` (want a14a2095, B6; rotation + failure
//! surfacing want c7db6dae): check and export the per-scope hash-chained audit
//! log written by `harness_core::audit`.
//!
//! Exit codes (the verdict is the exit code; silence is never "intact"):
//! 0 intact, 1 broken chain (`first bad seq: <n>`), 2 undetermined (absent,
//! empty, unreadable, non-UTF8, unparseable non-final line, unreadable failure
//! record), 3 intact but INCOMPLETE (`--dir` only: `<dir>/audit-failures`
//! records `append failures: N` dropped appends, so the chain is internally
//! consistent yet some verdicts never made it in).
//!
//! `--dir D` reads `D/audit.1.jsonl, audit.2.jsonl, ...` (numeric order) then
//! `D/audit.jsonl` as ONE chain; `--file F` verifies a single file.
//!
//! Known gap: deleting whole trailing lines is undetectable by the chain
//! alone; `verify` prints the head hash so it can be anchored externally.

use std::path::{Path, PathBuf};

use harness_core::audit::{load_dir, verify_bytes, Verification, FAILURES_FILE};

pub const EXIT_INTACT: i32 = 0;
pub const EXIT_BROKEN: i32 = 1;
pub const EXIT_UNDETERMINED: i32 = 2;
pub const EXIT_INCOMPLETE: i32 = 3;

/// What `--dir` / `--file` selected.
pub enum Target {
    Dir(PathBuf),
    File(PathBuf),
}

impl Target {
    fn display(&self) -> std::path::Display<'_> {
        match self {
            Target::Dir(p) | Target::File(p) => p.display(),
        }
    }
}

/// `--dir D` (holds `audit.jsonl` and rotated segments) or `--file F`.
pub fn resolve_target(dir: Option<PathBuf>, file: Option<PathBuf>) -> Result<Target, String> {
    match (dir, file) {
        (Some(d), None) => Ok(Target::Dir(d)),
        (None, Some(f)) => Ok(Target::File(f)),
        _ => Err("exactly one of --dir or --file is required".to_string()),
    }
}

/// Read and verify; `Ok((bytes, verdict))` only when the files were readable.
fn load(t: &Target) -> Result<(Vec<u8>, Verification), String> {
    match t {
        Target::Dir(d) => load_dir(d),
        Target::File(path) => match std::fs::read(path) {
            Ok(b) => {
                let v = verify_bytes(&b);
                Ok((b, v))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(format!("no audit log at {}", path.display()))
            }
            Err(e) => Err(format!("cannot read audit log {}: {e}", path.display())),
        },
    }
}

/// Number of dropped-append records in `<dir>/audit-failures` (non-empty
/// lines). Absent = 0; present but unreadable = `Err` (cannot tell).
fn failure_count(dir: &Path) -> Result<u64, String> {
    let p = dir.join(FAILURES_FILE);
    match std::fs::read(&p) {
        Ok(b) => Ok(String::from_utf8_lossy(&b)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count() as u64),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(format!("cannot read failure record {}: {e}", p.display())),
    }
}

/// Print the verdict for `v` and return its exit code.
fn report(t: &Target, v: &Verification) -> i32 {
    match v {
        Verification::Intact { entries, head } => {
            println!(
                "intact: {entries} entries, head hash {head} ({})",
                t.display()
            );
            EXIT_INTACT
        }
        Verification::Broken {
            first_bad_seq,
            reason,
        } => {
            println!("BROKEN chain in {}", t.display());
            println!("first bad seq: {first_bad_seq} ({reason})");
            eprintln!("first bad seq: {first_bad_seq}");
            EXIT_BROKEN
        }
        Verification::Undetermined(why) => {
            println!("UNDETERMINED ({}): {why}", t.display());
            eprintln!("undetermined: {why}");
            EXIT_UNDETERMINED
        }
    }
}

/// Fold the recorded append failures (`--dir` only) into the exit code `code`
/// of the chain verdict: intact + failures = 3, intact + unreadable record = 2;
/// a broken / undetermined chain keeps its code but still reports the count.
fn with_failures(t: &Target, code: i32) -> i32 {
    let Target::Dir(d) = t else {
        return code;
    };
    match failure_count(d) {
        Ok(0) => code,
        Ok(n) => {
            println!(
                "append failures: {n} (see {})",
                d.join(FAILURES_FILE).display()
            );
            eprintln!("append failures: {n}");
            if code == EXIT_INTACT {
                EXIT_INCOMPLETE
            } else {
                code
            }
        }
        Err(m) => {
            println!("UNDETERMINED: {m}");
            eprintln!("undetermined: {m}");
            if code == EXIT_INTACT {
                EXIT_UNDETERMINED
            } else {
                code
            }
        }
    }
}

/// `overwatch audit verify`. Returns the process exit code.
pub fn verify(dir: Option<PathBuf>, file: Option<PathBuf>) -> i32 {
    let t = match resolve_target(dir, file) {
        Ok(t) => t,
        Err(m) => {
            eprintln!("undetermined: {m}");
            return EXIT_UNDETERMINED;
        }
    };
    match load(&t) {
        Ok((_, v)) => {
            let code = report(&t, &v);
            with_failures(&t, code)
        }
        Err(m) => {
            println!("UNDETERMINED: {m}");
            eprintln!("undetermined: {m}");
            EXIT_UNDETERMINED
        }
    }
}

/// `overwatch audit export`: verify, and only for an intact AND complete chain
/// write `out` (all segments concatenated in chain order; for a single
/// unrotated file, byte-identical to it) via temp file in the same dir +
/// rename. Recorded append failures (exit 3) refuse the export like any other
/// non-intact verdict: an export is handed over as the record, and a record
/// known to be missing verdicts must not leave looking complete.
pub fn export(dir: Option<PathBuf>, file: Option<PathBuf>, out: &Path) -> i32 {
    let t = match resolve_target(dir, file) {
        Ok(t) => t,
        Err(m) => {
            eprintln!("undetermined: {m}");
            return EXIT_UNDETERMINED;
        }
    };
    let (bytes, v) = match load(&t) {
        Ok(x) => x,
        Err(m) => {
            println!("UNDETERMINED: {m}");
            eprintln!("undetermined: {m}");
            return EXIT_UNDETERMINED;
        }
    };
    let code = with_failures(&t, report(&t, &v));
    if code != EXIT_INTACT {
        eprintln!("export refused: nothing written to {}", out.display());
        return code;
    }
    match write_atomic(out, &bytes) {
        Ok(()) => {
            println!("exported to {}", out.display());
            EXIT_INTACT
        }
        Err(e) => {
            // Could not produce the artefact: that is "cannot tell", not success.
            eprintln!("undetermined: cannot write {}: {e}", out.display());
            EXIT_UNDETERMINED
        }
    }
}

fn write_atomic(out: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = out
        .file_name()
        .ok_or_else(|| std::io::Error::other("--out has no file name"))?
        .to_string_lossy()
        .into_owned();
    let tmp = dir.join(format!(".{name}.tmp.{}", std::process::id()));
    let r = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, out));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

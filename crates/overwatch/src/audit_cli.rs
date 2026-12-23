//! `overwatch audit verify|export` (want a14a2095, B6): check and export the
//! per-scope hash-chained audit log written by `harness_core::audit`.
//!
//! Exit codes (the verdict is the exit code; silence is never "intact"):
//! 0 intact, 1 broken chain (`first bad seq: <n>`), 2 undetermined (absent,
//! empty, unreadable, non-UTF8, unparseable non-final line).
//!
//! Known gap: deleting whole trailing lines is undetectable by the chain
//! alone; `verify` prints the head hash so it can be anchored externally.

use std::path::{Path, PathBuf};

use harness_core::audit::{verify_bytes, Verification, AUDIT_FILE};

pub const EXIT_INTACT: i32 = 0;
pub const EXIT_BROKEN: i32 = 1;
pub const EXIT_UNDETERMINED: i32 = 2;

/// `--dir D` (holds `audit.jsonl`) or `--file F`.
pub fn resolve_target(dir: Option<PathBuf>, file: Option<PathBuf>) -> Result<PathBuf, String> {
    match (dir, file) {
        (Some(d), None) => Ok(d.join(AUDIT_FILE)),
        (None, Some(f)) => Ok(f),
        _ => Err("exactly one of --dir or --file is required".to_string()),
    }
}

/// Read and verify; `Ok((bytes, verdict))` only when the file was readable.
fn load(path: &Path) -> Result<(Vec<u8>, Verification), String> {
    match std::fs::read(path) {
        Ok(b) => {
            let v = verify_bytes(&b);
            Ok((b, v))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("no audit log at {}", path.display()))
        }
        Err(e) => Err(format!("cannot read audit log {}: {e}", path.display())),
    }
}

/// Print the verdict for `v` and return its exit code.
fn report(path: &Path, v: &Verification) -> i32 {
    match v {
        Verification::Intact { entries, head } => {
            println!(
                "intact: {entries} entries, head hash {head} ({})",
                path.display()
            );
            EXIT_INTACT
        }
        Verification::Broken {
            first_bad_seq,
            reason,
        } => {
            println!("BROKEN chain in {}", path.display());
            println!("first bad seq: {first_bad_seq} ({reason})");
            eprintln!("first bad seq: {first_bad_seq}");
            EXIT_BROKEN
        }
        Verification::Undetermined(why) => {
            println!("UNDETERMINED ({}): {why}", path.display());
            eprintln!("undetermined: {why}");
            EXIT_UNDETERMINED
        }
    }
}

/// `overwatch audit verify`. Returns the process exit code.
pub fn verify(dir: Option<PathBuf>, file: Option<PathBuf>) -> i32 {
    let path = match resolve_target(dir, file) {
        Ok(p) => p,
        Err(m) => {
            eprintln!("undetermined: {m}");
            return EXIT_UNDETERMINED;
        }
    };
    match load(&path) {
        Ok((_, v)) => report(&path, &v),
        Err(m) => {
            println!("UNDETERMINED: {m}");
            eprintln!("undetermined: {m}");
            EXIT_UNDETERMINED
        }
    }
}

/// `overwatch audit export`: verify, and only for an intact chain write `out`
/// byte-identical to the source (temp file in the same dir + rename).
pub fn export(dir: Option<PathBuf>, file: Option<PathBuf>, out: &Path) -> i32 {
    let path = match resolve_target(dir, file) {
        Ok(p) => p,
        Err(m) => {
            eprintln!("undetermined: {m}");
            return EXIT_UNDETERMINED;
        }
    };
    let (bytes, v) = match load(&path) {
        Ok(x) => x,
        Err(m) => {
            println!("UNDETERMINED: {m}");
            eprintln!("undetermined: {m}");
            return EXIT_UNDETERMINED;
        }
    };
    let code = report(&path, &v);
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

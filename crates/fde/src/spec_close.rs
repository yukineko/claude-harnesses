//! `fde spec close <SPEC_DIR> --req <ID> --test <CMD> --red-rev <REV>`
//! (D fde-decide-093546898883): close a requirement that was implemented before
//! fde tracked it. CMD (whitespace-split argv, no shell) runs in the repo at HEAD
//! and must exit 0; REV must resolve to a commit that is an ancestor of HEAD.
//! Then ONE traceability row with the distinct result `合格(履歴RED)` is
//! appended (or replaces this requirement's earlier such row).
//!
//! The RED is a recorded claim, not an observation: nothing here checks that
//! CMD failed at REV, and the work tree is not checked for being clean at HEAD.
//! A new table has the seven columns of `fde deliver` without `kind` (absent = no guard rows).
//! The sha of REV goes into the `証跡ID` column as `履歴RED:<sha>`.
//!
//! Exit 1 = refused (CMD failed, REV unusable, unknown requirement);
//! exit 2 = undetermined (git, spec or csv cannot be read, CMD cannot be
//! spawned). Neither writes anything.

use std::path::Path;
use std::process::{Command, Stdio};

use harness_core::verdict::Determination;

use crate::deliver::csv_cell;
use crate::spec_pending::{parse_csv, resolve, HISTORY_RED};
use crate::{git, undetermined, EXIT_NEGATIVE};

const HEADER: [&str; 7] = [
    "要件ID",
    "試験コマンド",
    "結果",
    "終了コード",
    "コミット",
    "証跡ID",
    "要件fingerprint",
];

fn refuse(msg: impl std::fmt::Display) -> i32 {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "fde spec close: refused: {msg}");
    EXIT_NEGATIVE
}

fn git_out(dir: &Path, args: &[&str]) -> Result<(bool, String), String> {
    let mut cmd = git::path_git()?;
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_owned(),
    ))
}

pub(crate) fn run(spec_dir: &Path, req: &str, test: &str, red_rev: &str) -> i32 {
    match close(spec_dir, req, test, red_rev) {
        Ok(()) => 0,
        Err((code, msg)) => {
            if code == EXIT_NEGATIVE {
                refuse(msg)
            } else {
                undetermined(msg)
            }
        }
    }
}

type Fail = (i32, String);

fn undet<T>(m: impl ToString) -> Result<T, Fail> {
    Err((crate::EXIT_UNDETERMINED, m.to_string()))
}
fn refused<T>(m: impl Into<String>) -> Result<T, Fail> {
    Err((EXIT_NEGATIVE, m.into()))
}

fn close(spec_dir: &Path, req: &str, test: &str, red_rev: &str) -> Result<(), Fail> {
    let dir = match std::fs::canonicalize(spec_dir) {
        Ok(d) => d,
        Err(e) => return undet(format!("cannot read {}: {e}", spec_dir.display())),
    };
    let Some(name) = dir.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
        return undet("the spec directory has no name");
    };
    let root = match git::show_toplevel(&dir) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return undet(why),
    };
    let head = match git::head(&root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return undet(why),
    };
    let layout = match resolve(&dir, &name) {
        Ok(Some(l)) => l,
        Ok(None) => return undet("the spec directory is empty"),
        Err(why) => return undet(why),
    };
    let bytes = match std::fs::read(&layout.spec) {
        Ok(b) => b,
        Err(e) => return undet(format!("cannot read {}: {e}", layout.spec.display())),
    };
    let fps = match crate::change::fingerprints(&bytes) {
        Ok(f) => f,
        Err(why) => return undet(why),
    };
    let Some((_, fp)) = fps.into_iter().find(|(id, _)| id == req) else {
        return refused(format!("requirement {req:?} is not in the spec"));
    };
    let fp = match fp {
        Ok(fp) => fp,
        Err(e) => return undet(format!("requirement {req:?} has no fingerprint: {e:?}")),
    };

    // REV: a commit, and an ancestor of (or equal to) HEAD.
    let spec = format!("{red_rev}^{{commit}}");
    let red = match git_out(&root, &["rev-parse", "--verify", "--quiet", &spec]) {
        Err(why) => return undet(why),
        Ok((false, _)) => return refused(format!("{red_rev:?} does not resolve to a commit")),
        Ok((true, s)) => s,
    };
    match git::is_ancestor(&red, &head, &root) {
        Determination::Known(true) => {}
        Determination::Known(false) => {
            return refused(format!("{red_rev:?} is not an ancestor of HEAD"))
        }
        Determination::Undetermined(why) => return undet(why),
    }

    // The existing table must be readable before CMD is run.
    let old = match std::fs::read_to_string(&layout.trace) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return undet(format!("cannot read {}: {e}", layout.trace.display())),
    };
    let header: Vec<String> = match &old {
        None => HEADER.map(str::to_owned).to_vec(),
        Some(t) => table_header(t)?,
    };

    let argv: Vec<&str> = test.split_whitespace().collect();
    let Some((prog, rest)) = argv.split_first() else {
        return refused("--test is empty");
    };
    let status = Command::new(prog)
        .args(rest)
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status();
    match status {
        Err(e) => return undet(format!("cannot run {prog:?}: {e}")),
        Ok(s) if !s.success() => return refused(format!("the test command failed ({s})")),
        Ok(_) => {}
    }

    let value = |col: &str| -> String {
        match col {
            "要件ID" => req.to_owned(),
            "試験コマンド" => argv.join(" "),
            "結果" => HISTORY_RED.to_owned(),
            "終了コード" => "0".to_owned(),
            "コミット" => head.clone(),
            "証跡ID" => format!("履歴RED:{red}"),
            "要件fingerprint" => fp.clone(),
            _ => String::new(),
        }
    };
    let row = header
        .iter()
        .map(|c| csv_cell(&value(c)))
        .collect::<Vec<_>>()
        .join(",");

    let text = match old {
        None => format!("\u{feff}{}\r\n{row}\r\n", join_cells(&header)),
        Some(t) => {
            let mut kept = String::new();
            let mut first = true;
            for line in t.split_inclusive('\n') {
                if !first && replaces(line, &header, req) {
                    continue;
                }
                first = false;
                kept.push_str(line);
            }
            if !kept.ends_with('\n') {
                kept.push_str("\r\n");
            }
            format!("{kept}{row}\r\n")
        }
    };
    write_atomic(&layout.trace, &text).map_err(|e| (crate::EXIT_UNDETERMINED, e))
}

fn join_cells(cells: &[String]) -> String {
    cells
        .iter()
        .map(|c| csv_cell(c))
        .collect::<Vec<_>>()
        .join(",")
}

/// The header of an existing table; the whole table must parse with equal
/// row widths and carry every column this command fills.
fn table_header(t: &str) -> Result<Vec<String>, Fail> {
    let rows = match parse_csv(t.strip_prefix('\u{feff}').unwrap_or(t)) {
        Ok(r) => r,
        Err(why) => return undet(format!("traceability.csv: {why}")),
    };
    let Some(header) = rows.first().cloned() else {
        return undet("traceability.csv is empty");
    };
    for need in &HEADER {
        if !header.iter().any(|h| h == need) {
            return undet(format!("traceability.csv lacks the column {need}"));
        }
    }
    if rows.iter().any(|r| r.len() != header.len()) {
        return undet("traceability.csv has a row of the wrong width");
    }
    Ok(header)
}

/// Is `line` an earlier history-RED row of `req` (replaced by the new one)?
fn replaces(line: &str, header: &[String], req: &str) -> bool {
    let Ok(rows) = parse_csv(line) else {
        return false;
    };
    let (Some(id), Some(res)) = (
        header.iter().position(|h| h == "要件ID"),
        header.iter().position(|h| h == "結果"),
    ) else {
        return false;
    };
    rows.first().is_some_and(|r| {
        r.get(id).map(String::as_str) == Some(req)
            && r.get(res).map(String::as_str) == Some(HISTORY_RED)
    })
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let parent = path.parent().ok_or("traceability.csv has no parent")?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let tmp = parent.join(format!(".traceability.csv.tmp-{}", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {e}", path.display())
    })
}

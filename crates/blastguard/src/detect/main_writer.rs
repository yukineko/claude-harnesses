//! Main-tree rule for writer programs the engine does not model verb-by-verb
//! (user ruling 2026-12-15, backlog b5cf75f6: "影響が不明なものだけ Deny"; main is judged
//! by whether history can restore it). Seen from a linked worktree:
//!
//! * an archive extract (`tar -x`) whose destination directory is inside the main
//!   checkout, and an ex-script editor (`vim -es -c ...`, `vi`/`nvim`/`ex`) whose operand is
//!   inside it, can write anywhere there: the reach is unknown, so they are Deny. The
//!   `cd m && tar -xf a.tar` form is covered through the session cwd tracking.
//! * a writer whose destination is one named file (`sort -o F`, `patch F diff`,
//!   `rsync SRC F`, `gcp SRC F`, `curl -o F URL`) is Deny only when F is an existing
//!   UNTRACKED file of the main checkout; a tracked F stays Allow (recoverable).
//!
//! Every refusal carries [`crate::main_tree::UNRECOVERABLE_MARK`], the only mark the mission
//! filter keeps as Deny. The same programs on own-worktree paths are untouched, and a
//! main-tree state that cannot be determined is refused by `main_tree::refusal`
//! (restrictive side).

use super::fileops::positional_operands;
use super::Ctx;
use crate::model::Decision;

/// `Some(Deny)` when `cmd` is one of the writers above and reaches the main checkout
/// the way described in the module doc; `None` leaves the line to the other rules.
pub(super) fn main_tree_writer_deny(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Option<Decision> {
    let words = crate::detect::vars::quote_aware_words(&rest.join(" "));
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let mark = crate::main_tree::UNRECOVERABLE_MARK;
    let base = ctx.raw_base.as_deref();
    let refuse = |t: &str| crate::main_tree::refusal(ctx.scope, t, base, false);
    let tagged = |why: String| {
        let why = if why.contains(mark) {
            why
        } else {
            format!("{why} {mark}")
        };
        Decision::deny(format!("{cmd}: {why}"))
    };

    // Unbounded reach: any main-tree refusal is a Deny.
    let unbounded: Vec<&str> = match cmd {
        "tar" | "bsdtar" | "gtar" => tar_extract_dirs(&w)?,
        "vim" | "vi" | "nvim" | "ex" => ex_script_operands(&w)?,
        _ => Vec::new(),
    };
    if let Some(why) = unbounded.iter().find_map(|t| refuse(t)) {
        return Some(tagged(why));
    }

    // One named destination: Deny only when it is an existing untracked main-tree file.
    let named: Vec<&str> = match cmd {
        "sort" => flag_value(&w, &["-o", "--output"]),
        "curl" => flag_value(&w, &["-o", "--output"]),
        "patch" => {
            let mut t = flag_value(&w, &["-o", "--output"]);
            let pos = positional_operands(&w, &["-i", "-p", "-d", "-o", "-r", "-B", "-V", "-z"]);
            if pos.len() >= 2 {
                t.push(pos[0]);
            }
            t
        }
        "rsync" | "gcp" => {
            let pos = positional_operands(&w, &["-e", "--rsh", "--exclude", "--include"]);
            if pos.len() >= 2 {
                pos.last().copied().into_iter().collect()
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    named.iter().find_map(|t| {
        let why = refuse(t)?;
        why.contains(mark).then(|| tagged(why))
    })
}

/// Values of the value-taking options `names` (`-o X`, `-oX`, `--output X`, `--output=X`).
fn flag_value<'a>(w: &[&'a str], names: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let t = w[i];
        for n in names {
            if t == *n {
                if let Some(v) = w.get(i + 1) {
                    out.push(*v);
                }
            } else if let Some(v) = t.strip_prefix(&format!("{n}=")) {
                out.push(v);
            } else if !n.starts_with("--") && t.len() > n.len() && t.starts_with(n) {
                out.push(&t[n.len()..]);
            }
        }
        i += 1;
    }
    out
}

/// Destination directories of a `tar` extract (`-C DIR` / `--directory=DIR`, default
/// `.`); `None` when the invocation does not extract.
fn tar_extract_dirs<'a>(w: &[&'a str]) -> Option<Vec<&'a str>> {
    let extract = w.iter().enumerate().any(|(i, t)| {
        *t == "--extract"
            || *t == "--get"
            || (t.starts_with('-') && !t.starts_with("--") && t.contains('x'))
            || (i == 0 && !t.starts_with('-') && t.contains('x'))
    });
    if !extract {
        return None;
    }
    let mut dirs = flag_value(w, &["-C", "--directory"]);
    if dirs.is_empty() {
        dirs.push(".");
    }
    Some(dirs)
}

/// Operands of an ex-script editor invocation (`-es`/`-s`/`-c`/`--cmd`/`+cmd`); `None`
/// for a plain editor call.
fn ex_script_operands<'a>(w: &[&'a str]) -> Option<Vec<&'a str>> {
    let scripted = w
        .iter()
        .any(|t| matches!(*t, "-es" | "-Es" | "-s" | "-c" | "--cmd" | "-S") || t.starts_with('+'));
    if !scripted {
        return None;
    }
    let mut ops = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let t = w[i];
        if matches!(t, "-c" | "--cmd" | "-S" | "-u" | "-i" | "-V") {
            i += 2;
        } else if t.starts_with('-') || t.starts_with('+') {
            i += 1;
        } else {
            ops.push(t);
            i += 1;
        }
    }
    Some(ops)
}

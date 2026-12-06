//! Ruling 2026-12-05 (`node` is always Allow) covers the real `node` binary,
//! not a file this very command line planted under that name
//! (`cp /bin/sh ./node && ./node x.sh`, `env cp ...`, `tar -xf a.tar; ./node`)
//! and not a bare `node` whose PATH lookup the line changed or planted into
//! (`PATH=. node`, `export PATH=.; node`, `cp /bin/sh ~/bin/node; node`).
//!
//! The rule is an ALLOWLIST (user ruling 2026-12-05 for `.` / `source`, same
//! tables, no writer enumeration): [`line_unsafe_for_node`] is `false` only if
//! EVERY other simple command of the line (earlier, later, in loops, groups,
//! substitutions or function bodies) is a pure reader, a read-only `git`
//! ([`super::rustup::read_only_command`]) (another `node` / `adb` invocation
//! is not: it can plant `./node`); no command of the line assigns
//! `PATH` (env prefix or otherwise); and none writes a file by redirect
//! (except to `/dev/null`). Anything unreadable counts as unsafe, and the
//! `node` invocation then keeps its non-exempt verdict.
//!

use super::{RedirOp, RedirTarget, SimpleCommand, Value};

fn literal(v: &Value) -> Option<&str> {
    match v {
        Value::Literal(s) => Some(s.as_str()),
        _ => None,
    }
}

/// Case-folded basename of a literal word.
fn folded_base(v: &Value) -> Option<String> {
    literal(v).map(|s| s.rsplit('/').next().unwrap_or(s).to_ascii_lowercase())
}

/// A redirect of `c` that writes a file other than `/dev/null` (or whose
/// target cannot be read).
fn writes_file(c: &SimpleCommand) -> bool {
    c.redirects.iter().any(|r| {
        matches!(
            r.op,
            RedirOp::Out
                | RedirOp::Append
                | RedirOp::Clobber
                | RedirOp::InOut
                | RedirOp::OutErr
                | RedirOp::AppendOutErr
        ) && match &r.target {
            RedirTarget::Path(v) => literal(v) != Some("/dev/null"),
            _ => false,
        }
    })
}

/// Whether `c` (another command of the line) is acceptable next to a node
/// invocation.
fn other_is_safe(c: &SimpleCommand) -> bool {
    if writes_file(c) {
        return false;
    }
    let Some(head) = c.argv.first() else {
        return true;
    };
    let Some(base) = folded_base(&head.value) else {
        return false;
    };
    let words: Vec<&str> = c
        .argv
        .iter()
        .skip(1)
        .filter_map(|w| literal(&w.value))
        .collect();
    // Another node / adb invocation is NOT safe: its program text or a pull
    // may plant `./node` (`node -e 1; ./node`, `adb pull d .; ./node`).
    // Only a bare, folded command word can be an allowlisted reader.
    let bare = literal(&head.value).is_some_and(|h| !h.contains('/'));
    bare && super::rustup::read_only_command(&base, &words)
}

/// `commands[idx]` is a `node` invocation: whether the rest of the line
/// keeps it from the always-Allow ruling.
pub(super) fn line_unsafe_for_node(commands: &[SimpleCommand], idx: usize) -> bool {
    let assigns_path = |c: &SimpleCommand| c.assignments.iter().any(|(n, _)| n == "PATH");
    if commands.iter().any(assigns_path) {
        return true;
    }
    // Wrapper words before the node word (`env PATH=. node`).
    if let Some(c) = commands.get(idx) {
        let before = c
            .argv
            .iter()
            .take_while(|w| folded_base(&w.value).as_deref() != Some("node"));
        for w in before {
            match literal(&w.value) {
                Some(s) if s.starts_with("PATH=") => return true,
                Some(_) => {}
                None => return true,
            }
        }
    }
    commands
        .iter()
        .enumerate()
        .any(|(i, c)| i != idx && !other_is_safe(c))
}

/// Whether `word` (or its `key=VALUE` / `--opt=VALUE` value part) names `prog`,
/// its directory, a parent of either, or anything under the directory.
/// An undeterminable word counts as naming it (fail closed).
fn word_touches(cwd: &Value, hook_cwd: Option<&str>, word: &str, prog: &str, dir: &str) -> bool {
    let parts = [word, word.split_once('=').map_or("", |(_, v)| v)];
    parts.iter().any(|w| {
        if w.is_empty() || w.starts_with('-') && !w.contains('/') {
            return false;
        }
        // A spelling that embeds the program path or its directory
        // (`-o/usr/bin/node`) is treated as naming it.
        if w.contains(prog) || w.contains(dir) {
            return true;
        }
        // `cwd` Undetermined = the hook's own cwd (no `cd` applies).
        let base = match (cwd, hook_cwd) {
            (Value::Undetermined(_), Some(h)) => Value::Literal(h.to_string()),
            (Value::Undetermined(_), None) if !w.starts_with('/') => {
                // Hook cwd unknown: a relative spelling is placed by its last
                // component only (`cp evil adb` names `.../adb`).
                let want = prog.rsplit('/').next().unwrap_or(prog);
                return w.rsplit('/').next() == Some(want);
            }
            _ => cwd.clone(),
        };
        match super::eval::resolve_at(&base, Value::Literal((*w).to_string())) {
            Value::Literal(r) => {
                let r = r.trim_end_matches('/');
                let r = if r.is_empty() { "/" } else { r };
                let under = |a: &str, b: &str| {
                    a == b || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
                };
                // `r` is the program, a parent of it (dir-level write), or the
                // program's directory / something inside it.
                under(r, prog) || under(dir, r)
            }
            Value::Undetermined(_) => true,
        }
    })
}

/// Whether any command of the line may write to the trusted program `prog`
/// (an absolute lexical path): a redirect target or any operand of ANY command
/// that names `prog`, a parent of it, or anything in its directory. This is a
/// superset of the write-target set (every word is treated as a possible
/// target), so a writer the line spells in any form (`mv`, `cp`, `install`,
/// `ln`, `dd of=`, `curl -o`, `tar -C`, `cd DIR && cp x adb`) is caught, and an
/// undeterminable word or redirect target fails closed. The program word of the
/// invocation itself (`idx`, at `head`) and the head word of another command
/// that is itself a trusted tool path are not counted.
pub(super) fn line_may_plant(
    commands: &[SimpleCommand],
    idx: usize,
    head: usize,
    hook_cwd: Option<&str>,
    prog: &str,
    is_trusted_head: &dyn Fn(&str) -> bool,
) -> bool {
    let Some(dir) = prog
        .rsplit_once('/')
        .map(|(d, _)| if d.is_empty() { "/" } else { d })
    else {
        return true;
    };
    commands.iter().enumerate().any(|(i, c)| {
        let redirect_hit = c.redirects.iter().any(|r| match &r.target {
            RedirTarget::Path(v) => match v {
                Value::Literal(s) => word_touches(&c.cwd, hook_cwd, s, prog, dir),
                Value::Undetermined(_) => true,
            },
            _ => false,
        });
        redirect_hit
            || c.argv.iter().enumerate().any(|(j, w)| match &w.value {
                Value::Literal(s) => {
                    let is_head = if i == idx {
                        j == head
                    } else {
                        j == 0 && is_trusted_head(s)
                    };
                    !is_head && word_touches(&c.cwd, hook_cwd, s, prog, dir)
                }
                // An operand the invocation itself takes (`node <(echo hi)`) is
                // covered by the always-Allow ruling; elsewhere it fails closed.
                Value::Undetermined(_) => i != idx,
            })
    })
}

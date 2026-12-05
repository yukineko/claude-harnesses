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
//! ([`super::rustup::read_only_command`]), or another `node` / `adb`
//! invocation that names no `node` file; no command of the line assigns
//! `PATH` (env prefix or otherwise); and none writes a file by redirect
//! (except to `/dev/null`). Anything unreadable counts as unsafe, and the
//! `node` invocation then keeps its non-exempt verdict.
//!
//! Not covered (the ruling is no content judgement): the program text of
//! another `node` invocation of the line may itself copy a file to `./node`.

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
    if base == "node" || base == "adb" {
        // Every word must be readable and none may name a `node` file
        // (`adb pull /sdcard/node`).
        return words.len() + 1 == c.argv.len()
            && words.iter().all(|w| {
                w.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .map(str::to_ascii_lowercase)
                    != Some("node".to_string())
            });
    }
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

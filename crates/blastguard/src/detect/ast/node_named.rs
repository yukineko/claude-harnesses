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
    // `node --check|-c FILE` only parses FILE (user-approved, backlog c5257821):
    // it runs no program, so it cannot plant `./node`. Exactly this shape and
    // no env assignment (`NODE_OPTIONS=--require x` would load code).
    if bare
        && base == "node"
        && c.assignments.is_empty()
        && matches!(words.as_slice(), ["--check" | "-c", f] if !f.is_empty() && !f.starts_with('-'))
    {
        return true;
    }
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

/// `a` is `b` or a path-ancestor of `b` (both ASCII-case-folded, no trailing slash).
fn is_ancestor_or_same(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    a.is_empty() || a == b || b.strip_prefix(a).is_some_and(|rest| rest.starts_with('/'))
}

/// Whether `word` (or its `key=VALUE` / `--opt=VALUE` value part) names `prog`,
/// its directory, a parent of either, or anything under the directory.
/// `prog` / `dir` are ASCII-case-folded by the caller and every spelling is
/// folded here (APFS is case-insensitive: `~/.VOLTA/bin/node` is `~/.volta/...`).
/// An undeterminable word counts as naming it (fail closed).
fn word_touches(
    cwd: &Value,
    hook_cwd: Option<&str>,
    home: Option<&str>,
    word: &str,
    prog: &str,
    dir: &str,
) -> bool {
    // An option word may carry an attached path (`-o.volta/bin/node`,
    // `-o~/.volta/bin/node`, `-vo/x`): also test every suffix after the leading
    // dash (over-approximation), each with a leading `~` expanded.
    let mut cands: Vec<&str> = vec![word];
    if word.starts_with('-') {
        cands.extend(
            word.char_indices()
                .skip(1)
                .map(|(i, _)| word.get(i..).unwrap_or("")),
        );
    }
    cands.iter().any(|c| {
        if let Some(rest) = c.strip_prefix('~') {
            return match home {
                Some(h) => word_touches_one(
                    cwd,
                    hook_cwd,
                    &format!("{}{rest}", h.trim_end_matches('/')),
                    prog,
                    dir,
                ),
                None => true,
            };
        }
        word_touches_one(cwd, hook_cwd, c, prog, dir)
    })
}

/// One spelling of [`word_touches`].
fn word_touches_one(
    cwd: &Value,
    hook_cwd: Option<&str>,
    word: &str,
    prog: &str,
    dir: &str,
) -> bool {
    let word = word.to_ascii_lowercase();
    let parts = [word.as_str(), word.split_once('=').map_or("", |(_, v)| v)];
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
                let r = r.to_ascii_lowercase();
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

/// DATA: command names that write nothing when run with an implicit
/// working directory (no extraction, no checkout, no install). Anything else
/// running in the trusted directory or an ancestor of it makes the path
/// untrusted: `tar xf a.tar`, `unzip`, `cpio -i`, `git checkout` extract into
/// the cwd without naming the target.
const READ_ONLY_IN_CWD: &[&str] = &[
    "ls", "cat", "head", "tail", "grep", "egrep", "fgrep", "wc", "echo", "printf", "pwd", "true",
    "false", "test", "[", "stat", "which", "cd", "date", "uname", "whoami", "id", "basename",
    "dirname", "realpath", "readlink", "cut", "tr", "diff", "cmp",
];
// Deliberately absent: `sort -o`, `uniq IN OUT`, `file -C` (write a file by an
// option or operand) and `rg` (`--pre CMD` runs an arbitrary program). The
// property of every listed entry is "no option or operand makes it write a file
// or run another program" (checked entry by entry, 2026-12-06).

/// DATA: commands that run a program elsewhere or copy to a remote host; on
/// loopback the remote HOME is the local HOME (`scp evil localhost:.volta/bin/node`).
/// Any of these as a command head anywhere in the line makes a trusted path
/// untrusted.
const REMOTE_EXEC_OR_COPY: &[&str] = &[
    "ssh", "scp", "sftp", "rsync", "rclone", "mosh", "telnet", "nc", "socat",
];

/// HOME-row (user-writable prefix) trust check, an ALLOWLIST (ruling
/// 2026-12-06 after the deny-list rounds did not converge): true (= NOT
/// trusted) unless every other command of the line has a head that is,
/// byte for byte (no case folding, no path), an entry of [`READ_ONLY_IN_CWD`];
/// the cwd plays no part. Any undeterminable word anywhere (command / process
/// substitution, `$`), an undeterminable head, a non-ASCII byte, or a redirect
/// target naming the program, its directory or a parent also makes it true.
pub(super) fn home_row_plant(
    commands: &[SimpleCommand],
    idx: usize,
    hook_cwd: Option<&str>,
    home: Option<&str>,
    prog: &str,
) -> bool {
    let non_ascii = |v: &Value| matches!(v, Value::Literal(s) if !s.is_ascii());
    if !prog.is_ascii() {
        return true;
    }
    let prog = prog.to_ascii_lowercase();
    let prog = prog.as_str();
    let Some(dir) = prog
        .rsplit_once('/')
        .map(|(d, _)| if d.is_empty() { "/" } else { d })
    else {
        return true;
    };
    commands.iter().enumerate().any(|(i, c)| {
        let words_bad = c
            .argv
            .iter()
            .any(|w| matches!(w.value, Value::Undetermined(_)) || non_ascii(&w.value));
        let head_bad = i != idx
            && !c.argv.first().is_some_and(
                |w| matches!(&w.value, Value::Literal(s) if READ_ONLY_IN_CWD.contains(&s.as_str())),
            );
        let redirect_bad = c.redirects.iter().any(|r| match &r.target {
            RedirTarget::Path(Value::Literal(s)) => {
                !s.is_ascii() || word_touches(&c.cwd, hook_cwd, home, s, prog, dir)
            }
            RedirTarget::Path(Value::Undetermined(_)) => true,
            _ => false,
        });
        // A prefix assignment (`PATH=/tmp/evil cat x`, `FOO=1 adb devices`) or a
        // bare assignment statement changes what an allowlisted name runs.
        let assigns = !c.assignments.is_empty();
        words_bad || head_bad || redirect_bad || assigns
    })
}

/// A `[user@]host:path` word: a `:` before the first `/` that is not a URL
/// scheme (`scheme://`). Names a remote (or loopback) path.
fn is_remote_spec(w: &str) -> bool {
    let Some(colon) = w.find(':') else {
        return false;
    };
    // A host spelling has no whitespace and no quote (`node -e 'a: b'` is code).
    if colon == 0 || w.contains(char::is_whitespace) || w.contains(['"', '\'']) {
        return false;
    }
    if w.find('/').is_some_and(|slash| slash < colon) {
        return false;
    }
    !w.get(colon..).is_some_and(|rest| rest.starts_with("://"))
}

/// Whether `c` runs with an effective cwd that is the program's directory or an
/// ancestor of it (unknown cwd counts as an ancestor).
fn cwd_covers_dir(c: &SimpleCommand, hook_cwd: Option<&str>, dir: &str) -> bool {
    let cwd = match &c.cwd {
        Value::Literal(d) => Some(d.as_str()),
        Value::Undetermined(_) => hook_cwd,
    };
    match cwd {
        Some(d) if d.starts_with('/') => is_ancestor_or_same(&d.to_ascii_lowercase(), dir),
        _ => true,
    }
}

/// Whether any command of the line may write to the trusted program `prog`
/// (an absolute lexical path): a redirect target or any operand of ANY command
/// that names `prog`, a parent of it, or anything in its directory (compared
/// ASCII-case-folded). This is a superset of the write-target set (every word
/// is treated as a possible target), so a writer the line spells in any form
/// (`mv`, `cp`, `install`, `ln`, `dd of=`, `curl -o`, `tar -C`,
/// `cd DIR && cp x adb`) is caught, and an undeterminable word or redirect
/// target fails closed. A command that runs with the program's directory (or an
/// ancestor, or an unknown cwd) as its working directory must be in
/// [`READ_ONLY_IN_CWD`], since extractors write there without naming it. The
/// program word of the invocation itself (`idx`, at `head`) and the head word of
/// another command that is itself a trusted tool path are not counted.
pub(super) fn line_may_plant(
    commands: &[SimpleCommand],
    idx: usize,
    head: usize,
    hook_cwd: Option<&str>,
    home: Option<&str>,
    prog: &str,
    is_trusted_head: &dyn Fn(&str) -> bool,
) -> bool {
    // APFS folds Unicode case (`ſ` is `s`): a non-ASCII byte in the program
    // path or in any word of the line (mirrors `words::NON_ASCII_NAME`) cannot
    // be compared statically, so the path is not trusted.
    let non_ascii_word = |v: &Value| matches!(v, Value::Literal(s) if !s.is_ascii());
    if !prog.is_ascii()
        || commands.iter().any(|c| {
            c.argv.iter().any(|w| non_ascii_word(&w.value))
                || c.redirects
                    .iter()
                    .any(|r| matches!(&r.target, RedirTarget::Path(v) if non_ascii_word(v)))
        })
    {
        return true;
    }
    let remote_head = |c: &SimpleCommand| {
        c.argv.first().is_some_and(|w| match &w.value {
            Value::Literal(s) => {
                let b = s
                    .rsplit('/')
                    .next()
                    .unwrap_or(s.as_str())
                    .to_ascii_lowercase();
                REMOTE_EXEC_OR_COPY.contains(&b.as_str())
            }
            Value::Undetermined(_) => false,
        })
    };
    let remote_word = |c: &SimpleCommand| {
        c.argv
            .iter()
            .any(|w| matches!(&w.value, Value::Literal(s) if is_remote_spec(s)))
    };
    if commands.iter().any(|c| remote_head(c) || remote_word(c)) {
        return true;
    }
    let prog = prog.to_ascii_lowercase();
    let prog = prog.as_str();
    let Some(dir) = prog
        .rsplit_once('/')
        .map(|(d, _)| if d.is_empty() { "/" } else { d })
    else {
        return true;
    };
    commands.iter().enumerate().any(|(i, c)| {
        let redirect_hit = c.redirects.iter().any(|r| match &r.target {
            RedirTarget::Path(v) => match v {
                Value::Literal(s) => word_touches(&c.cwd, hook_cwd, home, s, prog, dir),
                Value::Undetermined(_) => true,
            },
            _ => false,
        });
        let head_trusted = c.argv.first().is_some_and(|w| match &w.value {
            Value::Literal(s) => is_trusted_head(s),
            Value::Undetermined(_) => false,
        });
        let implicit_write = i != idx
            && !head_trusted
            && !c.argv.is_empty()
            && cwd_covers_dir(c, hook_cwd, dir)
            && !c.argv.first().is_some_and(|w| match &w.value {
                Value::Literal(s) => {
                    READ_ONLY_IN_CWD.contains(&s.rsplit('/').next().unwrap_or(s.as_str()))
                }
                Value::Undetermined(_) => false,
            });
        redirect_hit
            || implicit_write
            || c.argv.iter().enumerate().any(|(j, w)| match &w.value {
                Value::Literal(s) => {
                    let is_head = if i == idx {
                        j == head
                    } else {
                        j == 0 && is_trusted_head(s)
                    };
                    !is_head && word_touches(&c.cwd, hook_cwd, home, s, prog, dir)
                }
                // An operand the invocation itself takes (`node <(echo hi)`) is
                // covered by the always-Allow ruling; elsewhere it fails closed.
                Value::Undetermined(_) => i != idx,
            })
    })
}

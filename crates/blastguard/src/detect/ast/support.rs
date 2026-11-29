//! Stateless helpers of the static evaluator (`eval.rs`): quoting / escape
//! decoding, lexical path joining, fd and stdin bookkeeping of redirections,
//! the `set` options that change nothing tracked, and what a pipeline stage
//! feeds the next one. None of them sees the evaluator's shell state; they
//! were split out of `eval.rs` to keep it under the repository's 2000-line
//! file cap (the behaviour is unchanged).

use super::{parse, Cause, FdTarget, RedirOp, RedirTarget, Redirect, SimpleCommand};
use super::{StdinSource, Value, Word};
use brush_parser::ast;
use brush_parser::word::WordPieceWithSource;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// `$'..'` with simple escapes only; anything else (`\x`, `\u`, octal, `\c`)
/// is `None`. With `hex` (the shared word-expansion facade only, so no legacy
/// verdict changes) `\xHH` (one or two hex digits) is decoded when it is a
/// non-NUL ASCII byte; any other byte value stays `None`.
pub(super) fn decode_ansi_c(s: &str, hex: bool) -> Option<String> {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match it.next()? {
            'x' if hex => {
                let mut n = 0u32;
                let mut digits = 0;
                while digits < 2 {
                    let Some(d) = it.peek().and_then(|c| c.to_digit(16)) else {
                        break;
                    };
                    n = n * 16 + d;
                    digits += 1;
                    it.next();
                }
                if digits == 0 || n == 0 || n > 0x7f {
                    return None;
                }
                char::from_u32(n)?
            }
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'a' => '\x07',
            'b' => '\x08',
            'e' | 'E' => '\x1b',
            'f' => '\x0c',
            'v' => '\x0b',
            '\\' => '\\',
            '\'' => '\'',
            '"' => '"',
            '?' => '?',
            _ => return None,
        });
    }
    Some(out)
}

/// The program inside backquotes: `\$`, `` \` ``, `\\` (and `\"` inside
/// double quotes) lose their backslash. The bool says whether anything
/// changed (then spans inside it are not exact).
pub(super) fn unescape_backquote(s: &str, in_dq: bool) -> (String, bool) {
    let mut out = String::new();
    let mut changed = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(&n) = it.peek() {
                if n == '$' || n == '`' || n == '\\' || (in_dq && n == '"') {
                    out.push(n);
                    it.next();
                    changed = true;
                    continue;
                }
            }
        }
        out.push(c);
    }
    (out, changed)
}

pub(super) fn parse_heredoc_contained(body: &str) -> Result<Vec<WordPieceWithSource>, Cause> {
    let options = parse::parser_options();
    match catch_unwind(AssertUnwindSafe(|| {
        brush_parser::word::parse_heredoc(body, &options)
    })) {
        Ok(Ok(pieces)) => Ok(pieces),
        Ok(Err(e)) => Err(Cause::Parse(e.to_string())),
        Err(_) => Err(Cause::Panic),
    }
}

/// `base` (absolute, normalised) + relative `rel`, lexically; `None` for a
/// `..` component or an empty `rel`.
pub(super) fn join_path(base: &str, rel: &str) -> Option<String> {
    if rel.is_empty() {
        return None;
    }
    let mut out = base.trim_end_matches('/').to_string();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p => {
                out.push('/');
                out.push_str(p);
            }
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    Some(out)
}

/// An absolute `cd` target, normalised (`.` and empty components dropped);
/// `None` for `..`.
pub(super) fn normalise_abs(p: &str) -> Option<String> {
    join_path("/", p.trim_start_matches('/')).or_else(|| {
        if p.trim_matches('/').is_empty() {
            Some("/".to_string())
        } else {
            None
        }
    })
}

/// Bash reads `<&N` / `>&N` with the word already dequoted.
pub(super) fn parse_fd_target(s: &str) -> Option<FdTarget> {
    if s == "-" {
        return Some(FdTarget::Close);
    }
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    if let Some(d) = s.strip_suffix('-') {
        if digits(d) {
            return d.parse().ok().map(FdTarget::Move);
        }
    }
    if digits(s) {
        return s.parse().ok().map(FdTarget::Number);
    }
    None
}

pub(super) fn conv_fd(fd: Option<ast::IoFd>) -> Result<Option<u32>, Cause> {
    fd.map(|n| {
        u32::try_from(n)
            .map_err(|_| Cause::Unsupported(format!("negative fd {n} in a redirection")))
    })
    .transpose()
}

/// What a redirection does to stdin (fd 0), applied in order.
pub(super) fn apply_stdin(stdin: &mut StdinSource, r: &Redirect) {
    let default_in = matches!(
        r.op,
        RedirOp::In | RedirOp::InOut | RedirOp::DupIn | RedirOp::HereDoc | RedirOp::HereString
    );
    let on_stdin = match r.fd {
        Some(0) => true,
        Some(_) => false,
        None => default_in,
    };
    if !on_stdin {
        return;
    }
    *stdin = match (r.op, &r.target) {
        (RedirOp::In | RedirOp::InOut, RedirTarget::Path(v)) => StdinSource::File(v.clone()),
        (RedirOp::In, RedirTarget::ProcessSubstitution) => StdinSource::FromCommand,
        (RedirOp::DupIn, RedirTarget::Fd(t)) => StdinSource::Fd(t.clone()),
        (RedirOp::HereDoc, RedirTarget::HereDoc(h)) => match &h.body {
            Value::Literal(b) => StdinSource::Literal(b.clone()),
            Value::Undetermined(r) => StdinSource::Undetermined(r.clone()),
        },
        (RedirOp::HereString, RedirTarget::HereString(v)) => match v {
            Value::Literal(s) => StdinSource::Literal(format!("{s}\n")),
            Value::Undetermined(r) => StdinSource::Undetermined(r.clone()),
        },
        _ => StdinSource::Undetermined("stdin: redirected in an unmodelled way".into()),
    };
}

/// `set` arguments that change nothing this evaluator tracks.
pub(super) fn set_is_harmless(args: &[Word]) -> bool {
    const SAFE_O: &[&str] = &[
        "errexit",
        "nounset",
        "pipefail",
        "xtrace",
        "verbose",
        "noglob",
        "noclobber",
        "errtrace",
        "functrace",
        "notify",
        "monitor",
        "hashall",
        "allexport",
    ];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let s = match &a.value {
            Value::Literal(s) => s.as_str(),
            Value::Undetermined(_) => return false,
        };
        if s == "--" {
            return true;
        }
        if s == "-o" || s == "+o" {
            match it.next().map(|w| &w.value) {
                Some(Value::Literal(o)) if SAFE_O.contains(&o.as_str()) => continue,
                _ => return false,
            }
        }
        let flags = match s.strip_prefix('-').or_else(|| s.strip_prefix('+')) {
            Some(f) if !f.is_empty() => f,
            _ => return false,
        };
        if !flags.chars().all(|c| "euxvfnhbmCBEHPTa".contains(c)) {
            return false;
        }
    }
    true
}

/// Whether an operand of the shell builtin `echo` is an OPTION: `-` then only
/// the letters `n`, `e`, `E` (`-n`, `-e`, `-E`, `-ne`, `-nEe` ...). User
/// ruling 2026-11-21 (backlog dd5c4fe9): any other leading-dash operand (`-x`,
/// `-rf`, `--`, a lone `-`) is literal text that `echo` prints.
pub(super) fn is_echo_option(a: &str) -> bool {
    a.len() > 1 && a.starts_with('-') && a.chars().skip(1).all(|c| "neE".contains(c))
}

/// What the next pipeline stage reads from a stage: `Literal` only for a
/// simple `echo` with literal operands and no option / backslash, the same
/// for `/bin/echo` / `/usr/bin/echo` but refusing ANY leading-`-` first
/// operand (GNU coreutils `echo` also takes `--help` / `--version`), or a
/// `printf` with one literal format holding only simple escapes, without
/// redirections; anything else is `FromCommand` (content not determined).
///
/// `/bin/echo` / `/usr/bin/echo` print their operands joined by spaces plus a
/// newline in both macOS BSD and GNU coreutils for such operands. A function
/// CAN be named `/bin/echo` (observed 2026-11-21 on macOS: `/bin/bash` and
/// `/bin/zsh` given `-c '/bin/echo() { printf "FUNC\n"; }; /bin/echo hi'`
/// printed `FUNC`), exactly as for a bare `echo`; a function definition on the
/// line keeps the B.5 analysis `Unsupported` ([`super::analyze`]). Any other
/// path (`/tmp/echo`, `./echo`) is `FromCommand`.
///
/// An `echo` whose stdout is redirected to `/dev/stdout` stays `FromCommand`
/// here: zsh (MULTIOS, the Bash tool's shell on macOS) then delivers the
/// output TWICE (observed 2026-11-21: `/bin/zsh -c 'echo hi > /dev/stdout |
/// od -c'` printed `h i \n h i \n`, `/bin/bash` the same command `h i \n`),
/// so no single literal is what the next stage reads. Table B.5 reads that
/// shape for a Deny only (`b5.rs::inert_backslash_echo_program`).
pub(super) fn piped_stdin(stage: Option<&SimpleCommand>) -> StdinSource {
    let sc = match stage {
        Some(sc) if sc.redirects.is_empty() => sc,
        _ => return StdinSource::FromCommand,
    };
    let mut lits = Vec::new();
    for w in &sc.argv {
        match &w.value {
            Value::Literal(s) => lits.push(s.as_str()),
            Value::Undetermined(_) => return StdinSource::FromCommand,
        }
    }
    let out = match lits.split_first() {
        Some((&"echo", args)) => {
            let opt = args.first().is_some_and(|a| is_echo_option(a));
            (!opt && !args.iter().any(|a| a.contains('\\')))
                .then(|| format!("{}\n", args.join(" ")))
        }
        Some((&("/bin/echo" | "/usr/bin/echo"), args)) => {
            let opt = args.first().is_some_and(|a| a.starts_with('-'));
            (!opt && !args.iter().any(|a| a.contains('\\')))
                .then(|| format!("{}\n", args.join(" ")))
        }
        Some((&"printf", [fmt])) if !fmt.starts_with('-') => printf_simple(fmt),
        _ => None,
    };
    out.map_or(StdinSource::FromCommand, StdinSource::Literal)
}

/// What a pipeline stage that is a brace group `{ …; }` (no redirection)
/// feeds the next stage: the concatenation of its members' [`piped_stdin`]
/// literals, only when EVERY member is a single simple command (no pipe,
/// `!`, `time`, group, loop …) and the members are joined by `;`, a newline or
/// `&&` (not `||`, not `&`). `members` is what the evaluator emitted while
/// evaluating the group, in order; it must hold exactly one command per member
/// (an expansion that runs a command, `echo $(date)`, adds more, and a dry
/// loop pass adds none), otherwise the output is `FromCommand`, never a guess.
pub(super) fn brace_group_stdin(
    group: &ast::BraceGroupCommand,
    members: &[SimpleCommand],
) -> StdinSource {
    let mut count = 0;
    let mut single = |p: &ast::Pipeline| -> bool {
        count += 1;
        p.timed.is_none() && !p.bang && matches!(p.seq.as_slice(), [ast::Command::Simple(_)])
    };
    for ast::CompoundListItem(and_or, sep) in &group.list.0 {
        let joined = matches!(sep, ast::SeparatorOperator::Sequence)
            && single(&and_or.first)
            && and_or
                .additional
                .iter()
                .all(|a| matches!(a, ast::AndOr::And(p) if single(p)));
        if !joined {
            return StdinSource::FromCommand;
        }
    }
    if count == 0 || members.len() != count {
        return StdinSource::FromCommand;
    }
    let mut out = String::new();
    for m in members {
        match piped_stdin(Some(m)) {
            StdinSource::Literal(t) => out.push_str(&t),
            _ => return StdinSource::FromCommand,
        }
    }
    StdinSource::Literal(out)
}

/// Whether redirection `r` sends fd 1 (fd omitted or `1`; `>`, `>|`, `>>`)
/// to the literal path `/dev/stdout` or `/dev/fd/1`, i.e. back to the stdout
/// the command already has. Any other redirection — another fd, another
/// path, `>&`, an undetermined target — is `false`.
pub(super) fn stdout_to_itself(r: &Redirect) -> bool {
    matches!(r.fd, None | Some(1))
        && matches!(r.op, RedirOp::Out | RedirOp::Clobber | RedirOp::Append)
        && matches!(&r.target, RedirTarget::Path(Value::Literal(p)) if p == "/dev/stdout" || p == "/dev/fd/1")
}

fn printf_simple(fmt: &str) -> Option<String> {
    let mut out = String::new();
    let mut it = fmt.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => out.push(match it.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'a' => '\x07',
                'b' => '\x08',
                'f' => '\x0c',
                'v' => '\x0b',
                '\\' => '\\',
                '"' => '"',
                '\'' => '\'',
                _ => return None,
            }),
            '%' => match it.next()? {
                '%' => out.push('%'),
                _ => return None,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

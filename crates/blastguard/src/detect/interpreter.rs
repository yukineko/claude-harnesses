use super::program_shape::{ProgramFeed, Shape};
use super::{
    analyze_shell_payload, confined_ask, glob_literal_prefix, has_glob_meta, is_redirect_token,
    is_short_flag, positional_operands, Ctx, Decision,
};
use crate::exclude;
use crate::facts::interpreter::{class, InterpreterFacts};

mod code_building;
mod comments;
pub(super) mod filter_chain;
pub(in crate::detect) use filter_chain::python_output_ends_in_filters;
pub(super) mod inert_literal;
mod invocation;
mod judge;
pub(super) mod literal_scan;
mod open_mode;
mod osascript;
mod python_escape;
mod python_file;
mod python_literal_target;
mod python_semantics;
mod python_written_files;
mod shell_calls;
#[cfg(test)]
mod unit_tests;
use code_building::code_building_marker;
#[cfg(test)]
use code_building::compile_call_is_regex_method;
use comments::strip_hash_comments;
use inert_literal::{has_dynamic_code_execution, inert_literal_bodies};
pub(super) use invocation::analyze_code_interpreter;
use osascript::osascript_app_delete;
pub(super) use osascript::osascript_program_delete;
pub(super) use python_file::{
    python_file_body_verdict, python_literal_text_never_runs, python_payload_gt_equals_is_operator,
    python_program_enters_stdin_console, python_program_only_prints, python_redirect_view,
    python_redirect_view_with, python_stdin_body_reading, python_written_program_verdict,
};
pub(super) use python_written_files::python_program_writes;
pub(super) use shell_calls::python_body_segment_verdict;

/// Non-shell interpreters that run an inline program supplied as a string
/// argument (e.g. `python3 -c "…"`, `perl -e "…"`). Like a shell's `-c`, this
/// lets `find -exec <interp> -c "<payload>"` run an arbitrary destructive
/// command per match, slipping past the literal `rm` token scan.
///
/// CA-blastguard-008: recognizes versioned basenames too (e.g. `python3.12`,
/// `perl5.36`) by stripping a trailing `\d+(\.\d+)*` version suffix from the
/// token before matching against the known unversioned stems. Without this, a
/// versioned interpreter invocation (`find -exec python3.12 -c "…" \;`) slips
/// past the check entirely.
///
/// daf7611b: `deno` (`deno eval …`), `bun` (`bun -e …`) and `osascript`
/// (`osascript -e '…'`, whose `do shell script "…"` hands a string to `sh`)
/// run an inline program exactly like `node -e`, and matched no arm at all —
/// `deno eval "Deno.removeSync(…, {recursive: true})"` was Allow. They are
/// judged by the same program audit ([`analyze_code_interpreter`]).
pub(super) fn is_code_interpreter(cmd: &str) -> bool {
    matches!(
        strip_version_suffix(cmd),
        "python"
            | "python2"
            | "python3"
            | "pypy"
            | "perl"
            | "ruby"
            | "node"
            | "nodejs"
            | "php"
            | "lua"
            | "deno"
            | "bun"
            | "osascript"
    )
}

/// Strip a trailing version suffix (`\d+(\.\d+)*`, e.g. `3.12`, `5`, `2.7`)
/// from a command basename, returning the bare stem (`python3.12` -> `python`,
/// `perl5.36` -> `perl`). If there is no trailing digit run, returns `cmd`
/// unchanged.
pub(super) fn strip_version_suffix(cmd: &str) -> &str {
    let bytes = cmd.as_bytes();
    let mut end = bytes.len();
    loop {
        // Find the start of a trailing digit run.
        let mut start = end;
        while start > 0 && bytes[start - 1].is_ascii_digit() {
            start -= 1;
        }
        if start == end {
            // No trailing digits at `end` — nothing more to strip.
            break;
        }
        end = start;
        // A `.` immediately before a digit run continues the version suffix
        // (e.g. the `.12` in `python3.12`) — strip it too and keep looking.
        if end > 0 && bytes[end - 1] == b'.' {
            end -= 1;
        } else {
            break;
        }
    }
    &cmd[..end]
}

/// The inline-eval flag letters that belong to THIS interpreter.
///
/// The union scan `c|e|r|p` this replaces was a shape match, not an audit: it
/// fired on flags the interpreter never sees. Measured before the fix —
/// `python3 -m pip install -r req.txt` and `python3 manage.py -p 8000` were
/// both `Deny`, because `-r` is pip's flag and `-p` is the app's. It also fired
/// on the `-rf` sitting inside an unrelated `rm -rf` payload, which made a
/// here-string test pass for a reason that had nothing to do with here-strings.
/// Asking each interpreter about its own spelling is the audit.
fn interpreter_eval_flag_letters(cmd: &str) -> &'static str {
    match strip_version_suffix(cmd) {
        "python" | "pypy" => "c",
        // Perl's `-e`/`-E` supply the program. `-n`/`-p` only WRAP one, so they
        // are an eval position solely in a bundle that also carries `e`/`E`.
        "perl" => "eE",
        "ruby" => "e",
        // Node's `-p` is `--print`, which evaluates its argument.
        "node" | "nodejs" => "ep",
        "php" => "r",
        "lua" => "e",
        // Bun: `-e`/`--eval`, and `-p`/`--print` evaluates too.
        "bun" => "ep",
        "osascript" => "e",
        // Deno's inline eval is the `eval` SUBCOMMAND (and `repl --eval`), not
        // a short flag; see `interpreter_inline_eval_pos`.
        _ => "",
    }
}

/// Options of THIS interpreter that take their value as the NEXT token.
///
/// The option scan in [`interpreter_inline_eval_pos`] stops at the first
/// non-flag token, reading it as the script path. A separate-form option
/// value (`osascript -l JavaScript -e …`, `python3 -W ignore -c …`,
/// `node -r mod -e …`) is not a script path; stopping there hid the eval flag
/// behind it and the program went unread. Skipping a value can only extend
/// the scan, so a miss in this list is the old behaviour, never a new Allow.
fn interpreter_value_flags(cmd: &str) -> &'static [&'static str] {
    match strip_version_suffix(cmd) {
        "python" | "python2" | "python3" | "pypy" => &["-W", "-X", "-Q"],
        "node" | "nodejs" => &[
            "-r",
            "--require",
            "--import",
            "--loader",
            "--experimental-loader",
            "--input-type",
            "-C",
            "--conditions",
        ],
        "bun" => &["-r", "--preload", "--cwd", "--config"],
        "ruby" => &["-I", "-r", "-C", "-E"],
        "perl" => &["-I"],
        "php" => &["-c", "-d", "-z"],
        "lua" => &["-l"],
        "osascript" => &["-l", "-s"],
        _ => &[],
    }
}

/// True if `tok` spells an inline-eval flag for an interpreter whose own
/// eval letters are `letters` (bundled short flags included: `-ic` is `-i`+`-c`).
fn is_inline_eval_flag_for(tok: &str, letters: &str) -> bool {
    if matches!(tok, "--eval" | "--print")
        || tok.starts_with("--eval=")
        || tok.starts_with("--print=")
    {
        return true;
    }
    if is_short_flag(tok) && tok.len() > 1 {
        return tok[1..].chars().any(|c| letters.contains(c));
    }
    false
}

/// Position in `rest` of the interpreter's OWN inline-eval flag, if any.
///
/// Scans only the interpreter's own options — the tokens before the first
/// operand. `-m <module>`, a bare `-` (read the program from stdin), `--`, and
/// the first non-flag token (a script path) each hand the remaining argv to a
/// CHILD program, whose flags say nothing about how the interpreter itself was
/// invoked. Scanning all of `rest` was the defect; see
/// [`interpreter_eval_flag_letters`] for the measured false Denies.
pub(in crate::detect) fn interpreter_inline_eval_pos(cmd: &str, rest: &[&str]) -> Option<usize> {
    let letters = interpreter_eval_flag_letters(cmd);
    // Deno has no eval LETTER: its inline program follows the `eval`
    // subcommand, or `repl --eval`.
    let deno = strip_version_suffix(cmd) == "deno";
    if letters.is_empty() && !deno {
        return None;
    }
    let value_flags = interpreter_value_flags(cmd);
    let mut i = 0;
    while i < rest.len() {
        let tok = rest[i];
        if is_redirect_token(tok) {
            i += 1;
            continue;
        }
        if is_inline_eval_flag_for(tok, letters) {
            return Some(i);
        }
        if tok == "--" || tok == "-" {
            return None;
        }
        if value_flags.contains(&tok) {
            i += 2;
            continue;
        }
        if tok.starts_with("--") {
            i += 1;
            continue;
        }
        if is_short_flag(tok) {
            // `-m` takes a module name; everything after it is that module's
            // own argv. (Deno and osascript have no `-m`.)
            if tok[1..].contains('m') && !deno {
                return None;
            }
            i += 1;
            continue;
        }
        if deno {
            match tok {
                // `deno eval <code>`: the operand after the subcommand is the
                // program.
                "eval" => return Some(i),
                // `deno repl --eval <code>`: keep scanning its options.
                "repl" => {
                    i += 1;
                    continue;
                }
                _ => return None,
            }
        }
        // First non-flag token: the script path. The interpreter's own options
        // are over.
        return None;
    }
    None
}

/// Interpreter-language destructive calls, which have no shell spelling and so
/// are invisible to [`analyze_shell_payload`]. `shutil.rmtree('/')` deletes a
/// tree without ever naming `rm`.
/// Bare-builtin spellings are listed WITH their following punctuation (`unlink `,
/// `unlink(`) so an identifier that merely contains the word does not match.
/// Perl's `unlink glob "*"` has no dot-qualified form at all, which is why a
/// list of only `os.`/`shutil.`/`fs.` methods left it unjudged.
const INTERPRETER_DESTRUCTIVE_CALLS: &[&str] = &[
    "rmtree",
    "rm_rf",
    "remove_entry",
    "removedirs",
    "os.remove",
    // Node's fs API is usually reached through `require('fs').rmSync(…)`, so
    // the receiver is not spelled `fs.` at all — match the distinctive method
    // names on their own.
    "rmsync",
    "unlinksync",
    // Deno's `Deno.remove(path, {recursive: true})` / `Deno.removeSync`.
    "deno.remove",
    "rmdirsync",
    "fs.rm(",
    "file.delete",
    "dir.delete",
    // Bare builtins must be followed by something that OPENS AN ARGUMENT.
    // `"unlink "` on its own matched the English sentence
    // `echo 'please unlink (later)' | python3`, and the gate then named a
    // finding it had not observed — the reason claimed the program deletes
    // files when the program was prose. A reason that asserts an unobserved
    // finding is the §4 failure aimed at the human reading it.
    "unlink(",
    "unlink;",
    "unlink glob",
    "unlink $",
    "unlink @",
    "unlink \"",
    "unlink '",
    "rmdir(",
    "rmdir $",
    "rmdir \"",
    "rmdir '",
    // Ruby's receiver-qualified form. `unlink(`/`unlink "` do not match
    // `File.unlink f`, where the argument is a bare block variable — measured
    // reaching Allow on 2026-09-09 as
    // `Dir[…].each { |f| File.unlink f }` while its `FileUtils.rm_rf` twin
    // denied. Same hazard, different spelling.
    "file.unlink",
    "file.delete",
];

/// Interpreter-level calls that OVERWRITE or TRUNCATE a file the program NAMES.
///
/// Kept apart from [`INTERPRETER_DESTRUCTIVE_CALLS`] because these are not
/// destructive by themselves. Writing a file is exactly the thing the operator
/// ruled must NOT be surfaced (「よみかきに一々許可をもとめるのは…無駄」) — what
/// decides is the OBJECT, not the verb: overwriting a tracked, clean file costs
/// a `git restore`, and overwriting an Obsidian note costs the note. So a hit
/// here does not decide anything on its own; it only turns on the recoverability
/// probe over the same payload's string literals.
///
/// That is why this list being short is not the v0.2.57 mistake. A miss leaves
/// the payload exactly where it was — read, descended, and judged by every other
/// rule — rather than allowing it.
const INTERPRETER_WRITE_CALLS: &[&str] = &[
    "os.truncate(",
    ".truncate(",
    // Perl spells them as bare functions (backlog 1f6e5e90).
    "truncate(",
    "sysopen(",
    "ftruncate(",
    "copyfile(",
    "copyfileobj(",
    "shutil.copy2(",
    "o_wronly",
    "o_rdwr",
    "o_trunc",
    "o_creat",
    "o_append",
    "writefilesync(",
    // Backlog 569b9b9d: node's append APIs and pathlib's write methods write
    // the path they name exactly like `writeFileSync` / `open(p,'w')`.
    "appendfilesync(",
    "appendfile(",
    ".write_text(",
    ".write_bytes(",
    "createwritestream(",
    "file.write(",
    // `open(path, <mode>)` is NOT decided by these spellings any more: every
    // `open(`-family call's mode is parsed by `open_mode::write_capable_open`
    // (append/update/create/keyword/undetermined modes included, backlog
    // 6cac93af). The `'w'` spellings below stay as a net for non-`open` calls
    // taking a mode operand (`zipfile.ZipFile(p,'w')`). They are matched WITH
    // their quotes so an identifier ending in `w` cannot match.
    ",'w')",
    ", 'w')",
    ",\"w\")",
    ", \"w\")",
    ",'wb')",
    ", 'wb')",
    ",\"wb\")",
    ", \"wb\")",
    ",'w+')",
    ", 'w+')",
    ",'wb+')",
    ", 'wb+')",
    ",'w'",
    ",'wb'",
];

/// True when `candidate` names an EXISTING DIRECTORY and nothing in `payload`
/// can write into a directory operand — so the literal cannot be what the
/// program's write call overwrites.
///
/// Backlog b85f6d5d: `l.startswith('//')` beside `open(p,'w')` was denied as
/// "it writes `//`", because `//` is `/` to the probe and `/` is in no work
/// tree. `open(dir, 'w')`, `os.truncate(dir)`, `copyfile(_, dir)` and
/// `writeFileSync(dir)` all fail on a directory (EISDIR), so a directory
/// literal is not their target. `shutil.copy2(src, dir)` DOES write into a
/// directory (`dir/<basename>`), so when the program spells it this answers
/// `false` for an UNPADDED literal and the literal is probed exactly as before.
///
/// Backlog 8bb1cec8: under `shutil.copy2(` a literal with leading or trailing
/// whitespace is not that exception. `copy2` (Python) receives the string
/// verbatim, so `" / "` names the relative path `" / "`, never the directory
/// `/` the trimmed candidate resolves to; such a literal is in practice the
/// path-join operator `new / "target"` paired out of the program by
/// [`quoted_string_literals`], and probing its trimmed form reported "it
/// writes `/`" with recoverability facts about the filesystem root. A padded
/// directory literal is therefore treated like any other directory literal:
/// not a write target. `literal` is the untrimmed text; `candidate` its trim.
///
/// A path whose kind cannot be read (`metadata` fails, relative with no base)
/// is also `false`: unknown stays on the probing side.
fn names_unwritable_directory(
    literal: &str,
    candidate: &str,
    payload: &str,
    base: Option<&str>,
) -> bool {
    if payload.to_ascii_lowercase().contains("shutil.copy2(") && literal == candidate {
        return false;
    }
    crate::reversible::resolve(candidate, base)
        .and_then(|p| std::fs::metadata(p).ok())
        .is_some_and(|m| m.is_dir())
}

/// The overwrite-shaped call in `payload`, if any. Case-folded for the same
/// reason as [`interpreter_destructive_call`].
///
/// Two sources, either one suffices: the fixed spellings in
/// [`INTERPRETER_WRITE_CALLS`], and the STRUCTURAL mode judgement of every
/// `open(...)`-family call in [`open_mode::write_capable_open`] (backlog
/// 6cac93af) — a literal mode containing `w`/`a`/`x`/`+` (or Perl's `>`) is
/// write-capable, a non-zero integer mode/flags is write-capable, a mode that
/// cannot be determined statically is treated as write-capable, and so is any
/// program that uses the name `open` other than as a call (an import or
/// alias); an absent or read-only mode (`'r'`, `'rb'`, `'rt'`) is not.
/// `python_code` says `payload` is known Python program text, which lets that
/// judgement look only at code tokens (see the module doc of `open_mode`).
fn interpreter_write_call(payload: &str, python_code: bool) -> Option<&'static str> {
    let lowered = payload.to_ascii_lowercase();
    INTERPRETER_WRITE_CALLS
        .iter()
        .find(|needle| lowered.contains(**needle))
        .copied()
        .or_else(|| open_mode::write_capable_open(payload, python_code))
}

/// Whether EVERY occurrence of `literal` in `payload` is positively a
/// read-only `open(...)` whose result is consumed by a read — the only case in
/// which the recoverability probe may skip that literal (backlog 658b7839).
///
/// Why: [`interpreter_write_call`] answers "does this program write anywhere",
/// not "which literal is written". Without this, `json.load(open('A'))` next to
/// an unrelated `open(other,'w')` had `A` probed and reported as the `,'w')`
/// target.
///
/// Accepted, per occurrence of the raw text `literal` (not only quoted ones —
/// any occurrence outside the shape rejects):
/// - it is quoted exactly as `'literal'` or `"literal"`, the opening quote
///   immediately preceded by bare `open(` (the char before `open` is not an
///   identifier char or `.`, so `io.open(`, `os.open(`, `fopen(`, f-strings and
///   byte/raw prefixes are all rejected);
/// - the closing quote is followed by `)` or by an explicit read mode
///   `,'r')` / `, 'r')` / `,'rb')` / `, 'rb')` (or the double-quoted twins);
/// - that open call is then consumed by a read: immediately followed by
///   `.read(`, `.readline(` or `.readlines(`, or it is the sole argument of a
///   `load(` call (`json.load(open('A'))`), `load` itself not being the tail
///   of a longer identifier, or it is the iterable of a `for` loop header
///   `for <name> in open('A'):` ([`for_loop_header_before`]).
///
/// Rejected (keeps probing): zero occurrences, `with open('A') as f:` (the
/// handle escapes and `f.name` could feed a write), `open('A').name`, any
/// write/append mode, keyword args, assignment `x='A'`, or anything else.
///
/// What this does NOT prove: that the program never writes `A` through some
/// spelling that does not contain the literal text (e.g. a path rebuilt by
/// concatenation). Such a program already evades the probe whether or not this
/// helper exists, since the probe only sees whole literals; this helper only
/// removes the misattribution and never turns a reject into an allow on its
/// own.
fn literal_is_read_only_open(literal: &str, payload: &str) -> bool {
    if literal.is_empty() {
        return false;
    }
    let bytes = payload.as_bytes();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut seen = 0usize;
    let mut from = 0usize;
    while let Some(rel) = payload[from..].find(literal) {
        let start = from + rel;
        let end = start + literal.len();
        seen += 1;
        // Advance one char (not one match) so overlapping occurrences are
        // inspected too.
        from = start + payload[start..].chars().next().map_or(1, char::len_utf8);

        // Quoted exactly by a matching quote pair.
        let Some(&q) = start.checked_sub(1).and_then(|i| bytes.get(i)) else {
            return false;
        };
        if (q != b'\'' && q != b'"') || bytes.get(end) != Some(&q) {
            return false;
        }
        // Bare `open(` directly before the opening quote.
        let quote_at = start - 1;
        let Some(open_at) = quote_at.checked_sub("open(".len()) else {
            return false;
        };
        if &payload.as_bytes()[open_at..quote_at] != b"open(" {
            return false;
        }
        if open_at > 0 {
            let prev = bytes[open_at - 1];
            if is_ident(prev) || prev == b'.' {
                return false;
            }
        }
        // `)` or an explicit read mode closes the call.
        let after_quote = &payload[end + 1..];
        let qc = q as char;
        let close_len = [
            ")".to_string(),
            format!(",{qc}r{qc})"),
            format!(", {qc}r{qc})"),
            format!(",{qc}rb{qc})"),
            format!(", {qc}rb{qc})"),
        ]
        .iter()
        .find(|c| after_quote.starts_with(c.as_str()))
        .map(String::len);
        let Some(close_len) = close_len else {
            return false;
        };
        let after_call = &after_quote[close_len..];
        // Consumed by a read.
        let read_after = [".read(", ".readline(", ".readlines("]
            .iter()
            .any(|r| after_call.starts_with(r));
        let load_around = after_call.starts_with(')') && payload[..open_at].ends_with("load(") && {
            let load_at = open_at - "load(".len();
            load_at == 0 || !is_ident(bytes[load_at - 1])
        };
        let iterated = after_call.starts_with(':') && for_loop_header_before(&payload[..open_at]);
        if !(read_after || load_around || iterated) {
            return false;
        }
    }
    seen > 0
}

/// True when `before` (the program text up to a bare `open(`) ends with the
/// header `for <name> in ` of a Python `for` loop: `for` at the start of the
/// text or after whitespace, ONE plain identifier as the loop target (no
/// tuple, attribute or subscript), and single spaces around it. The loop then
/// iterates the file's lines; the handle is never bound to a name, so nothing
/// can reach it to write (backlog b0de2710, C). Any other spelling answers
/// false and keeps the literal probed.
fn for_loop_header_before(before: &str) -> bool {
    let Some(rest) = before.strip_suffix(" in ") else {
        return false;
    };
    let name_len = rest
        .bytes()
        .rev()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    let (head, name) = rest.split_at(rest.len() - name_len);
    if name.is_empty() || name.as_bytes()[0].is_ascii_digit() {
        return false;
    }
    let Some(head) = head.strip_suffix("for ") else {
        return false;
    };
    head.is_empty() || head.ends_with(char::is_whitespace)
}

/// The destructive interpreter-level call in `payload`, if any. Case-folded
/// because `FileUtils.rm_rf` and `fileutils.rm_rf` are the same hazard.
fn interpreter_destructive_call(payload: &str) -> Option<&'static str> {
    let lowered = payload.to_ascii_lowercase();
    INTERPRETER_DESTRUCTIVE_CALLS
        .iter()
        .find(|needle| lowered.contains(**needle))
        .copied()
}

/// Every [`INTERPRETER_DESTRUCTIVE_CALLS`] spelling present in `payload`
/// (case-folded). [`interpreter_destructive_call`] returns only the first; the
/// inert-literal downgrade must hold for ALL of them, or a second spelling in
/// code would ride along with the first one's string-only proof.
fn interpreter_destructive_calls(payload: &str) -> Vec<&'static str> {
    let lowered = payload.to_ascii_lowercase();
    INTERPRETER_DESTRUCTIVE_CALLS
        .iter()
        .filter(|needle| lowered.contains(**needle))
        .copied()
        .collect()
}

/// git subcommands that destroy the object store itself.
///
/// Separate from the irreversible-device table (`device_call`) because `git` never
/// reaches that arm — it has its own [`analyze_git`] — and because these are the specific
/// commands that invalidate the assumption [`crate::reversible`] runs on. That
/// module answers "these bytes are recoverable" with "git has a copy"; these
/// three commands are how the copy stops existing.
///
/// Returns the [`crate::facts::git::seen_class`] word naming which one was
/// observed; the weight and the wording are the `git-irreversible-*` rules' in
/// `rules/git.toml`.
pub(super) fn irreversible_git_subcommand(sub: &str, args: &[&str]) -> Option<&'static str> {
    let joined = args.join(" ");
    match sub {
        "gc" if joined.contains("--prune=now") || joined.contains("--prune=all") => {
            Some(crate::facts::git::seen_class::GC_PRUNE)
        }
        "reflog" if args.first() == Some(&"expire") && joined.contains("--expire=now") => {
            Some(crate::facts::git::seen_class::REFLOG_EXPIRE)
        }
        "filter-branch" | "filter-repo" => Some(crate::facts::git::seen_class::HISTORY_REWRITE),
        _ => None,
    }
}

/// Ask when any positional operand names a protected gate/config path.
///
/// This is the GATE-DISABLING axis, and it is deliberately independent of
/// recoverability: `.githooks/pre-commit` is tracked by git and trivially
/// restored, and must STILL be surfaced, because a gate that got quietly
/// rewritten makes every verdict after it worthless. The operator's ruling
/// removed friction from the recoverability axis; it did not touch this one
/// (「破壊的な変更を暗黙に実施しないこと」).
///
/// `unknown_verb_protected_ask` cannot be reused for either caller: it returns a
/// flat `Allow` for anything `is_code_interpreter` matches, and it is not
/// reached at all once a command word resolves to nothing nameable.
fn protected_operand_ask(head: &str, rest: &[&str], operands_are_files: bool) -> Option<Decision> {
    for op in positional_operands(rest, &[]) {
        if !has_glob_meta(op) {
            if exclude::touches_protected(op) {
                let mut facts = InterpreterFacts::new(class::PROTECTED_OPERAND);
                facts.head = head.to_string();
                facts.operand = op.to_string();
                return Some(judge::judge(&facts));
            }
            continue;
        }
        if let Some(prefix) = glob_literal_prefix(op) {
            if exclude::touches_protected(&prefix) {
                let mut facts = InterpreterFacts::new(class::PROTECTED_GLOB_PREFIX);
                facts.head = head.to_string();
                facts.operand = op.to_string();
                facts.path = prefix.to_string();
                return Some(judge::judge(&facts));
            }
            continue;
        }
        // A pattern with no literal prefix (`?githooks/pre-commit`, `*`) was
        // never TESTED against the protected set — the test was not applicable.
        // v0.2.57 wrote `unwrap_or(false)` here and so reported untested as
        // unprotected, which is how `perl -i -pe s/.*// ?githooks/pre-commit`
        // got through. §3: an absent answer resolves to the restrictive side,
        // and it still does — but only for a caller whose operands really are
        // file operands.
        //
        // TWO CORRECTIONS, both measured 2026-09-09 over 2045 real Bash
        // commands, and both about this branch specifically.
        //
        // 1. THE REASON WAS FALSE. This branch means "blastguard could not test
        //    this token"; it was reporting "`{op}` IS a protected gate/config
        //    path". Those are different statements and the second was never
        //    observed — a reason asserting an unmade finding is the §4 failure
        //    aimed squarely at the human reading the block. The text below now
        //    says which of the two actually happened.
        //
        // 2. IT WAS NOT ALWAYS LOOKING AT OPERANDS. Tokens arrive here already
        //    whitespace-split with quoting stripped, so an inline-eval payload
        //    turns into a fistful of code words — and `[` is a glob
        //    metacharacter. `len(d['task']))` denoises to `len(d[task]))`,
        //    which has glob meta and no literal DIRECTORY prefix, so it was
        //    reported as an untested protected path. Eleven asks in the sample
        //    were exactly this, each naming a Python fragment as a gate file.
        //    `operands_are_files` is how a caller states that its trailing
        //    tokens are really file operands: an in-place editor
        //    (`perl -i -pe … ?githooks/pre-commit`) rewrites what it is handed
        //    and passes `true`; a plain `python3 -c '…'` cannot tell an operand
        //    from a word of its own program and passes `false`.
        //
        // The residual that leaves is narrow and named: `python3 -c '…'
        // ?githooks/x` reaches Allow unless the program's own string literals
        // name the path, which `interpreter_code_verdict` checks separately.
        if operands_are_files {
            let mut facts = InterpreterFacts::new(class::PROTECTED_GLOB_OPAQUE);
            facts.head = head.to_string();
            facts.operand = op.to_string();
            return Some(judge::judge(&facts));
        }
    }
    None
}

/// True when the interpreter was told to REWRITE the files it is handed rather
/// than merely read them: `perl -i`, `perl -pi -e`, `ruby -i.bak`, `sed -i`,
/// and the `--in-place` long spelling.
///
/// Only these commands make the trailing tokens file operands with certainty,
/// which is what [`protected_operand_ask`] needs before it can fail closed on a
/// glob it could not test. `python3 -i` is deliberately NOT here: python's `-i`
/// means "drop to an interactive prompt afterwards" and says nothing about
/// operands, so folding it in would re-open the false-reason asks this
/// distinction exists to close.
fn interpreter_edits_in_place(cmd: &str, rest: &[&str]) -> bool {
    let base = cmd.rsplit('/').next().unwrap_or(cmd);
    let stem = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if !matches!(stem, "perl" | "ruby" | "sed" | "gsed") {
        return false;
    }
    rest.iter().any(|t| {
        if let Some(long) = t.strip_prefix("--") {
            return long == "in-place" || long.starts_with("in-place=");
        }
        match t.strip_prefix('-') {
            // A bundled short-flag run. `-i`, `-pi`, `-i.bak` all edit in place.
            Some(letters) => {
                !letters.is_empty() && letters.starts_with(|c: char| c != '-') && {
                    let head: String = letters
                        .chars()
                        .take_while(|c| c.is_ascii_alphabetic())
                        .collect();
                    head.contains('i')
                }
            }
            None => false,
        }
    })
}

/// Closing delimiter for a Perl/Ruby generic-quote opener.
///
/// The bracket pairs close with their mirror; every other punctuation character
/// closes with itself (`q!…!`, `q/…/`, `%w|…|`).
fn generic_quote_close(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '{' => Some('}'),
        '[' => Some(']'),
        '<' => Some('>'),
        c if c.is_ascii_punctuation() && !c.is_alphanumeric() && c != '_' => Some(c),
        _ => None,
    }
}

/// True when the character before a generic-quote operator lets it BE an
/// operator rather than the tail of an identifier. `q(` inside `unique_q(x)` is
/// part of a name; `system q(…)` is a quote.
fn generic_quote_can_start(prev: Option<char>) -> bool {
    !matches!(prev, Some(c) if c.is_alphanumeric() || c == '_' || c == '$' || c == '@' || c == '%')
}

/// Bodies of Perl/Ruby **generic quotes** — `q(…)`, `qq{…}`, `qw[…]`, `qx/…/`,
/// `%q(…)`, `%Q{…}`, `%w[…]`, `%x(…)`.
///
/// THIS IS THE HOLE THAT SHIPPED IN v0.2.57 AND WAS REVERTED IN v0.2.58.
/// [`quoted_string_literals`] knew exactly three delimiters — `"`, `'`, `` ` ``
/// — so `perl -e "system 'mkfs /dev/sda'"` was denied while
/// `perl -e "system q(mkfs /dev/sda)"` was not. The SAME hazard, and the
/// spelling of the quote decided the verdict. The descent simply could not
/// reach the body, and "could not reach" was resolving to the permissive side.
///
/// Adding a second denylist of effect tokens (what v0.2.57 did) does not fix
/// this and cannot: the defect is a blind spot in the DESCENT, so the repair
/// belongs in the descent. With the body extracted, the shell analyser that
/// already judges `bash -c` payloads reaches it unchanged — no new judgment,
/// and no new list to keep complete.
///
/// Nesting is tracked for the four bracket pairs, so `qw(a (b) c)` yields the
/// whole body rather than stopping at the inner `)`. Every returned slice is a
/// strict substring of `payload`, which is what keeps the caller's descent
/// terminating.
fn generic_quote_literals(payload: &str) -> Vec<String> {
    // Longest first: `qq` and `%q` must win over `q` at the same position.
    const OPS: &[&str] = &[
        "%q", "%Q", "%w", "%W", "%i", "%I", "%x", "%r", "%s", "qq", "qw", "qr", "qx", "q", "%",
    ];
    let bytes = payload.as_bytes();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    'scan: while i < payload.len() {
        if !payload.is_char_boundary(i) {
            i += 1;
            continue;
        }
        for op in OPS {
            if !payload[i..].starts_with(op) {
                continue;
            }
            let prev = payload[..i].chars().next_back();
            if !generic_quote_can_start(prev) {
                continue;
            }
            // A bare `%` is the modulo/format operator far more often than it
            // is a quote, so it only counts when a BRACKET follows it —
            // `x % (y)` is arithmetic, `%(…)` is not written that way in
            // practice, so require a bracket AND a non-space before nothing.
            let after = i + op.len();
            let Some(open) = payload[after..].chars().next() else {
                continue;
            };
            if *op == "%" && !matches!(open, '(' | '{' | '[') {
                continue;
            }
            let Some(close) = generic_quote_close(open) else {
                continue;
            };
            let body_start = after + open.len_utf8();
            let nests = matches!(open, '(' | '{' | '[' | '<');
            let mut depth = 1usize;
            let mut j = body_start;
            while j < payload.len() {
                let Some(c) = payload[j..].chars().next() else {
                    break;
                };
                if c == '\\' {
                    j += c.len_utf8();
                    if let Some(esc) = payload[j..].chars().next() {
                        j += esc.len_utf8();
                    }
                    continue;
                }
                if nests && c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        let inner = &payload[body_start..j];
                        if !inner.trim().is_empty() && !out.iter().any(|p| p == inner) {
                            out.push(inner.to_string());
                        }
                        i = j + c.len_utf8();
                        continue 'scan;
                    }
                }
                j += c.len_utf8();
            }
            // Unterminated: nothing reliable to extract, and skipping the
            // operator is what lets the outer scan keep making progress.
            break;
        }
        i += payload[i..].chars().next().map_or(1, char::len_utf8);
        let _ = bytes;
    }
    out
}

/// The quoted string literals inside an interpreter program. A destructive
/// SHELL command reaches the system through one of these
/// (`os.system("mkfs /dev/sda")`, `` `rm -rf /` ``), so each literal is handed
/// to the shell analyser that already judges `bash -c` payloads.
///
/// Covers the three ASCII quotes plus every Perl/Ruby generic quote (see
/// [`generic_quote_literals`] for why the latter is not optional).
pub(super) fn quoted_string_literals(payload: &str) -> Vec<String> {
    let mut out = generic_quote_literals(payload);
    // Membership in a set, not a scan of `out`: the scan made a program with n
    // literals O(n^2) (b37bc26c). `out` keeps its order and its content.
    let mut seen: std::collections::HashSet<String> = out.iter().cloned().collect();
    let mut chars = payload.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !matches!(c, '"' | '\'' | '`') {
            continue;
        }
        let mut end = None;
        for (i, d) in chars.by_ref() {
            if d == c {
                end = Some(i);
                break;
            }
        }
        if let Some(end) = end {
            let inner = &payload[start + c.len_utf8()..end];
            if !inner.trim().is_empty() && !seen.contains(inner) {
                seen.insert(inner.to_string());
                out.push(inner.to_string());
            }
        }
    }
    out
}

/// The string literals an `exec(` / `eval(` / `compile(` call in the python
/// program `src` runs, decoded: each is python code to be judged as a program
/// of its own ([`python_semantics::wrapped_program_texts`]).
pub(super) fn wrapped_program_texts(src: &str) -> Vec<String> {
    python_semantics::wrapped_program_texts(src)
}

/// Which reader runs the program [`interpreter_code_verdict`] judges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PythonReader {
    /// Not Python (another interpreter, or a reader not known to be Python).
    NotPython,
    /// `python -c '…'`: the inline-eval program.
    InlineEval,
    /// A program `python` reads from stdin (a here-document, a here-string,
    /// `/dev/stdin`, a pipe).
    Stdin,
}

/// What [`Ctx::program_text_redirects`] points at while
/// [`interpreter_code_verdict`] runs its shell pass over program text.
pub(super) struct ProgramTextSink {
    /// The R2 rows: truncating redirects whose target cannot be determined,
    /// recorded instead of denied (see [`Ctx::program_text_redirects`]).
    pub(super) rows: std::cell::RefCell<Vec<String>>,
    /// True ONLY for an inline PYTHON program the Python tokenizer showed never
    /// hands a string to a shell or a process (#1626, user ruling 2026-11-07;
    /// see "PYTHON STRINGS ARE DATA" on [`interpreter_code_verdict`]). Then a
    /// truncating redirect with a DETERMINABLE target, which the redirect arm
    /// would otherwise deny on its recoverability, is not denied: it is a `>`
    /// inside a Python string, or Python's comparison operator. Undeterminable
    /// targets still become R2 rows (an Ask), and every earlier refusal of the
    /// redirect arm (protected path, system directory, unplaceable target)
    /// still applies.
    pub(super) redirects_are_data: bool,
    /// True ONLY for an inline Python program ([`PythonReader::InlineEval`])
    /// in which EVERY `>=` / `>>=` is Python operator syntax outside string
    /// literals and comments ([`python_payload_gt_equals_is_operator`]; an untokenisable
    /// program answers false). This is the LITERAL half of the `=word`
    /// carve-out; the other half is WHERE the output goes
    /// ([`Ctx::python_output_is_filtered`], review R79-1): the whole command line
    /// must be one python stage ending at the terminal or in a chain of pure text
    /// filters (cat without a file, cut, head, tail, grep, wc, sort, uniq, tr, jq,
    /// less), with no redirection and no other segment (`&&`, `;`, `||`). Only
    /// when BOTH hold is a `=word` redirect target found in the program text (zsh
    /// equals expansion) dropped as a Python comparison. Otherwise the candidate
    /// is kept (deny): Python may print a `>=word` it wrote in a literal or BUILT
    /// at runtime (`'>'+'=ls'`, `chr(62)+chr(61)`), undecidable to rule out, for a
    /// shell to run (`> s.sh && sh s.sh`, `| ssh host`). This governs `=word`
    /// targets only; other targets follow `redirects_are_data`.
    pub(super) equals_word_is_operator: bool,
    /// True ONLY when the program text being re-scanned as shell is PYTHON
    /// (a [`PythonReader`] other than `NotPython`), so it is text a shell
    /// never executes. False for a shell program (`bash <<< '…'`, `echo '…' |
    /// bash`, whose text IS shell code) and for any reader not known to be
    /// Python: those keep every shell judgement, including the fail-closed one
    /// for a redirect whose target cannot be determined (backlog 62f55091).
    pub(super) program_is_python: bool,
}

/// Judge interpreter code that this command will execute.
///
/// The arm this replaces returned a flat `Deny` on the SHAPE of the invocation,
/// without ever reading the program — `python3 -c "print(1)"` was denied with a
/// reason ("can run an arbitrary destructive command") that was a statement
/// about the shape, not a finding about the command. A gate's job is to audit
/// the action: if the program demonstrably destroys something, that is a
/// `Deny`; if it cannot be shown to, the honest verdict is `Ask` — "NOT a
/// verdict about the command, it is a refusal to guess" (`model.rs`). With no
/// human present `Decision::hardened` collapses the Ask to Deny anyway, so the
/// restrictive resolution still holds; what changes is that a real finding is
/// no longer indistinguishable from a shrug.
///
/// UNDETERMINABLE REDIRECTS IN PROGRAM TEXT (user ruling R2, 2026-10-14). The
/// shell pass over the program text reads every `>` as a redirect, so
/// `print(1 > 0)` or `s = 'x > \`y\`'` used to be DENIED as a truncating
/// redirect onto a file it could not name. When that is the ONLY Deny the
/// program text produces, the verdict is an Ask carrying [`RECOMMEND_NO`] —
/// not Allow: the `>` cannot be shown not to be a redirect. A Deny found
/// anywhere else (a destructive call, a shell command inside a literal such as
/// `os.system("echo hi > /etc/hosts")`, an existing unrecoverable target)
/// still wins. When another Ask is the result, the redirect finding and the
/// marker are appended to it, so the downgrade never disappears from the
/// reason.
///
/// PYTHON STRINGS ARE DATA (#1626, user ruling 2026-11-07). `python` is true
/// only for an inline-eval PYTHON program (`python3 -c '…'`). When, in
/// addition, every payload passes
/// [`python_file::python_strings_never_reach_a_shell`] (read with the Python
/// tokenizer) and no payload carries a [`SHELL_STRING_EXEC_MARKERS`] or
/// dynamic-execution marker anywhere, the shell pass runs with
/// [`ProgramTextSink::redirects_are_data`]: a `>` whose target IS determinable is
/// not denied, because in that program it is a string's contents or Python's
/// comparison operator — `python3 -c 's="> F"; print(s)'` is Allow. Any other
/// program (one that does not tokenise, imports a module outside the
/// allowlist, or references a runner) is judged exactly as before; an
/// undeterminable target still resolves to the R2 Ask; every other check is
/// unchanged. `strings_are_data` (only from the `python3 - <<'EOF'` audit,
/// [`python_file::python_stdin_body_reading`]) stops the descent at layer 0:
/// the parser showed no string of that program reaches a shell or a process.
///
/// `reader` says whether PYTHON reads the layer-0 program
/// ([`PythonReader`]). `python` above is [`PythonReader::InlineEval`] only;
/// the Python literal reading (backlog 47b20647) applies to both Python
/// readers: each non-raw literal's decoded value is judged as well, and a
/// literal that is not fully decoded (`\N{…}`, a malformed escape) is judged
/// by [`python_literal_target::unknown_literal_target_verdict`].
pub(super) fn interpreter_code_verdict(
    shape: &Shape,
    payloads: &[String],
    depth: usize,
    ctx: &Ctx<'_>,
    expansion_possible: bool,
    reader: PythonReader,
    strings_are_data: bool,
) -> Decision {
    // b37bc26c: a layer-0 program may not spend the WHOLE per-command budget.
    // Its text is judged piece by piece (every string literal / line is one
    // `detect_bash` visit), so a ~3000-line body used all of it and the
    // command's OTHER parts (a `bash <(…)` tail judged afterwards) then met an
    // exhausted budget and came back as an Ask instead of their own Deny. The
    // program is therefore run on the caller's remaining budget MINUS
    // [`PROGRAM_BUDGET_RESERVE`], which stays for the rest of the command; a
    // body that exhausts its share gets the budget Ask (fail-closed). What the
    // program spent is CHARGED BACK to the caller's budget, so the D4 bound is
    // still one budget per command (a fresh budget per program would cost
    // (programs + 1) x MAX_ANALYSIS_NODES, so k sequential programs could pass
    // the hook timeout). With no more than the reserve left the program just
    // shares the caller's budget as before. Nested layers (`depth > 0`) share
    // the program's budget.
    if depth != 0 {
        return interpreter_code_verdict_in_budget(
            shape,
            payloads,
            depth,
            ctx,
            expansion_possible,
            reader,
            strings_are_data,
        );
    }
    let total_outer = super::budget::command_nodes_left();
    let total_share = total_outer.map(|t| {
        if t > PROGRAM_BUDGET_RESERVE_TOTAL {
            t - PROGRAM_BUDGET_RESERVE_TOTAL
        } else {
            t
        }
    });
    super::budget::set_command_nodes(total_share);
    let outer = super::ANALYSIS_BUDGET.with(|b| b.get());
    let share = if outer > PROGRAM_BUDGET_RESERVE {
        outer - PROGRAM_BUDGET_RESERVE
    } else {
        outer
    };
    super::ANALYSIS_BUDGET.with(|b| b.set(share));
    let verdict = interpreter_code_verdict_in_budget(
        shape,
        payloads,
        depth,
        ctx,
        expansion_possible,
        reader,
        strings_are_data,
    );
    let left = super::ANALYSIS_BUDGET.with(|b| b.get());
    super::ANALYSIS_BUDGET.with(|b| b.set(outer - (share - left.min(share))));
    if let (Some(t), Some(s)) = (total_outer, total_share) {
        let left_t = super::budget::command_nodes_left().unwrap_or(0);
        super::budget::set_command_nodes(Some(t - (s - left_t.min(s))));
    }
    verdict
}

/// Nodes of the per-reading budget a layer-0 program never touches, kept for
/// the rest of the command (see [`interpreter_code_verdict`], b37bc26c).
const PROGRAM_BUDGET_RESERVE: u32 = 200;

/// The same for the per-command total of nested visits
/// ([`super::budget::MAX_COMMAND_NODES`]).
const PROGRAM_BUDGET_RESERVE_TOTAL: u32 = 300;

fn interpreter_code_verdict_in_budget(
    shape: &Shape,
    payloads: &[String],
    depth: usize,
    ctx: &Ctx<'_>,
    expansion_possible: bool,
    reader: PythonReader,
    strings_are_data: bool,
) -> Decision {
    let python = reader == PythonReader::InlineEval;
    let python_reader = !matches!(reader, PythonReader::NotPython);
    // Python ends a line at CR and CRLF too (backlog a66c115c); every reader
    // below ends one only at `\n`, so a Python program is judged as CPython
    // reads it ([`python_file::python_newlines`]).
    let translated: Vec<String>;
    let payloads = if python_reader {
        translated = payloads
            .iter()
            .map(|p| python_file::python_newlines(p).into_owned())
            .collect();
        &translated[..]
    } else {
        payloads
    };
    let redirects = ProgramTextSink {
        program_is_python: python_reader,
        rows: std::cell::RefCell::new(Vec::new()),
        redirects_are_data: python
            && !payloads.is_empty()
            && payloads.iter().all(|p| {
                !runs_shell_strings(p)
                    && !has_dynamic_code_execution(p)
                    && python_file::python_strings_never_reach_a_shell(p)
            }),
        equals_word_is_operator: python
            && !payloads.is_empty()
            && payloads
                .iter()
                .all(|p| python_payload_gt_equals_is_operator(p, payloads)),
    };
    let program_ctx = Ctx {
        program_text_redirects: Some(&redirects),
        ..ctx.clone()
    };
    let mentions = Mentions::default();
    let verdict = interpreter_program_verdict(
        shape,
        payloads,
        depth,
        ctx,
        &program_ctx,
        (expansion_possible, strings_are_data, python, python_reader),
        &mentions,
    );
    // A destructive spelling that `inert_literal_bodies` showed sits only inside
    // plain, non-interpolating quoted literals of the layer-0 program, with no
    // dynamic-execution marker anywhere in it (backlog 27795e6e). Recorded
    // during the scan rather than returned from it, so a Deny found anywhere
    // else — an unrecoverable write, a shell command, a deeper layer — still
    // outranks it (model.rs). Otherwise it is an Ask, never Allow: the marker
    // list is a heuristic, so blastguard cannot show the string is never run.
    let verdict = match (mentions.string.get(), verdict) {
        (_, Decision::Deny(reason)) => Decision::Deny(reason),
        (None, v) => v,
        (Some(call), v) => judge_finding(
            &v,
            shape,
            (class::INERT_LITERAL, class::INERT_LITERAL_MARKED),
            call,
            "",
        ),
    };
    // A destructive spelling seen ONLY inside what reads as a `#` comment
    // (backlog 6798f47d). Not a Deny — the reason would claim a call nobody
    // observed — and not silence either: `strip_hash_comments` is not a parser
    // for the program's language, so a misread comment cannot be shown to be
    // inert. A Deny found elsewhere still wins.
    let verdict = match (mentions.comment.get(), verdict) {
        (_, Decision::Deny(reason)) => Decision::Deny(reason),
        (None, v) => v,
        (Some(call), v) => judge_finding(
            &v,
            shape,
            (class::COMMENT_MENTION, class::COMMENT_MENTION_MARKED),
            call,
            "",
        ),
    };
    let redirects = redirects.rows.into_inner();
    let Some(first) = redirects.first() else {
        return verdict;
    };
    match verdict {
        Decision::Deny(reason) => Decision::Deny(reason),
        v => judge_finding(
            &v,
            shape,
            (
                class::REDIRECT_UNDETERMINED,
                class::REDIRECT_UNDETERMINED_MARKED,
            ),
            "",
            first,
        ),
    }
}

/// The stdin-program Deny (user ruling 2026-12-02) for a caller that observed
/// the feed itself (`ast/b5.rs`): `detail` is its own inner reason, relayed
/// verbatim in front of the rule's ruling text.
pub(super) fn judge_stdin_program_denied(detail: String) -> Decision {
    let mut facts = InterpreterFacts::new(class::STDIN_PROGRAM_DENIED);
    facts.detail = detail;
    judge::judge(&facts)
}

/// The refusal of `heredoc_data::judged_with_python_body_replaced` when no
/// stand-in line can replace a python-stdin here-document body: the observation
/// only, the Ask and its text are `rules/interpreter.toml`.
pub(super) fn judge_python_stdin_body_no_stand_in() -> Decision {
    judge::judge(&InterpreterFacts::new(class::PYTHON_STDIN_BODY_NO_STAND_IN))
}

/// Judge one "only seen in a literal / comment / `>` row" finding through the
/// interpreter rules. `v` is the verdict found so far (never a Deny here): an
/// Ask is relayed as `{interp.detail}` with its `"; "` separator, an Allow
/// leaves the detail empty. The rule pair (plain, `-marked`) exists because the
/// legacy "Recommended: do not run this." suffix was added only when the
/// combined text did not already carry it.
fn judge_finding(
    v: &Decision,
    shape: &Shape,
    (plain, marked): (&str, &str),
    call: &str,
    redirect: &str,
) -> Decision {
    let detail = match v {
        Decision::Ask(reason) => format!("{reason}; "),
        _ => String::new(),
    };
    let shape = shape.to_string();
    let already = [&detail, &shape, call, redirect]
        .iter()
        .any(|s| s.contains(super::words::RECOMMEND_NO));
    let mut facts = InterpreterFacts::new(if already { marked } else { plain });
    facts.detail = detail;
    facts.shape = shape;
    facts.call = call.to_string();
    facts.redirect = redirect.to_string();
    judge::judge(&facts)
}

/// APIs (matched case-insensitively as substrings) that hand a STRING to a
/// shell: Python `os.system`/`os.popen`/`subprocess` (`shell=True` or not — an
/// argv list is re-joined separately), Perl/Ruby/PHP `system`/backticks/`qx`/
/// `%x`/`shell_exec`/`passthru`/`proc_open`/`popen`, Node `child_process`/
/// `execSync`, AppleScript `do shell script`. A false hit only lets a
/// shell-pass Ask on a literal stand (backlog 0fefcd3b); it never Denies.
const SHELL_STRING_EXEC_MARKERS: &[&str] = &[
    "os.system",
    "os.popen",
    "subprocess",
    "popen",
    // Perl's `readpipe` is `qx` spelled as a function (backlog 1f6e5e90).
    "readpipe",
    "commands.getoutput",
    "commands.getstatusoutput",
    "pty.spawn",
    "system(",
    "system ",
    "child_process",
    "execsync",
    "shell_exec",
    "passthru",
    "proc_open",
    "qx",
    "%x",
    "`",
    "do shell script",
];

/// Is `d` the plain "command word is an expansion" Ask of `detect_bash`?
fn is_expansion_head_ask(d: &Decision) -> bool {
    matches!(d, Decision::Ask(r) if r.contains(super::EXPANSION_HEAD_TAIL))
}

/// Does `program` contain a [`SHELL_STRING_EXEC_MARKERS`] entry?
pub(super) fn runs_shell_strings(program: &str) -> bool {
    let lowered = program.to_ascii_lowercase();
    SHELL_STRING_EXEC_MARKERS
        .iter()
        .any(|m| lowered.contains(m))
}

/// Destructive spellings [`interpreter_program_verdict`] saw but did not deny
/// on the spot. Each becomes an Ask in [`interpreter_code_verdict`] unless the
/// scan returns a Deny, which outranks it.
#[derive(Default)]
struct Mentions {
    /// Spelled only in what reads as a `#` comment (backlog 6798f47d).
    comment: std::cell::Cell<Option<&'static str>>,
    /// Spelled only inside literals [`inert_literal_bodies`] proved inert, in a
    /// layer-0 program with no dynamic-execution marker (backlog 27795e6e).
    string: std::cell::Cell<Option<&'static str>>,
}

/// The body of [`interpreter_code_verdict`]. `program_ctx` is `ctx` with
/// [`Ctx::program_text_redirects`] set; it is used ONLY for the shell pass
/// over each program-text layer, so every other check judges exactly as before
/// the R2 ruling.
///
/// `payloads` is what the caller READ as the program. For a stdin program
/// whose producer pipeline's output is determined (`echo hi | cat | bash`,
/// `bash <(seq 10 | sort)`, `bash <(echo "$(echo hi)")`, backlog 40dc52c0),
/// the caller passes that computed output, not the producer's literals, so
/// the empty-program Ask ("not on the command line") and the
/// shell-expansion Ask ("contains a shell expansion") below no longer fire
/// for those shapes; they still fire for every other producer
/// (`cat f | bash`, `echo $(ls) | bash`), and a harmful computed program is
/// judged — and denied — here like any literal one.
fn interpreter_program_verdict(
    shape: &Shape,
    payloads: &[String],
    depth: usize,
    ctx: &Ctx<'_>,
    program_ctx: &Ctx<'_>,
    (expansion_possible, strings_are_data, python, python_reader): (bool, bool, bool, bool),
    mentions: &Mentions,
) -> Decision {
    // Descend through nested quoting rather than stopping at the first layer.
    // A destructive command can sit several quote layers down —
    // `python3 <(echo "import os; os.system('mkfs /dev/sda')")` buries it three
    // deep — and a one-layer scan reported that shape as unreadable when it was
    // plainly readable. Each layer is a strict substring of the one above, so
    // the descent terminates; the cap only bounds pathological nesting.
    const MAX_QUOTE_LAYERS: usize = 4;
    // Each recovery probe spawns `git status` on one path. This runs inside a
    // PreToolUse hook, so the number of them a single command line can provoke
    // is bounded rather than left to the length of the program.
    const MAX_RECOVERY_PROBES: usize = 6;
    // Backlog 27795e6e: the inert-literal downgrade is only considered when no
    // layer-0 payload carries a dynamic-execution marker — a program that can
    // run a string is not one whose strings are shown to be data.
    let dynamic_execution = payloads.iter().any(|p| has_dynamic_code_execution(p));
    // Backlog 0fefcd3b: whether a string of this program may be handed to a
    // shell, which makes a shell-pass Ask on a literal count (see below).
    let shell_strings = payloads.iter().any(|p| runs_shell_strings(p));
    // Bodies of layer-0 literals `inert_literal_bodies` proved inert. A deeper
    // layer is exempt from the destructive-spelling Deny ONLY when it is
    // verbatim one of these (it is the same string contents one layer down);
    // every other deeper-layer payload keeps the Deny.
    let mut inert_bodies: Vec<String> = Vec::new();
    // Backlog 7483e85b: an Ask earned inside the descent (a protected-path
    // literal, a write confined to a safe root) is PENDING, never an early
    // return — every literal of every layer is still scanned, so a Deny earned
    // anywhere else outranks it (Deny over Ask over Allow, model.rs). The
    // first pending Ask is kept so its reason is the one reported.
    let mut pending_ask: Option<Decision> = None;
    // Backlog 3c750df2: the program's OS-facing calls, read from its code (see
    // `shell_calls::program_call_verdict`). A Deny returns; an Ask is pending.
    for payload in payloads {
        match shell_calls::program_call_verdict(payload, depth, ctx) {
            d @ Decision::Deny(_) => return d,
            a @ Decision::Ask(_) => {
                pending_ask.get_or_insert(a);
            }
            Decision::Allow => {}
        }
    }
    let mut layer: Vec<String> = payloads.to_vec();
    for depth_of_layer in 0..MAX_QUOTE_LAYERS {
        // Deeper layers are string contents: not code when `strings_are_data`.
        if layer.is_empty() || (strings_are_data && depth_of_layer > 0) {
            break;
        }
        let mut next = Vec::new();
        for payload in &layer {
            // Backlog 6798f47d: judged on the text with `#` comments removed,
            // so a mention in a comment is not reported as a call. A spelling
            // that exists ONLY in a comment is recorded, not dropped.
            let calls = interpreter_destructive_calls(&strip_hash_comments(payload, false));
            if let Some(&call) = calls.first() {
                // Backlog 27795e6e: a spelling that sits only inside literals
                // `inert_literal_bodies` positively proved inert (layer 0, every
                // destructive spelling in the payload, no dynamic-execution
                // marker in the program) is recorded as a PENDING Ask and the
                // scan continues, so a Deny earned anywhere else still outranks
                // it. It is never an early return.
                let proven_inert: Option<Vec<String>> = if dynamic_execution {
                    None
                } else if depth_of_layer == 0 {
                    calls
                        .iter()
                        .map(|c| inert_literal_bodies(payload, c))
                        .collect::<Option<Vec<Vec<&str>>>>()
                        .map(|v| v.into_iter().flatten().map(str::to_string).collect())
                } else if inert_bodies.iter().any(|b| b == payload) {
                    Some(Vec::new())
                } else {
                    None
                };
                if let Some(bodies) = proven_inert {
                    if mentions.string.get().is_none() {
                        mentions.string.set(Some(call));
                    }
                    for body in bodies {
                        if !inert_bodies.contains(&body) {
                            inert_bodies.push(body);
                        }
                    }
                } else {
                    // Layer 0 is the program text itself; deeper layers, and
                    // any spelling found only inside a quoted string of layer
                    // 0, are string contents that may or may not be run as
                    // code — the reason says so rather than claiming a call.
                    // Same Deny either way: only the wording depends on
                    // `strip_hash_comments(payload, true)`.
                    let outside_strings = depth_of_layer == 0
                        && interpreter_destructive_call(&strip_hash_comments(payload, true))
                            .is_some();
                    let mut facts = InterpreterFacts::new(if outside_strings {
                        class::DESTRUCTIVE_CALL
                    } else {
                        class::DESTRUCTIVE_STRING_CALL
                    });
                    facts.shape = shape.to_string();
                    facts.call = call.to_string();
                    return judge::judge(&facts);
                }
            } else if mentions.comment.get().is_none() {
                if let Some(call) = interpreter_destructive_call(payload) {
                    mentions.comment.set(Some(call));
                }
            }
            // `program_ctx`: an undeterminable redirect target is recorded for
            // `interpreter_code_verdict` instead of denied (ruling R2).
            //
            // Backlog 0fefcd3b: an ASK from this shell pass used to be dropped,
            // so `os.system('echo x > .git/hooks/pre-commit')` was Allow while
            // the same redirect at top level is the protected-path Ask (Deny
            // wherever no human can answer). A string literal (layer > 0) of a
            // program that hands strings to a shell ([`runs_shell_strings`])
            // is that shell command line, so its Ask is kept as PENDING —
            // outranked by any Deny the rest of the scan earns. `detect_bash`
            // directly, not `analyze_shell_payload`: the latter's extra
            // "command word is an expansion" Ask would fire on every literal
            // such as `"$HOME/x"`, which is data far more often than a command.
            // Its Deny is the same (`analyze_shell_payload` denies only through
            // `detect_bash`).
            //
            // The R2 side channel (`program_text_redirects`) follows the same
            // rule as that Ask: a string literal of a program with NO
            // shell-string marker is never a shell line, so an undeterminable
            // `>` it holds (`print('>')`, `"x->y"`) is data, not a redirect
            // (tests/heredoc_body_gt_fp_20261107.rs). Its rows are dropped;
            // the program text itself (layer 0) keeps them, and a Deny from the
            // literal still returns below. A program that hands strings to a
            // shell keeps every row.
            let sink_rows = program_ctx
                .program_text_redirects
                .map(|s| s.rows.borrow().len());
            super::budget::charge_reentry(payload.len());
            let outcome_mark = super::tee::callsite_outcomes_mark();
            let verdict = super::detect_bash(payload, depth + 1, program_ctx);
            if depth_of_layer > 0 && !shell_strings {
                // The Ask of this layer is dropped below; its shadow record goes too.
                if !verdict.is_deny() {
                    super::tee::callsite_outcomes_truncate(outcome_mark);
                }
                if let (Some(sink), Some(rows)) = (program_ctx.program_text_redirects, sink_rows) {
                    sink.rows.borrow_mut().truncate(rows);
                }
            }
            // Backlog 8ff44387: the layer-0 text of a `python3 - <<'EOF'`
            // program whose strings the parser showed are data
            // (`strings_are_data`): a `>` inside one of its literals
            // (`'''… T::Pass => (p + 1, …'''`, read as `> ` with an empty
            // target) is that literal's text, not a redirect. Its R2 rows are
            // replaced by those of the same shell pass over the program with
            // the literal text blanked ([`python_redirect_view`]); a literal
            // whose own text holds `>` and `$` stays visible (R2). A program
            // that does not tokenise keeps every row. A Deny from the view
            // pass still returns; the raw pass above already ran every other
            // check on the text as written.
            if depth_of_layer == 0 && strings_are_data && python_reader {
                if let (Some(sink), Some(rows)) = (program_ctx.program_text_redirects, sink_rows) {
                    let keep = |text: &str| text.contains('>') && text.contains('$');
                    if let Some(view) = python_redirect_view(payload, keep) {
                        sink.rows.borrow_mut().truncate(rows);
                        if let d @ Decision::Deny(_) =
                            super::detect_bash(&view, depth + 1, program_ctx)
                        {
                            return d;
                        }
                    }
                }
            }
            match verdict {
                // Backlog 6cecfece: a Python program read AS SHELL can earn a
                // Deny the mission filter drops (`os.__dict__['system']('rm -rf ~')`
                // reads as a zsh glob qualifier), and returning it here skipped
                // the literal descent, so the `rm -rf ~` literal was never judged
                // and the line ended Allow. Prefer a system-harm Deny of one of
                // the program's own literals (always kept by the mission filter);
                // otherwise the original Deny stands.
                Decision::Deny(reason) if depth_of_layer == 0 && python_reader => {
                    for lit in quoted_string_literals(payload) {
                        let d = super::detect_bash(&lit, depth + 1, program_ctx);
                        if d.is_system_harm() {
                            return d;
                        }
                    }
                    return Decision::Deny(reason);
                }
                Decision::Deny(reason) => return Decision::Deny(reason),
                // The "command word is an expansion" Ask (detect.rs
                // `EXPANSION_HEAD_TAIL`) is NOT kept: a literal like `"$HOME"`
                // or an argv element `'$HOME'` is data far more often than a
                // command. Any other Ask (protected path, ...) is kept.
                ask @ Decision::Ask(_)
                    if depth_of_layer > 0 && shell_strings && !is_expansion_head_ask(&ask) =>
                {
                    if pending_ask.is_none() {
                        pending_ask = Some(ask);
                    }
                }
                Decision::Ask(_) | Decision::Allow => {}
            }
            let mut literals = quoted_string_literals(payload);
            // PYTHON LITERAL VALUES (backlog 47b20647). The bodies above are
            // the text between the quotes; Python's value of a non-raw literal
            // decodes its escapes and REMOVES a backslash-newline, so
            // `open('/etc/ho\<LF>sts','w')` writes `/etc/hosts` while its body
            // holds an LF the candidate loop below skips as whitespace. The
            // layer-0 text of a program PYTHON reads (`python -c`, or a
            // program fed to `python` on stdin: `python_reader`) is read with
            // the Python lexer and every decoded value that differs from the
            // bodies is judged as well — an added reading, never a
            // replacement. A literal that is not fully decoded (`\N{…}`, a
            // malformed escape) is judged below by
            // `python_literal_target::unknown_literal_target_verdict`.
            let mut unknown_values = Vec::new();
            if python_reader && depth_of_layer == 0 {
                // A set, not `literals.contains`: that scan was O(n^2) in the
                // number of literals (b37bc26c).
                let mut have: std::collections::HashSet<String> =
                    literals.iter().cloned().collect();
                for value in python_semantics::literal_values(payload) {
                    match value {
                        python_escape::Decoded::Value(text) => {
                            if !text.trim().is_empty() && have.insert(text.clone()) {
                                literals.push(text);
                            }
                        }
                        other => unknown_values.push(other),
                    }
                }
            }
            // GATE-DISABLING axis, checked on the OBJECTS rather than the verbs.
            //
            // `perl -e "unlink q{.githooks/pre-commit}"` reached Allow while
            // this was verb-only: `INTERPRETER_DESTRUCTIVE_CALLS` lists
            // `unlink(`, `unlink "`, `unlink '`, `unlink glob`, … and a
            // generic-quote spelling is simply not among them. Extending that
            // list is the move that failed in v0.2.57 — a verb can always be
            // spelled another way, or reached without being spelled at all.
            //
            // A path cannot. Whatever the program means to do to
            // `.githooks/pre-commit`, naming it is how it gets there, so the
            // decidable question is whether a protected path appears in the
            // program's own string literals. That is checked here, once, for
            // every quoting form the descent can reach.
            // ARGV-LIST SUBPROCESS CALLS. `subprocess.run(['git','stash',
            // 'clear'])` never forms a shell line, so `analyze_shell_payload`
            // above sees only the Python around it and the per-literal scans
            // below see three harmless words. `subprocess.run(['mkfs.ext4', …])`
            // denied only because its first element is a recognisable command
            // ALONE; the moment the hazard needs two words to be visible, it
            // vanished. Measured 2026-09-09: this was the single case where the
            // candidate lost coverage 0.2.58 had.
            //
            // Re-joining the list restores the line the interpreter is about to
            // exec. Gated on the payload actually containing a subprocess
            // spelling so the join is never invented out of unrelated literals
            // in an ordinary program.
            let lowered = payload.to_ascii_lowercase();
            if [
                "subprocess.",
                "child_process",
                "spawnsync(",
                "execfile(",
                // Deno / Bun argv-list spawns (daf7611b).
                "deno.command(",
                "deno.run(",
                "bun.spawn(",
            ]
            .iter()
            .any(|m| lowered.contains(m))
            {
                if let Decision::Deny(reason) =
                    analyze_shell_payload(&literals.join(" "), depth, ctx)
                {
                    return Decision::Deny(reason);
                }
            }
            // Only the layer-0 text of a `python` invocation is known to be
            // Python, so only it is read with the Python lexer.
            let write_call = interpreter_write_call(payload, python && depth_of_layer == 0);
            let mut probed = 0usize;
            for literal in &literals {
                let candidate = literal.trim();
                if candidate.is_empty() || candidate.contains(char::is_whitespace) {
                    continue;
                }
                if exclude::touches_protected(candidate) && pending_ask.is_none() {
                    let mut facts = InterpreterFacts::new(class::NAMES_PROTECTED_PATH);
                    facts.shape = shape.to_string();
                    facts.operand = candidate.to_string();
                    pending_ask = Some(judge::judge(&facts));
                }
                // RECOVERABILITY of what the program OVERWRITES.
                //
                // The verdict below allows a program in which no irreversible
                // operation was found, and that was leaking a whole class:
                // `os.truncate('<an Obsidian note>', 0)`,
                // `open('<the same note>','w')`,
                // `shutil.copyfile('/dev/null', '<the same note>')` and
                // `open('/dev/sda','wb').write(…)` were all measured reaching
                // Allow on 2026-09-09, every one of them naming its target in
                // plain text the descent had already read. 0.2.58 blocked all
                // four — by blocking every interpreter program, benign ones
                // included, which is the friction the ruling removed.
                //
                // The axis that separates them is the same one
                // `reversible.rs` was written for, applied one level in: a
                // write to a tracked, clean file costs a `git restore` and is
                // none of the gate's business; a write to a note that exists
                // nowhere else is final. `/dev/sda` lands here too and needs no
                // special case — it exists, it is in no work tree, so nothing
                // holds a second copy of it.
                //
                // Gated on `write_call` so a READ of an unrecoverable path
                // stays silent: `open('/etc/hosts').read()` names an
                // unrecoverable file and destroys nothing, and asking about it
                // is exactly the waste the ruling names. Gated on the literal
                // looking like a path, and capped, because each probe spawns
                // git and this runs inside a PreToolUse hook.
                //
                // `write_call` says the program writes SOMEWHERE, not which
                // literal it writes. A literal whose every occurrence is a
                // read-only `open(...)` consumed by a read is not the target
                // (backlog 658b7839); anything not positively attributed that
                // way is still probed.
                let write_target_candidate = write_call.is_some()
                    && candidate.contains('/')
                    && !literal_is_read_only_open(candidate, payload)
                    && !names_unwritable_directory(
                        literal,
                        candidate,
                        payload,
                        ctx.raw_base.as_deref(),
                    );
                if write_target_candidate && probed < MAX_RECOVERY_PROBES {
                    probed += 1;
                    let recovery = crate::reversible::probe(candidate, ctx.raw_base.as_deref());
                    if let crate::reversible::Recovery::Unrecoverable(why) = &recovery {
                        let call = write_call.unwrap_or("a write");
                        if let Some(root) = ctx.confined_root("interpreter write", &[candidate]) {
                            if pending_ask.is_none() {
                                pending_ask = Some(confined_ask(
                                    &format!("`{call}` onto `{candidate}`"),
                                    &root,
                                    &[candidate],
                                ));
                            }
                            continue;
                        }
                        // A write into a system directory is the marked system-harm Deny, not
                        // the unmarked "no second copy" one (which the mission filter drops).
                        if let Some(d) =
                            super::system_path_block("interpreter write", candidate, ctx)
                        {
                            if d.is_deny() {
                                return d;
                            }
                        }
                        let mut facts = InterpreterFacts::new(class::WRITE_UNRECOVERABLE);
                        facts.shape = shape.to_string();
                        facts.operand = candidate.to_string();
                        facts.call = call.to_string();
                        facts.why = why.to_string();
                        return judge::judge(&facts);
                    }
                    // An unanswered probe is not "recoverable" (CLAUDE.md §3):
                    // it is a pending Ask, outranked by any Deny the rest of
                    // the program earns, and never left to reach Allow.
                    if let crate::reversible::Recovery::Undetermined(why) = &recovery {
                        if pending_ask.is_none() {
                            let call = write_call.unwrap_or("a write");
                            let mut facts = InterpreterFacts::new(class::WRITE_PROBE_UNDETERMINED);
                            facts.shape = shape.to_string();
                            facts.operand = candidate.to_string();
                            facts.call = call.to_string();
                            facts.why = why.to_string();
                            pending_ask = Some(judge::judge(&facts));
                        }
                    }
                }
                // SYSTEM-DIRECTORY axis (backlog 0fbfe00d / e34eb0be). The
                // probe above answers `NothingToDestroy` for a path that does
                // not exist yet, which is the right answer about bytes and the
                // wrong question for `/etc/sudoers.d/evil` or a new
                // LaunchAgents plist: the file's EXISTENCE is the change. The
                // direct forms (`>`, `tee`, `cp`) ask `system_path_block` for
                // exactly this reason, and an interpreter carrying the same
                // write must not answer less restrictively (user ruling
                // 2026-11-07: system harm is Deny through any wrapper). Checked
                // for every write-target literal, including those past the
                // probe cap — it spawns nothing. A Deny returns at once; an Ask
                // (the LaunchAgents ruling, or a landing whose symlinks cannot
                // be resolved) is pending and outranked by any Deny later.
                if write_target_candidate {
                    let block = match super::system_path_block("interpreter write", candidate, ctx)
                    {
                        Some(d) => Some(d),
                        None => {
                            match super::real_system_path_block("interpreter write", candidate, ctx)
                            {
                                Ok(d) => d,
                                Err(why) => {
                                    let mut facts =
                                        InterpreterFacts::new(class::WRITE_UNRESOLVED_SYMLINK);
                                    facts.shape = shape.to_string();
                                    facts.operand = candidate.to_string();
                                    facts.why = why.to_string();
                                    Some(judge::judge(&facts))
                                }
                            }
                        }
                    };
                    match block {
                        Some(d) if d.is_deny() => return d,
                        Some(ask) if pending_ask.is_none() => pending_ask = Some(ask),
                        _ => {}
                    }
                }
            }
            // A Python literal that is not fully decoded is never a known,
            // harmless path (backlog 47b20647): judged when the program writes.
            if let Some(call) = write_call {
                for value in &unknown_values {
                    match python_literal_target::unknown_literal_target_verdict(
                        shape.text(),
                        call,
                        value,
                        ctx,
                    ) {
                        Some(d) if d.is_deny() => return d,
                        Some(ask) if pending_ask.is_none() => pending_ask = Some(ask),
                        _ => {}
                    }
                }
            }
            next.extend(literals);
        }
        layer = next;
    }
    // Backlog f6dbff5b: a program PYTHON reads also has the paths of its
    // path-mutating calls RESOLVED, not matched token by token
    // (`os.chmod('/' 'etc/hosts', 0)` is a chmod of `/etc/hosts`), an
    // unresolvable path being an Ask (`python_semantics::path_mutation_verdict`).
    // Since backlog 17d985f1 that covers the `open`-family and pathlib writes
    // too, a method's receiver resolved through `/` / `joinpath`
    // (`(Path('/etc') / 'hosts').write_text('x')`), and the destination of a
    // one-argument `.replace(dst)` / `.rename(dst)`. Since backlog c8bf27ea
    // also those callables reached other than by a direct call (unbound
    // `Path.m(recv, …)`, `w = X.m; w(…)`, `.__call__`, a passed reference).
    // Run after the descent, so a Deny the descent earned keeps its reason; a
    // Deny here still outranks any Ask the descent recorded.
    if python_reader {
        for payload in payloads {
            match python_semantics::path_mutation_verdict(payload, depth, ctx) {
                d @ Decision::Deny(_) => return d,
                a @ Decision::Ask(_) => {
                    pending_ask.get_or_insert(a);
                }
                Decision::Allow => {}
            }
        }
    }
    // The whole descent ran without a Deny; an Ask it recorded now stands.
    if let Some(ask) = pending_ask {
        return ask;
    }
    // THE EMPTY SET IS NOT A CLEAN SCAN (CLAUDE.md §3). Everything below turns
    // on the program text having been READ; if there was no text, nothing was
    // examined and the Allow would be asserting a scan that never happened.
    //
    // The two shapes are not alike and must not share a verdict:
    //   `python3 - <<'PY' … PY`     — the body is in `payloads`; it was read.
    //   `cat evil.py | python3 -`   — the program is in a file. `payloads` is
    //                                 empty and the command line says nothing
    //                                 whatever about what will run.
    // v0.2.57 allowed both and re-opened a fail-open that
    // `tests/inline_eval_mirror_closure.rs` had already closed once. The
    // measured friction is entirely the first shape (51 here-documents across
    // 25 transcripts), so withholding the second costs nothing real.
    if payloads.iter().all(|p| p.trim().is_empty()) {
        let mut inner_facts = InterpreterFacts::new(class::PROGRAM_NOT_ON_COMMAND_LINE);
        inner_facts.shape = shape.to_string();
        let inner = judge::judge(&inner_facts);
        // User ruling 2026-12-02 (backlog aa561e6d): a program fed to an
        // interpreter on STDIN (`cat x.sh | sh`, `sh < x.sh`) is a Deny, not an
        // Ask — it is never learnable into an Allow (ask-learning only upgrades
        // an Ask). Only the stdin shapes: a script NAMED as an argument stays
        // an Ask (that is `ProgramSource::File`, not this site).
        if shape.feed() == ProgramFeed::Stdin {
            // The inner reason is relayed verbatim into the stdin Deny.
            let mut facts = InterpreterFacts::new(class::STDIN_PROGRAM_DENIED);
            facts.detail = match &inner {
                Decision::Ask(r) | Decision::Deny(r) => r.clone(),
                Decision::Allow => String::new(),
            };
            return judge::judge(&facts);
        }
        return inner;
    }

    // TEXT THAT WILL BE SUBSTITUTED IS NOT THE PROGRAM EITHER. A payload
    // carrying `$…`, `$(…)` or a backtick is expanded by the shell before the
    // interpreter ever sees it, so what was scanned above is a template and
    // what runs is something else. `printf '%s' "$(cat evil.py)" | node` has a
    // perfectly non-empty payload and says exactly as much about the program as
    // `cat evil.py | node` does, which is nothing.
    //
    // This is the guard the empty-set check alone does not give: without it,
    // the arbitrary-program hole simply moves from "no text" to "text that is a
    // placeholder", and the mirror closure in
    // `tests/inline_eval_mirror_closure.rs` would be re-opened through a
    // spelling it does not enumerate.
    // NOR IS TEXT THAT BUILDS ITS OWN CODE: see [`code_building::CODE_BUILDING`].
    for payload in payloads {
        if let Some(marker) = code_building_marker(payload) {
            let mut facts = InterpreterFacts::new(class::CODE_BUILDING_MARKER);
            facts.shape = shape.to_string();
            facts.what = marker.to_string();
            return judge::judge(&facts);
        }
    }

    // A SHELL ESCAPE WHOSE COMMAND IS COMPUTED. AppleScript's
    // `do shell script "…"` and JXA's `doShellScript("…")` hand a string to
    // `sh -c`; a literal argument was read by the descent above (and a
    // destructive one denied there), but `do shell script cmd` runs whatever
    // the variable holds, which is not on the command line (daf7611b).
    for payload in payloads {
        let lowered = payload.to_ascii_lowercase();
        for marker in ["do shell script", "doshellscript("] {
            let mut from = 0;
            while let Some(at) = lowered[from..].find(marker) {
                let after = lowered[from + at + marker.len()..].trim_start();
                if !after.starts_with(['"', '\'', '`']) {
                    let mut facts = InterpreterFacts::new(class::COMPUTED_SHELL_SCRIPT);
                    facts.shape = shape.to_string();
                    facts.what = marker.to_string();
                    return judge::judge(&facts);
                }
                from += at + marker.len();
            }
        }
    }

    if let Some(expanded) = payloads
        .iter()
        .filter(|_| expansion_possible)
        .find(|p| p.contains('$') || p.contains('`'))
    {
        let sample: String = expanded.trim().chars().take(60).collect();
        let mut facts = InterpreterFacts::new(class::EXPANSION_TEMPLATE);
        facts.shape = shape.to_string();
        facts.what = sample;
        return judge::judge(&facts);
    }

    // No irreversible operation was found in the program text that WAS read.
    //
    // Operator ruling, 2026-09-09, verbatim: 「健全とは戻せない変更でもない限り
    // 自律的に実行できること。破壊的な変更を暗黙に実施しないこと。よみかきに
    // 一々許可をもとめるのは健全でもなんでもない。無駄」 — soundness is that
    // anything short of an unrecoverable change runs autonomously; asking about
    // reads and writes is waste.
    //
    // BE EXACT ABOUT WHAT THIS ALLOW CLAIMS, because the reason it replaces was
    // not exact. That reason said blastguard "cannot read that program", and
    // measured over 25 transcripts it fired 71 times — but it was false on its
    // face: the here-document body and the `-c` payload are both pushed into
    // `payloads` and both scanned above. The program WAS read. What the old
    // wording did was dress a policy default up as an inability, which is the
    // §4 failure aimed at whoever reads it.
    //
    // So, precisely: the text was read, it was descended through four layers of
    // quoting, and no irreversible operation was found in it. That is NOT proof
    // the program has no effects — a program can reach an effect without
    // spelling a recognisable name, and no command-line scan can settle that
    // (which is exactly why the v0.2.57 effect-token allowlist was unsound and
    // was reverted). It IS the operator's ruling that absence of evidence of
    // irreversibility resolves to Allow rather than to friction.
    //
    // THE RESIDUAL, STATED CORRECTLY. An earlier draft of this comment said the
    // leak was limited to effects reached "without naming them in text this
    // descent can see". That was false, and an adversarial reviewer measured it
    // false on 2026-09-09: `os.truncate('<an Obsidian note>', 0)` names its
    // effect in plain text, is read by the descent, and was allowed. The
    // residual was never "unnamed effects"; it was "named effects that are not
    // on a list" — a much larger set, and one that grows with every interpreter
    // API nobody enumerated. Writing the smaller, safer-sounding version of that
    // is the §4 failure aimed at the next reviewer.
    //
    // Fourteen of twenty-six mirror-shaped irreversible probes reached Allow
    // when that comment was written. What closed them was NOT a longer verb
    // list; it was moving the question onto the OBJECT — is the thing this
    // program writes recoverable? — which is the same substitution
    // `reversible.rs` exists for, and is decidable where "does this program
    // have effects" is not.
    //
    // What is left, stated so nobody has to rediscover it:
    //
    //   * A program that destroys a path it does not NAME — one it computes,
    //     reads from a file, or receives in `argv`. `CODE_BUILDING` catches the
    //     common constructs and the empty-set and expansion guards catch the
    //     unreadable shapes, but a program that assembles a pathname from
    //     fragments is not described by its own source and will be allowed.
    //   * A destructive verb whose spelling is on neither list AND whose object
    //     is recoverable-looking. The two lists are used ONLY to escalate, so a
    //     miss leaves the payload exactly where it was rather than allowing it —
    //     but a miss is still a miss.
    //   * Reading a protected gate file is surfaced (the object check above
    //     cannot tell a read from a write). That is friction the operator's
    //     ruling would call waste; it is kept because the gate-disabling axis is
    //     the one axis the ruling did not touch.
    //
    // With no human present `Decision::hardened` does not help here — it
    // collapses Ask to Deny and leaves Allow alone. Four things bound the
    // residual: `analyze_shell_payload` and `interpreter_destructive_call` on
    // every layer, the argv-list re-join, and the recoverability probe over the
    // literals of any payload that writes. Do not remove one without taking the
    // ruling again.
    //
    // One narrowing of the first of those was ruled (user ruling R2,
    // 2026-10-14): `analyze_shell_payload` runs here with
    // `Ctx::program_text_redirects` set on EVERY quote layer (a string literal
    // such as `'x > \`y\`'` is program text too, and is where the observed
    // false positives sat), so a truncating redirect whose TARGET cannot be
    // determined (shell expansion, or relative with no known base) is not a
    // Deny from that pass. It is not dropped either: the wrapper
    // `interpreter_code_verdict` turns it into an Ask carrying `RECOMMEND_NO`
    // (never Allow) whenever nothing else denies — so a literal that really is
    // a shell command (`os.system("echo hi > $X")`) is still put to a human,
    // and with no human present `Decision::hardened` makes it a Deny again.
    // Every other Deny of the shell pass, including a redirect onto an
    // existing unrecoverable file (`os.system("echo hi > /etc/hosts")`), is
    // unchanged. Nothing beyond that downgrade was ruled; the rest still needs
    // the ruling again.
    Decision::Allow
}

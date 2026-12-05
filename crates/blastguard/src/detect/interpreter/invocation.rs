//! The entry point that judges one code-interpreter invocation
//! ([`analyze_code_interpreter`]): the inline-eval arm (`python3 -c`, `perl -e`,
//! …) and the stdin / substituted-source arm. Kept apart from `interpreter.rs`
//! for the file-size cap; the helpers it calls stay there.

use crate::facts::interpreter::{class, InterpreterFacts};

use super::super::program_shape::{ProgramFeed, Shape};
use super::super::{
    faithful_tail, here_document_delimiter_is_quoted, here_string_operands,
    inline_command_payloads, inline_eval_program_word, interpreter_payloads_after,
    interpreter_stdin_operand, is_short_flag, opens_here_document, process_substitution_payloads,
    word_separators_lost, Ctx, Decision,
};
use super::inert_literal::has_dynamic_code_execution;
use super::{
    interpreter_code_verdict, interpreter_edits_in_place, interpreter_eval_flag_letters,
    interpreter_inline_eval_pos, osascript_app_delete, protected_operand_ask, python_file,
    quoted_string_literals, runs_shell_strings, strip_version_suffix, PythonReader,
};

/// The operand that makes an interpreter read its program from STDIN rather
/// than from a file. `python3 -` and `python3 /dev/stdin` execute whatever is
/// piped, here-doc'd or here-string'd in — the same capability as `-c`, which
/// is why leaving these at `Allow` was the mirror fail-open: the `-c` shape was
/// denied while every stdin spelling of it went unjudged.
/// Judge a code-interpreter invocation: `python3`, `perl`, `ruby`, `node`,
/// `php`, `lua`.
///
/// Two shapes reach the same capability — running arbitrary code — and before
/// this function only the first was judged at all:
///
/// 1. **Inline eval** (`python3 -c "…"`): was a flat `Deny` on shape, with the
///    program never read. Now the program is audited; see
///    [`interpreter_code_verdict`].
/// 2. **stdin / substituted source** (`python3 -`, `python3 /dev/stdin`,
///    `python3 - <<EOF`, `python3 <<<"…"`, `python3 <(…)`): every one of these
///    was `Allow`. That is the mirror fail-open — the same file already treats
///    `… | python3` as a code-exec sink in [`stage_is_interpreter_terminal`],
///    so it reached opposite conclusions about the same capability.
///
/// Running a script FILE (`python3 app.py`, `python3 -m http.server`) stays
/// `Allow`: the interpreter is not being handed a program on the command line,
/// and the file's contents are outside what a command-line gate can see. The
/// one exception is an in-place edit (`perl -i -p t.pl <file>`,
/// `ruby -i -n s.rb <file>`): its operands are files it rewrites, so they go
/// through the same [`protected_operand_ask`] check as the inline-eval arm, and
/// a protected gate/config operand asks.
///
/// `source` is the string `rest` was whitespace-split from. The program text
/// is read off it — the exact argument the shell hands the interpreter, with
/// its newlines and runs of blanks ([`faithful_tail`]; backlog 2026-11-13: the
/// space re-join let a `#` comment swallow the system-harm call on the next
/// line, and the program was Allowed). When the text cannot be read off a
/// source and a word spans several tokens, the program that was judged is not
/// the one that runs, so an Allow becomes an Ask ([`word_separators_lost`]).
pub(in crate::detect) fn analyze_code_interpreter(
    cmd: &str,
    rest: &[&str],
    source: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let verdict = judge_invocation(cmd, rest, source, depth, ctx);
    if matches!(verdict, Decision::Allow) && word_separators_lost(source, rest, 0) {
        let mut facts = InterpreterFacts::new(class::LINE_BREAKS_LOST);
        facts.call = cmd.to_string();
        return super::judge::judge(&facts);
    }
    verdict
}

/// Whether a shell expansion in the words AFTER a Python `-c` program is
/// `argv` data that cannot become code, so the "that program contains a shell
/// expansion" template Ask must not fire on it (backlog d6de38be:
/// `python3 -c "import sys;print(open(sys.argv[1]).read())" "$HOME/x"` was
/// asked about `$HOME/x`, a word Python never reads as program text).
///
/// Python ends its option list at `-c`: the next word is the program and every
/// later word is `sys.argv[1:]`. But the candidate set judged by
/// [`interpreter_code_verdict`] also holds those words (a program may run
/// them), so the exemption is granted only when ALL of these are observed:
///   * the interpreter is Python;
///   * the program word is determined ([`inline_eval_program_word`]);
///   * the program itself carries no `$` and no backtick — an expansion IN the
///     program keeps the Ask (user ruling 2026-11-12);
///   * the program, read with the Python tokenizer, never hands a string to a
///     shell, a process or dynamic execution
///     ([`python_file::python_strings_never_reach_a_shell`] plus the two
///     marker scans), so an operand it receives cannot be run.
///
/// Anything else — including an undetermined program word — answers `false`
/// and leaves the template check exactly as before. What the exemption does
/// NOT cover: a command substitution in an operand runs in the SHELL and is
/// judged by the shell analyser, not here; a program that writes or removes an
/// `argv` path it cannot resolve is still asked by the path-mutation check.
fn python_argv_expansions_are_data(
    cmd: &str,
    rest: &[&str],
    pos: usize,
    inline: &str,
    source: Option<&str>,
) -> bool {
    if strip_version_suffix(cmd) != "python" {
        return false;
    }
    let Some(program) = inline_eval_program_word(rest, pos, inline, source) else {
        return false;
    };
    let program = python_file::python_newlines(&program);
    !program.contains('$')
        && !program.contains('`')
        && !runs_shell_strings(&program)
        && !has_dynamic_code_execution(&program)
        && python_file::python_strings_never_reach_a_shell(&program)
}

/// Backlog 1f6e5e90. True when every inline Perl program hands no string to a
/// shell, as far as the marker lists can show: no [`runs_shell_strings`]
/// marker, no dynamic code execution, no `open` (a pipe open runs a string) and
/// no `do`/`require` of a file. Only then may the program-text shell pass skip
/// a `>` with no target word. Empty `payloads` is NOT inert (undetermined).
fn perl_program_is_inert(payloads: &[String]) -> bool {
    !payloads.is_empty()
        && payloads.iter().all(|p| {
            let lowered = p.to_ascii_lowercase();
            !runs_shell_strings(p)
                && !has_dynamic_code_execution(p)
                && !lowered.contains("open")
                && !lowered.contains("require")
                && !lowered.contains("do ")
        })
}

/// [`analyze_code_interpreter`] before its undetermined-text check.
fn judge_invocation(
    cmd: &str,
    rest: &[&str],
    source: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    if strip_version_suffix(cmd) == "osascript" {
        if let Some(deny) = osascript_app_delete(rest) {
            return deny;
        }
    }
    if let Some(pos) = interpreter_inline_eval_pos(cmd, rest) {
        let mut payloads = interpreter_payloads_after(rest, pos, source);
        // Glued forms, where the program is in the SAME token as the flag:
        // short `-c<payload>` and long `--eval=<payload>`.
        let flag = rest[pos];
        let mut inline = "";
        if let Some((_, value)) = flag.split_once('=') {
            inline = value;
            payloads.extend(inline_command_payloads(rest, pos, value, source));
        } else if is_short_flag(flag) {
            let letters = interpreter_eval_flag_letters(cmd);
            if let Some(idx) = flag[1..].find(|c: char| letters.contains(c)) {
                inline = &flag[1 + idx + 1..];
                payloads.extend(inline_command_payloads(rest, pos, inline, source));
            }
        }
        let verdict = interpreter_code_verdict(
            &Shape::new(
                format!("`{cmd}` is invoked with an inline-eval flag"),
                ProgramFeed::NotStdin,
            ),
            &payloads,
            depth,
            ctx,
            !python_argv_expansions_are_data(cmd, rest, pos, inline, source),
            if strip_version_suffix(cmd) == "python" {
                PythonReader::InlineEval
            } else if strip_version_suffix(cmd) == "perl" && perl_program_is_inert(&payloads) {
                PythonReader::PerlInert
            } else {
                PythonReader::NotPython
            },
            false,
        );
        if verdict.is_deny() {
            return verdict;
        }
        // A Python program that does not tokenise (an unterminated string or
        // triple quote, an unbalanced bracket) has no known string/code
        // boundary, so nothing in it can be shown to be data: Ask, never Allow
        // (#1626). Judged on the program word only — the words after it are
        // `sys.argv`, not code.
        if strip_version_suffix(cmd) == "python"
            && payloads
                .first()
                .is_some_and(|p| !python_file::python_program_tokenises(p))
        {
            let mut facts = InterpreterFacts::new(class::PYTHON_UNTOKENISABLE);
            facts.shape = format!("`{cmd}` is invoked with an inline-eval flag");
            return super::judge::judge(&facts);
        }
        if !matches!(verdict, Decision::Allow) {
            return verdict;
        }
        // An interpreter is also an EDITOR. `perl -i -pe 's/x//' .githooks/pre-commit`
        // has a harmless program and a gate file for an operand, and until the
        // arm above started allowing benign programs, its blanket Ask was the
        // only thing stopping it.
        if let Some(ask) = protected_operand_ask(cmd, rest, interpreter_edits_in_place(cmd, rest)) {
            return ask;
        }
        return Decision::Allow;
    }

    // The operand text is read off `source` so the here-string and the
    // process-substitution payload keep their newlines. Whitespace-joining
    // the tokens is NOT lossless: it collapsed `python3 <<< "import os # x
    // os.chmod(…)"` into one commented-out line and Allowed it (backlog
    // 2026-11-13). Without a source the re-join remains, and
    // `analyze_code_interpreter` refuses to Allow when that loses separators.
    let text = faithful_tail(source, rest, 0).map_or_else(|| rest.join(" "), str::to_string);
    let stdin_operand = interpreter_stdin_operand(rest);
    let opens_heredoc = opens_here_document(&text);
    let mut payloads: Vec<String> = here_string_operands(&text)
        .into_iter()
        .map(|(payload, _)| payload)
        .collect();
    // A PROCESS SUBSTITUTION IS A COMMAND, NOT A PROGRAM. `python3 <(cat
    // evil.py)` hands the interpreter a `/dev/fd/…` file whose contents are the
    // OUTPUT of `cat evil.py` — so the substitution's own text says as little
    // about the program as the upstream stage of `cat evil.py | python3` does,
    // which is nothing. Pushing it verbatim made `payloads` non-empty and so
    // walked straight past the empty-set guard below; measured 2026-09-09,
    // `python3 <(cat evil.py)` and `node <(cat evil.js)` reached Allow while
    // their pipe twins asked, and the Deny on the destructive spellings was
    // incidental — it came from analysing the inner `echo`'s literal, not from
    // any reading of the program.
    //
    // Taking the inner command's string LITERALS is the same rule the pipe arm
    // in `analyze_interpreter_stdin_exec` already uses: `<(echo "console.log(1)")`
    // is readable and benign, `<(cat evil.py)` yields nothing and falls to the
    // empty-set Ask. The two mirrors now answer alike.
    let subs = process_substitution_payloads(&text);
    let has_process_substitution = !subs.is_empty();
    for sub in &subs {
        payloads.extend(quoted_string_literals(sub));
    }
    if opens_heredoc {
        // The here-document body is whatever follows the `<<TAG` token; hand
        // the whole operand text to the auditor rather than trying to find the
        // terminator, since a missed terminator must not silence the audit.
        payloads.push(text.clone());
    }

    // An in-place editor is an EDITOR whatever supplies its program. The
    // inline-eval arm above is not the only way to hand `perl -i` / `ruby -i`
    // a program: `perl -i.bak -p t.pl .githooks/pre-commit` reads it from a
    // script FILE and rewrites the protected operand exactly as
    // `perl -i -pe …` does. Before CA-blastguard-01 (2026W39) this shape fell
    // straight through to the script-file `Allow` below with no protected-path
    // check at all, so the gate file was rewritten without ever being asked.
    // Only in-place invocations are judged here: they are the ones whose
    // trailing tokens are file operands with certainty (see
    // [`interpreter_edits_in_place`]).
    let in_place_ask = if interpreter_edits_in_place(cmd, rest) {
        protected_operand_ask(cmd, rest, true)
    } else {
        None
    };

    if stdin_operand.is_none() && !opens_heredoc && !has_process_substitution && payloads.is_empty()
    {
        // A script file, a module, or a bare REPL. Nothing on this command line
        // is a program to audit — but an in-place edit of a protected operand
        // is still a gate-disabling write and asks.
        return in_place_ask.unwrap_or(Decision::Allow);
    }

    let shape = match stdin_operand {
        Some(op) => Shape::new(
            format!("`{cmd} {op}` reads its program from stdin"),
            ProgramFeed::Stdin,
        ),
        None if opens_heredoc => Shape::new(
            format!("`{cmd}` is fed a here-document"),
            ProgramFeed::NotStdin,
        ),
        None => Shape::new(
            format!("`{cmd}` is fed a substituted source"),
            ProgramFeed::NotStdin,
        ),
    };
    let verdict = interpreter_code_verdict(
        &shape,
        &payloads,
        depth,
        ctx,
        !here_document_delimiter_is_quoted(&text),
        if strip_version_suffix(cmd) == "python" {
            PythonReader::Stdin
        } else {
            PythonReader::NotPython
        },
        false,
    );
    if matches!(verdict, Decision::Allow) {
        if let Some(ask) = in_place_ask {
            return ask;
        }
    }
    verdict
}
